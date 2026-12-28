use super::*;
use crate::config::{CoreSection, CoreType};
use crate::scripts::{ServiceState, StatusReport};
use crate::test_support::block_on;
use crate::tui::buffer_text;
use crate::tui::event::{UiBus, UiRx};
use crate::tui::monitor::{CoreMonitor, MonitorView};
use crate::tui::term::{CancelToken, Coordinator};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

struct TestHarness {
    app: App,
    rx: UiRx,
    _coordinator: Coordinator,
}

impl TestHarness {
    fn new(
        core: CoreType,
        scripts: Arc<crate::scripts::ScriptConfig>,
        monitor: CoreMonitor,
    ) -> Self {
        let (tx, rx) = UiBus::channel();
        let (coordinator, client) = Coordinator::new(tx.clone());
        let cancel = CancelToken::new();
        let commands = commands::Commands::new(
            Arc::clone(&scripts),
            [CoreSection::default(), CoreSection::default()],
            tx.clone(),
            client,
            cancel,
        );
        let app = App::new(core, scripts, monitor, commands, tx, default_keymaps());
        Self {
            app,
            rx,
            _coordinator: coordinator,
        }
    }

    fn idle(core: CoreType, scripts: Arc<crate::scripts::ScriptConfig>) -> Self {
        Self::new(core, scripts, CoreMonitor::idle(core))
    }

    fn drain_bus(&mut self) {
        while let Some(msg) = self.rx.try_recv() {
            if let MsgOutcome::Lease(req) = self.app.handle_ui_msg(msg) {
                req.cancel();
            }
        }
    }
}

#[test]
fn core_switch_failure_stays_open_and_success_exits_on_any_key() {
    let mut h = TestHarness::idle(
        CoreType::Mihomo,
        crate::scripts::ScriptConfig::test_config(),
    );
    h.app.core_switch_done(
        CoreType::Mihomo,
        CoreType::Singbox,
        &Err(anyhow::anyhow!("disk full")),
    );
    assert!(h.app.switched_core.is_none());
    assert!(!h.app.quit);
    h.drain_bus();
    assert!(h.app.popup.check());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal.draw(|f| h.app.popup.render(f)).unwrap();
    assert!(buffer_text(&terminal).contains("Failed to switch core to sing-box: disk full"));
    h.app.handle_key_event(&"<Enter>".parse().unwrap());
    assert!(!h.app.quit);

    h.app
        .core_switch_done(CoreType::Mihomo, CoreType::Singbox, &Ok(()));
    assert_eq!(h.app.switched_core, Some(CoreType::Singbox));
    assert!(!h.app.quit);
    terminal
        .draw(|f| render_core_switched(CoreType::Singbox, f))
        .unwrap();
    let switched = buffer_text(&terminal);
    assert!(switched.contains("Switched to sing-box."));
    assert!(switched.contains("Press any key to exit clashtui."));
    for key in ["x", "q", "<Esc>", "<Tab>", "<C-c>", "<Enter>"] {
        h.app.quit = false;
        h.app.handle_key_event(&key.parse().unwrap());
        assert!(h.app.quit, "did not exit for {key}");
    }
    assert!(
        h.app
            .commands
            .submit(CoreType::Mihomo, crate::scripts::ActionRequest::Status)
            .is_err()
    );
}

#[test]
fn offline_profile_apply_shows_bottom_notice_without_popup_and_expires_on_sync() {
    use crate::service::CoreReloadOutcome;
    let mut h = TestHarness::idle(
        CoreType::Singbox,
        crate::scripts::ScriptConfig::test_config(),
    );

    h.app
        .profile_applied(CoreType::Singbox, true, Ok(CoreReloadOutcome::ReloadedApi));
    assert!(h.app.notice.is_none());

    h.app
        .profile_applied(CoreType::Singbox, true, Ok(CoreReloadOutcome::Saved));
    let expected = "Profile saved (sing-box service is not running)";
    assert_eq!(
        h.app.notice.as_ref().map(|(m, _)| m.as_str()),
        Some(expected)
    );
    h.drain_bus();
    assert!(!h.app.popup.check());
    let notice_until = h.app.notice.as_ref().unwrap().1;
    assert_eq!(h.app.next_wakeup(Instant::now()), Some(notice_until));

    h.app.notice = Some((expected.into(), Instant::now() - Duration::from_secs(1)));
    h.app.sync();
    assert!(h.app.notice.is_none());
}

