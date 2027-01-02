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
    app: App<'static>,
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
fn core_switch_failure_stays_open_and_success_exits_immediately() {
    let mut h = TestHarness::idle(
        CoreType::Mihomo,
        crate::scripts::ScriptConfig::test_config(),
    );
    h.app.core_switch_done(
        CoreType::Mihomo,
        CoreType::Singbox,
        &Err(anyhow::anyhow!("disk full")),
    );
    assert!(h.app.switched_to.is_none());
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
    assert_eq!(h.app.switched_to, Some(CoreType::Singbox));
    assert!(h.app.quit);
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
            app: &mut App<'_>,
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

#[test]
fn event_loop_handles_terminal_disconnect_and_batch_shutdown_without_swallowing_other_errors() {
    #[cfg(unix)]
    use crate::tui::event::SignalEvent;
    use crate::tui::input::InputReader;
    use crate::tui::term::{FrameSink, SyncTerminal};
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    #[derive(Clone, Default)]
    struct TestSink {
        error: Arc<Mutex<Option<std::io::ErrorKind>>>,
        raw_errno: Arc<Mutex<Option<i32>>>,
        writes: Arc<AtomicUsize>,
    }

    impl FrameSink for TestSink {
        fn write_chunk(&mut self, _data: &[u8]) -> std::io::Result<()> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            if let Some(code) = *self.raw_errno.lock().unwrap() {
                return Err(std::io::Error::from_raw_os_error(code));
            }
            if let Some(kind) = *self.error.lock().unwrap() {
                return Err(std::io::Error::new(kind, "synthetic sink error"));
            }
            Ok(())
        }
    }

    fn disconnect_io_error() -> std::io::Error {
        #[cfg(unix)]
        {
            std::io::Error::from_raw_os_error(libc::EIO)
        }
        #[cfg(not(unix))]
        {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "console closed")
        }
    }

    // 1. InputReader hangup while sink is dead exits cleanly with Ok(()) and zero drop writes.
    block_on(async {
        let scripts = crate::scripts::ScriptConfig::test_config();
        let (tx, mut rx) = UiBus::channel();
        let (mut coordinator, client) = Coordinator::new(tx.clone());
        let cancel = CancelToken::new();
        let commands = commands::Commands::new(
            Arc::clone(&scripts),
            [CoreSection::default(), CoreSection::default()],
            tx.clone(),
            client,
            cancel.clone(),
        );
        let mut app = App::new(
            CoreType::Mihomo,
            scripts,
            CoreMonitor::idle(CoreType::Mihomo),
            commands,
            tx,
            default_keymaps(),
        );
        let sink = TestSink::default();
        let mut terminal = SyncTerminal::with_fixed_viewport(sink.clone(), 80, 24).unwrap();
        let mut hangup_now = false;
        let sink_for_input = sink.clone();
        let mut events = InputReader::with_source(move |timeout| {
            if !hangup_now {
                hangup_now = true;
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
                #[cfg(unix)]
                {
                    *sink_for_input.raw_errno.lock().unwrap() = Some(libc::EIO);
                }
                #[cfg(not(unix))]
                {
                    *sink_for_input.error.lock().unwrap() = Some(std::io::ErrorKind::BrokenPipe);
                }
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "Terminal input closed",
                ));
            }
            Err(disconnect_io_error())
        });

        let res = App::run_event_loop(
            &mut app,
            &mut rx,
            &mut coordinator,
            &cancel,
            &mut events,
            &mut terminal,
        )
        .await;
        assert!(
            matches!(res, Ok(true)),
            "hangup should exit cleanly: {res:?}"
        );
        let writes_before_drop = sink.writes.load(Ordering::SeqCst);
        drop(terminal);
        assert_eq!(sink.writes.load(Ordering::SeqCst), writes_before_drop);
        events.shutdown();
    });

    // 2. SIGCONT + SIGHUP queued in the same UiBus batch skips clear/redraw on dead sink.
    #[cfg(unix)]
    block_on(async {
        let scripts = crate::scripts::ScriptConfig::test_config();
        let (tx, mut rx) = UiBus::channel();
        let (mut coordinator, client) = Coordinator::new(tx.clone());
        let cancel = CancelToken::new();
        let commands = commands::Commands::new(
            Arc::clone(&scripts),
            [CoreSection::default(), CoreSection::default()],
            tx.clone(),
            client,
            cancel.clone(),
        );
        let mut app = App::new(
            CoreType::Mihomo,
            scripts,
            CoreMonitor::idle(CoreType::Mihomo),
            commands,
            tx.clone(),
            default_keymaps(),
        );
        let sink = TestSink::default();
        *sink.raw_errno.lock().unwrap() = Some(libc::EIO);
        // Pre-queue Continue + Shutdown so if the first draw or batch tried to touch the sink,
        // wait: let initial draw succeed first, then flip sink to EIO before the batch runs.
        *sink.raw_errno.lock().unwrap() = None;
        let mut terminal = SyncTerminal::with_fixed_viewport(sink.clone(), 80, 24).unwrap();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let mut sent = false;
        let mut events = InputReader::with_source(move |timeout| {
            if !sent {
                sent = true;
                let _ = ready_rx.recv_timeout(Duration::from_secs(1));
            }
            std::thread::sleep(timeout.min(Duration::from_millis(10)));
            Ok(None)
        });
        let sink_flip = sink.clone();
        let tx_batch = tx.clone();
        std::thread::spawn(move || {
            while sink_flip.writes.load(Ordering::SeqCst) == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
            *sink_flip.raw_errno.lock().unwrap() = Some(libc::EIO);
            tx_batch.signal(SignalEvent::Continue);
            tx_batch.signal(SignalEvent::Shutdown);
            let _ = ready_tx.send(());
        });

        let res = App::run_event_loop(
            &mut app,
            &mut rx,
            &mut coordinator,
            &cancel,
            &mut events,
            &mut terminal,
        )
        .await;
        assert!(
            matches!(res, Ok(false)),
            "Continue+Shutdown batch must exit cleanly: {res:?}"
        );
        assert!(app.quit);
        assert_eq!(
            sink.writes.load(Ordering::SeqCst),
            1,
            "Continue+Shutdown batch must not clear or redraw after Shutdown"
        );
        drop(terminal);
        events.shutdown();
    });

    // 3. Draw hitting terminal disconnect (EIO / BrokenPipe) exits cleanly, whereas
    //    non-disconnect I/O errors are still propagated.
    block_on(async {
        let scripts = crate::scripts::ScriptConfig::test_config();
        let (tx, mut rx) = UiBus::channel();
        let (mut coordinator, client) = Coordinator::new(tx.clone());
        let cancel = CancelToken::new();
        let commands = commands::Commands::new(
            Arc::clone(&scripts),
            [CoreSection::default(), CoreSection::default()],
            tx.clone(),
            client,
            cancel.clone(),
        );
        let mut app = App::new(
            CoreType::Mihomo,
            scripts,
            CoreMonitor::idle(CoreType::Mihomo),
            commands,
            tx,
            default_keymaps(),
        );
        let sink = TestSink::default();
        #[cfg(unix)]
        {
            *sink.raw_errno.lock().unwrap() = Some(libc::EIO);
        }
        #[cfg(not(unix))]
        {
            *sink.error.lock().unwrap() = Some(std::io::ErrorKind::BrokenPipe);
        }
        let mut terminal = SyncTerminal::with_fixed_viewport(sink, 80, 24).unwrap();
        let mut events = InputReader::with_source(|timeout| {
            std::thread::sleep(timeout.min(Duration::from_millis(5)));
            Ok(None)
        });
        let res = App::run_event_loop(
            &mut app,
            &mut rx,
            &mut coordinator,
            &cancel,
            &mut events,
            &mut terminal,
        )
        .await;
        assert!(matches!(res, Ok(true)));
        events.shutdown();
    });

    block_on(async {
        let scripts = crate::scripts::ScriptConfig::test_config();
        let (tx, mut rx) = UiBus::channel();
        let (mut coordinator, client) = Coordinator::new(tx.clone());
        let cancel = CancelToken::new();
        let commands = commands::Commands::new(
            Arc::clone(&scripts),
            [CoreSection::default(), CoreSection::default()],
            tx.clone(),
            client,
            cancel.clone(),
        );
        let mut app = App::new(
            CoreType::Mihomo,
            scripts,
            CoreMonitor::idle(CoreType::Mihomo),
            commands,
            tx,
            default_keymaps(),
        );
        let sink = TestSink::default();
        *sink.error.lock().unwrap() = Some(std::io::ErrorKind::PermissionDenied);
        let mut terminal = SyncTerminal::with_fixed_viewport(sink, 80, 24).unwrap();
        let mut events = InputReader::with_source(|timeout| {
            std::thread::sleep(timeout.min(Duration::from_millis(5)));
            Ok(None)
        });
        let res = App::run_event_loop(
            &mut app,
            &mut rx,
            &mut coordinator,
            &cancel,
            &mut events,
            &mut terminal,
        )
        .await;
        assert!(
            res.is_err(),
            "non-disconnect I/O error must not be swallowed"
        );
        events.shutdown();
    });
}