#[test]
fn monitor_wakes_immediately_on_service_status_and_avoids_stale_stopped() {
    block_on(async {
        use crate::tui::event::{CoreEvent, CoreStatus, Event};

        const MODE_OFFLINE: u8 = 0;
        const MODE_MIHOMO: u8 = 1;
        const MODE_SINGBOX: u8 = 2;

        let mode = Arc::new(AtomicU8::new(MODE_MIHOMO));
        let svc_active = Arc::new(AtomicBool::new(false));

        let scripts = crate::scripts::ScriptConfig::test_config();
        let (tx, mut rx) = UiBus::channel();
        let (_coordinator, client) = Coordinator::new(tx.clone());
        let cancel = CancelToken::new();

        let probe_mode = Arc::clone(&mode);
        let monitor =
            CoreMonitor::start_with(CoreType::Mihomo, tx.clone(), move || {
                match probe_mode.load(Ordering::Acquire) {
                    MODE_MIHOMO => Ok((CoreType::Mihomo, "v1.18.0".into())),
                    MODE_SINGBOX => Ok((CoreType::Singbox, "sing-box 1.14.0".into())),
                    _ => Err(anyhow::anyhow!("connection refused")),
                }
            });
        let view = monitor.view();

        let status_active = Arc::clone(&svc_active);
        let commands = commands::Commands::new(
            Arc::clone(&scripts),
            [CoreSection::default(), CoreSection::default()],
            tx.clone(),
            client,
            cancel,
        )
        .with_status_fn(move |_| {
            let state = if status_active.load(Ordering::Acquire) {
                ServiceState::Active
            } else {
                ServiceState::Inactive
            };
            Ok(StatusReport {
                state,
                diagnostic: None,
            })
        });

        let mut app = App::new(
            CoreType::Mihomo,
            scripts,
            monitor,
            commands,
            tx,
            default_keymaps(),
        );

        async fn pump_until_status(
            app: &mut App,
            rx: &mut UiRx,
            view: &MonitorView,
            mut pred: impl FnMut(&CoreStatus) -> bool,
        ) -> CoreStatus {
            tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    if pred(&view.status()) {
                        return view.status();
                    }
                    let msg = rx.recv().await.expect("UiBus closed");
                    if let MsgOutcome::Lease(req) = app.handle_ui_msg(msg) {
                        req.cancel();
                    }
                    app.sync();
                }
            })
            .await
            .expect("timed out waiting for expected CoreStatus")
        }

        pump_until_status(&mut app, &mut rx, &view, |s| {
            matches!(s, CoreStatus::Ready { .. })
        })
        .await;
        assert!(!view.api_unreachable());
        app.sync();
        assert!(!app.commands.is_busy());
        assert_eq!(view.service_status(CoreType::Mihomo), None);

        mode.store(MODE_SINGBOX, Ordering::Release);
        app.on_event(Event::Core(CoreEvent::ConfigChanged));
        pump_until_status(&mut app, &mut rx, &view, |s| {
            matches!(
                s,
                CoreStatus::Mismatch {
                    running: CoreType::Singbox,
                    expected: CoreType::Mihomo
                }
            )
        })
        .await;
        assert!(!view.api_unreachable());
        app.sync();
        assert!(!app.commands.is_busy());

        mode.store(MODE_OFFLINE, Ordering::Release);
        app.on_event(Event::Core(CoreEvent::ConfigChanged));
        pump_until_status(&mut app, &mut rx, &view, |s| {
            matches!(s, CoreStatus::Stopped)
        })
        .await;
        assert_eq!(
            view.service_status(CoreType::Mihomo),
            Some(Ok(ServiceState::Inactive))
        );
        assert_eq!(view.service_status(CoreType::Singbox), None);

        mode.store(MODE_MIHOMO, Ordering::Release);
        app.on_event(Event::Core(CoreEvent::ConfigChanged));
        pump_until_status(&mut app, &mut rx, &view, |s| {
            matches!(s, CoreStatus::Ready { .. })
        })
        .await;
        assert!(!view.api_unreachable());
        app.sync();
        assert_eq!(view.service_status(CoreType::Mihomo), None);

        svc_active.store(true, Ordering::Release);
        mode.store(MODE_OFFLINE, Ordering::Release);
        app.on_event(Event::Core(CoreEvent::ConfigChanged));
        pump_until_status(&mut app, &mut rx, &view, |s| {
            matches!(s, CoreStatus::Unreachable { .. })
        })
        .await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while view.service_status(CoreType::Mihomo) != Some(Ok(ServiceState::Active)) {
                app.sync();
                let msg = rx.recv().await.unwrap();
                if let MsgOutcome::Lease(req) = app.handle_ui_msg(msg) {
                    req.cancel();
                }
            }
        })
        .await
        .unwrap();
        assert!(matches!(view.status(), CoreStatus::Unreachable { .. }));
    });
}

#[test]
fn terminal_event_batching_drains_in_popup_and_stops_on_popup_close_or_normal_key() {
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

    let mut h = TestHarness::idle(
        CoreType::Mihomo,
        crate::scripts::ScriptConfig::test_config(),
    );

    let mut resized = false;
    let mut dirty = false;
    assert!(!h.app.handle_terminal_event(
        Event::Key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE)),
        &mut resized,
        &mut dirty,
    ));
    assert!(dirty);
    assert!(h.app.help.is_active());

    dirty = false;
    assert!(h.app.handle_terminal_event(
        Event::Key(KeyEvent::new_with_kind(
            KeyCode::Char('?'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        )),
        &mut resized,
        &mut dirty,
    ));
    assert!(!dirty);

    assert!(
        h.app
            .handle_terminal_event(Event::Resize(120, 40), &mut resized, &mut dirty)
    );
    assert!(resized);
    assert!(dirty);

    dirty = false;
    assert!(
        !h.app
            .handle_terminal_event(Event::Paste("ignored".into()), &mut resized, &mut dirty)
    );
    assert!(!dirty);
    assert!(h.app.help.is_active());

    assert!(!h.app.handle_terminal_event(
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
        &mut resized,
        &mut dirty,
    ));
    assert!(dirty);
    assert!(!h.app.help.is_active());

    let mut rx = popup::prelude::Input::new()
        .with_title("URL or File Path".into())
        .send(&h.app.tx);
    h.drain_bus();
    assert_eq!(h.app.popup.len(), 1);

    dirty = false;
    assert!(h.app.handle_terminal_event(
        Event::Paste("https://sub.test/".into()),
        &mut resized,
        &mut dirty,
    ));
    assert!(dirty);

    for ch in "path".chars() {
        dirty = false;
        assert!(h.app.handle_terminal_event(
            Event::Key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)),
            &mut resized,
            &mut dirty,
        ));
        assert!(dirty);

        dirty = false;
        assert!(h.app.handle_terminal_event(
            Event::Key(KeyEvent::new_with_kind(
                KeyCode::Char(ch),
                KeyModifiers::NONE,
                KeyEventKind::Release,
            )),
            &mut resized,
            &mut dirty,
        ));
        assert!(!dirty);
    }
    assert_eq!(h.app.popup.len(), 1);

    dirty = false;
    assert!(!h.app.handle_terminal_event(
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        &mut resized,
        &mut dirty,
    ));
    assert!(dirty);
    assert_eq!(h.app.popup.len(), 0);
    assert_eq!(rx.try_recv().unwrap(), "https://sub.test/path");
}