#[test]
fn ctrl_c_cancels_active_layers_before_quitting_and_ctrl_z_requests_suspend() {
    let mut h = TestHarness::idle(
        CoreType::Mihomo,
        crate::scripts::ScriptConfig::test_config(),
    );
    let ctrl_c: Key = "<C-c>".parse().unwrap();
    let ctrl_z: Key = "<C-z>".parse().unwrap();

    // 1. Pending chord (`Which?`) is cancelled by <C-c> without quitting.
    h.app.handle_key_event(&"<C-g>".parse().unwrap());
    assert!(h.app.input.hints(key::Scope::App).is_some());
    h.app.handle_key_event(&ctrl_c);
    assert!(h.app.input.hints(key::Scope::App).is_none());
    assert!(!h.app.quit);

    // 2. Active Help panel is dismissed by <C-c> without quitting.
    h.app.handle_key_event(&"?".parse().unwrap());
    assert!(h.app.help.is_active());
    h.app.handle_key_event(&ctrl_c);
    assert!(!h.app.help.is_active());
    assert!(!h.app.quit);

    // 3. Active modal PopUp (`Input` / `Confirm` / `SelectPopup` / `FzfFinder`) is dropped by exact <C-c> (not <C-A-c>) without quitting.
    let mut input_rx = popup::prelude::Input::new()
        .with_title("Import".into())
        .send(&h.app.tx);
    h.drain_bus();
    assert!(h.app.popup.check());
    h.app.handle_key_event(&"<C-A-c>".parse().unwrap());
    assert!(h.app.popup.check());
    h.app.handle_key_event(&ctrl_c);
    assert!(!h.app.popup.check());
    assert!(input_rx.try_recv().is_err());
    assert!(!h.app.quit);

    // 4. <C-z> emits SignalEvent::Suspend on Unix (or shows an unsupported notice on Windows) without quitting.
    h.app.handle_key_event(&ctrl_z);
    assert!(!h.app.quit);
    #[cfg(unix)]
    {
        let msg = h.rx.try_recv().expect("expected Suspend signal on UiBus");
        assert!(matches!(
            msg,
            UiMsg::Signal(crate::tui::event::SignalEvent::Suspend)
        ));
    }
    #[cfg(windows)]
    assert_eq!(
        h.app.notice.as_ref().map(|(m, _)| m.as_str()),
        Some("Suspend is not supported on Windows")
    );

    // 5. Idle main view: <C-c> executes AppAction::Quit.
    h.app.handle_key_event(&ctrl_c);
    assert!(h.app.quit);
}

#[test]
fn unchanged_background_probes_and_stale_logs_do_not_redraw_terminal() {
    use crate::tui::event::{LogEntry, ProbeOutcome, SignalEvent};
    use crate::tui::input::InputReader;
    use crate::tui::term::{FrameSink, SyncTerminal};
    use std::sync::atomic::AtomicUsize;

    #[derive(Clone, Default)]
    struct CountingSink(Arc<AtomicUsize>);

    impl FrameSink for CountingSink {
        fn write_chunk(&mut self, _data: &[u8]) -> std::io::Result<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    block_on(async {
        let scripts = crate::scripts::ScriptConfig::test_config();
        let (tx, mut rx) = UiBus::channel();
        let (mut coordinator, client) = Coordinator::new(tx.clone());
        let cancel = CancelToken::new();
        let commands = commands::Commands::new(
            Arc::clone(&scripts),
            [CoreSection::default(), CoreSection::default()],
            tx.clone(),
            client,
            cancel.clone(),
        );
        let monitor = CoreMonitor::idle(CoreType::Mihomo);
        // Show `Settings` (`TICK = None`, `PollScope::CurrentOnFailure`) so no periodic tick fires.
        let mut app = App::new(
            CoreType::Mihomo,
            scripts,
            monitor,
            commands,
            tx.clone(),
            default_keymaps(),
        );
        app.shown = 5;

        // Prime initial Ready status so subsequent Ready probes are steady-state no-ops.
        app.monitor
            .view()
            .set_status(crate::tui::event::CoreStatus::Ready {
                version: "v1.18.0".into(),
            });
        assert!(matches!(
            app.handle_ui_msg(UiMsg::CoreProbed(ProbeOutcome {
                result: Ok((CoreType::Mihomo, "v1.18.0".into())),
                settling: false,
            })),
            MsgOutcome::Unchanged
        ));

        let sink = CountingSink::default();
        let mut terminal = SyncTerminal::with_fixed_viewport(sink.clone(), 80, 24).unwrap();
        let mut events = InputReader::with_source(|timeout| {
            std::thread::sleep(timeout.min(Duration::from_millis(5)));
            Ok(None)
        });

        let sink_watch = sink.clone();
        let tx_bg = tx.clone();
        std::thread::spawn(move || {
            while sink_watch.0.load(Ordering::SeqCst) == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
            for _ in 0..3 {
                tx_bg.core_probed(ProbeOutcome {
                    result: Ok((CoreType::Mihomo, "v1.18.0".into())),
                    settling: false,
                });
                tx_bg.logs(
                    999,
                    vec![LogEntry {
                        level: "info".into(),
                        payload: "stale".into(),
                        time: "00:00:00".into(),
                    }],
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            tx_bg.signal(SignalEvent::Shutdown);
        });

        let res = App::run_event_loop(
            &mut app,
            &mut rx,
            &mut coordinator,
            &cancel,
            &mut events,
            &mut terminal,
        )
        .await;
        assert!(matches!(res, Ok(false)));
        assert_eq!(
            sink.0.load(Ordering::SeqCst),
            1,
            "unchanged CoreProbed and discarded Logs must not trigger extra terminal draws"
        );
        events.shutdown();
    });
}
