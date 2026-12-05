use super::*;
use crate::config::{CoreSection, CoreType};
use crate::test_support::{TempDir, buffer_row, buffer_text};
use crate::tui::bus::{UiBus, UiMsg, UiRx};
use crate::tui::key::{self, Keymaps, Match, Matcher, Scope};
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
        scripts: Result<crate::scripts::ScriptConfig, String>,
        monitor: CoreMonitor,
    ) -> Self {
        let (tx, rx) = UiBus::channel();
        let (coordinator, client) = Coordinator::new(tx.clone());
        let cancel = CancelToken::new().unwrap();
        let scripts = Arc::new(scripts);
        let commands = commands::Commands::new(
            Arc::clone(&scripts),
            [CoreSection::default(), CoreSection::default()],
            tx.clone(),
            client,
            cancel,
        );
        let app = App::new(core, scripts, monitor, commands, tx, key::default_keymaps());
        Self {
            app,
            rx,
            _coordinator: coordinator,
        }
    }

    fn idle(core: CoreType, scripts: Result<crate::scripts::ScriptConfig, String>) -> Self {
        Self::new(core, scripts, CoreMonitor::idle(core))
    }

    fn view(&self) -> MonitorView {
        self.app.monitor.view()
    }

    fn drain_bus(&mut self) {
        while let Some(msg) = self.rx.try_recv() {
            if let MsgOutcome::Lease(req) = self.app.handle_ui_msg(msg) {
                req.cancel();
            }
        }
    }

    async fn drain_commands(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.app.commands.is_busy() {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for commands to finish");
            let msg = tokio::time::timeout(remaining, self.rx.recv())
                .await
                .expect("timed out waiting for CommandDone")
                .expect("UiBus closed unexpectedly");
            if let MsgOutcome::Lease(req) = self.app.handle_ui_msg(msg) {
                req.cancel();
            }
            self.drain_bus();
            self.app.sync();
        }
    }
}

fn empty_scripts() -> Result<crate::scripts::ScriptConfig, String> {
    crate::scripts::config::parse(&std::env::temp_dir(), r#"{"root":".","actions":[]}"#)
        .map_err(|e| format!("{e:#}"))
}

#[test]
fn core_switch_failure_stays_open_and_success_exits_on_any_key() {
    let mut h = TestHarness::idle(CoreType::Mihomo, Err("no scripts".into()));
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
fn offline_profile_apply_shows_bottom_notice_without_popup() {
    use crate::functions::service::CoreReloadOutcome;
    let mut h = TestHarness::idle(CoreType::Singbox, Err("no scripts".into()));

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

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 10)).unwrap();
    terminal.draw(|f| h.app.render(f)).unwrap();
    let row = buffer_row(&terminal, 9);
    assert!(
        row.starts_with(&format!("└ {expected} ─")),
        "bottom row: {row:?}"
    );
    assert!(row.ends_with('┘'), "bottom row: {row:?}");

    // Switch to Logs tab: notice stays embedded bottom-left without erasing right-aligned state.
    h.app.switch_tab(TabTarget::Logs as u8);
    terminal.draw(|f| h.app.render(f)).unwrap();
    let row = buffer_row(&terminal, 9);
    assert!(
        row.starts_with(&format!("└ {expected} ─")),
        "bottom row: {row:?}"
    );
    assert!(row.ends_with("─  PAUSED  info ┘"), "bottom row: {row:?}");

    // Expired notice is cleared during sync and restores the bottom border.
    h.app.notice = Some((expected.into(), Instant::now() - Duration::from_secs(1)));
    h.app.sync();
    assert!(h.app.notice.is_none());
    terminal.draw(|f| h.app.render(f)).unwrap();
    let row = buffer_row(&terminal, 9);
    assert!(row.starts_with("└─"), "bottom row: {row:?}");
    assert!(!row.contains(expected), "bottom row: {row:?}");
    assert!(row.ends_with("─  PAUSED  info ┘"), "bottom row: {row:?}");
}

fn resolve_global(map: &Keymaps, keys: &[&str]) -> Option<AppAction> {
    let mut input = Matcher::new(map);
    let mut action = None;
    for text in keys {
        action = match input.feed(&text.parse().unwrap(), Scope::App, Scope::App) {
            Match::Execute(key::Action::App(action)) => Some(action),
            _ => None,
        };
    }
    action
}

#[test]
fn tabbar_uses_indices_with_rebound_and_unbound_shortcuts() {
    let app: serde_yml::Value = serde_yml::from_str(
        r#"
- {on: "1", action: TabLogs}
- {on: "2", action: null}
- {on: "5", action: null}
- {on: "6", action: null}
- {on: "8", action: TabStatus}
- {on: [z, f], action: TabFile}
"#,
    )
    .unwrap();
    let mut config = serde_yml::Mapping::new();
    config.insert("app".into(), app);
    let maps = key::Keymaps::from_config(config, "mihomo").unwrap();
    for (keys, target) in [
        (vec!["1"], TabTarget::Logs),
        (vec!["8"], TabTarget::Status),
        (vec!["z", "f"], TabTarget::File),
    ] {
        assert_eq!(resolve_global(&maps, &keys), Some(AppAction::Tab(target)));
    }
    for key in ["2", "5", "6"] {
        assert!(resolve_global(&maps, &[key]).is_none());
    }
    let titles = tab_titles([
        "Status",
        "File",
        "Proxies",
        "Connections",
        "Logs",
        "Settings",
        "CoreSrvCtl",
    ]);
    assert_eq!(
        titles,
        [
            "1 Status",
            "2 File",
            "3 Proxies",
            "4 Connections",
            "5 Logs",
            "6 Settings",
            "7 CoreSrvCtl"
        ]
    );
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 3)).unwrap();
    terminal
        .draw(|f| render_tabbar(titles, 0, f, f.area()))
        .unwrap();
    let screen = buffer_text(&terminal);
    assert!(screen.contains("1 Status"));
    assert!(screen.contains("2 File"));
    assert!(screen.contains("5 Logs"));
    assert!(screen.contains("6 Settings"));
    assert!(!screen.contains("8 Status"));
    assert!(!screen.contains("1 Logs"));
    assert!(!screen.contains("z f File"));
}

#[tokio::test(flavor = "current_thread")]
async fn status_polling_is_on_demand_and_truly_zero_hz_while_offline() {
    use crate::scripts::ServiceState;

    crate::config::ensure_test_init();
    let current = CoreType::Mihomo;
    let other = CoreType::Singbox;

    // 0. When scripts.json is unavailable, never submit Status even if api_unreachable == true.
    {
        let mut no_scripts = TestHarness::idle(current, Err("missing scripts.json".into()));
        no_scripts.view().set_api_unreachable(true);
        no_scripts.app.sync();
        assert!(!no_scripts.app.commands.is_busy());
        assert_eq!(no_scripts.app.next_wakeup(Instant::now()), None);
        no_scripts.app.switch_tab(TabTarget::CoreSrvCtl as u8);
        no_scripts.app.sync();
        assert!(!no_scripts.app.commands.is_busy());
        assert_eq!(no_scripts.app.next_wakeup(Instant::now()), None);
    }

    let mut h = TestHarness::idle(current, empty_scripts());
    let view = h.view();

    // 1. Non-CoreSrvCtl tab while API is reachable (or before first failure): zero Status tasks.
    assert!(!view.api_unreachable());
    h.app.sync();
    h.app.sync();
    assert!(!h.app.commands.is_busy());
    assert_eq!(view.service_status(current), None);
    assert_eq!(view.service_status(other), None);

    // 2. Non-CoreSrvCtl tab while API is unreachable: polls current core ONCE, then enters 0 Hz!
    view.set_api_unreachable(true);
    let before = Instant::now();
    h.app.sync();
    assert!(h.app.commands.is_busy());
    assert!(h.app.monitor.status_due(current) > before);
    assert!(h.app.monitor.status_due(other) <= Instant::now());
    h.drain_commands().await;
    assert_eq!(
        view.service_status(current),
        Some(Ok(ServiceState::Unsupported))
    );
    assert_eq!(view.service_status(other), None);
    assert!(!h.app.commands.is_busy());
    // Real offline 0 Hz assertion: with api_unreachable STILL true, no timer wakeup is scheduled!
    assert!(view.api_unreachable());
    assert_eq!(
        h.app.next_wakeup(Instant::now()),
        None,
        "CurrentOnFailure must stay at 0 Hz once service_status is cached"
    );

    // 3. monitor.invalidate clears service_status and api_unreachable so sync waits for probe.
    h.app.monitor.invalidate(current);
    assert!(!view.api_unreachable());
    assert_eq!(view.service_status(current), None);
    h.app.sync();
    assert!(!h.app.commands.is_busy());

    // 4. Entering CoreSrvCtl polls current core first, then other core immediately after.
    h.app.switch_tab(TabTarget::CoreSrvCtl as u8);
    let before = Instant::now();
    h.app.sync();
    assert!(h.app.commands.is_busy());
    assert_eq!(h.app.monitor.next_status_core(), other);
    assert!(h.app.monitor.status_due(current) > before);
    assert!(h.app.monitor.status_due(other) <= Instant::now());
    h.drain_commands().await;
    assert_eq!(
        view.service_status(current),
        Some(Ok(ServiceState::Unsupported))
    );
    assert_eq!(
        view.service_status(other),
        Some(Ok(ServiceState::Unsupported))
    );

    // 5. Leaving CoreSrvCtl while a Status query is in flight clears both caches, resets next_status,
    // and discards the late Status result when it arrives.
    view.set_service_status(current, Some(Ok(ServiceState::Active)));
    view.set_service_status(other, Some(Ok(ServiceState::Inactive)));
    h.app.monitor.set_next_status_core(current);
    h.app
        .monitor
        .set_status_due(current, Instant::now() - Duration::from_secs(1));
    h.app.sync();
    assert!(h.app.commands.is_busy());
    assert_eq!(h.app.monitor.next_status_core(), other);

    h.app.switch_tab(TabTarget::Status as u8);
    h.drain_commands().await;
    assert_eq!(view.service_status(current), None);
    assert_eq!(view.service_status(other), None);
    assert_eq!(h.app.monitor.next_status_core(), current);
    assert!(h.app.monitor.status_due(current) <= Instant::now());
    assert!(h.app.monitor.status_due(other) <= Instant::now());

    // 6. File tab never polls status_core even while API is unreachable, and clears cached status.
    view.set_api_unreachable(true);
    view.set_service_status(current, Some(Ok(ServiceState::Inactive)));
    h.app.switch_tab(TabTarget::File as u8);
    h.app.sync();
    h.app.sync();
    assert_eq!(view.service_status(current), None);
    assert_eq!(view.service_status(other), None);
    assert!(!h.app.commands.is_busy());

    // 7. Recovering API on non-CoreSrvCtl tab clears stale service_status cache.
    h.app.switch_tab(TabTarget::Status as u8);
    view.set_service_status(current, Some(Ok(ServiceState::Inactive)));
    view.set_api_unreachable(false);
    h.app.sync();
    assert_eq!(view.service_status(current), None);
    assert!(!h.app.commands.is_busy());

    // 8. Real offline 0 Hz schedule across ALL non-CoreSrvCtl tabs with api_unreachable == true!
    h.app.hub.start();
    view.set_api_unreachable(true);
    view.set_service_status(current, Some(Ok(ServiceState::Inactive)));
    view.set_status(event::CoreStatus::Stopped);
    for offline_tab in [
        TabTarget::Status,
        TabTarget::Proxies,
        TabTarget::Connections,
        TabTarget::File,
        TabTarget::Logs,
        TabTarget::Settings,
    ] {
        h.app.switch_tab(offline_tab as u8);
        h.app.sync();
        h.drain_commands().await;
        assert_eq!(
            h.app.next_wakeup(Instant::now()),
            None,
            "{offline_tab:?} must have 0 Hz timer wakeups while offline (api_unreachable == true)"
        );
    }

    let ready = event::CoreStatus::Ready {
        version: "test".into(),
    };
    view.set_api_unreachable(false);
    h.app.switch_tab(TabTarget::Status as u8);
    h.app.sync();
    view.set_status(ready.clone());
    let now = Instant::now();
    h.app.sync();
    let status_wake = h
        .app
        .next_wakeup(now)
        .expect("Status tab should resume its 5s tick once core is Ready");
    assert!(status_wake >= now + Duration::from_secs(4));

    for (tab, min_delay) in [
        (TabTarget::Proxies, Duration::from_secs(4)),
        (TabTarget::Connections, Duration::from_millis(500)),
    ] {
        view.set_status(event::CoreStatus::Stopped);
        h.app.switch_tab(tab as u8);
        h.app.sync();
        assert_eq!(h.app.next_wakeup(Instant::now()), None);
        view.set_status(ready.clone());
        let now = Instant::now();
        h.app.sync();
        let wake = h
            .app
            .next_wakeup(now)
            .unwrap_or_else(|| panic!("{tab:?} should schedule tick when core is Ready"));
        assert!(wake >= now + min_delay);
    }

    for quiet_tab in [TabTarget::File, TabTarget::Logs, TabTarget::Settings] {
        h.app.switch_tab(quiet_tab as u8);
        h.app.sync();
        assert_eq!(
            h.app.next_wakeup(Instant::now()),
            None,
            "{quiet_tab:?} should have no timer wakeup while idle"
        );
    }

    h.app.show_notice("Saved");
    let notice_until = h.app.notice.as_ref().unwrap().1;
    assert_eq!(h.app.next_wakeup(Instant::now()), Some(notice_until));

    // Popups arrive directly on UiBus without needing a timer.
    Confirm::err(&h.app.tx, "popup wake check");
    let msg = tokio::time::timeout(Duration::from_millis(50), h.rx.recv())
        .await
        .expect("popup should wake UiRx immediately")
        .unwrap();
    assert!(matches!(msg, UiMsg::Popup(_)));
}

#[tokio::test(flavor = "current_thread")]
async fn monitor_wakes_immediately_on_service_status_and_avoids_stale_stopped() {
    use crate::scripts::ServiceState;
    use crate::tui::event::{CoreEvent, CoreStatus, Event};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const MODE_OFFLINE: u8 = 0;
    const MODE_MIHOMO: u8 = 1;
    const MODE_SINGBOX: u8 = 2;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}");
    let mode = Arc::new(AtomicU8::new(MODE_MIHOMO));
    let stop = Arc::new(AtomicBool::new(false));
    let server_mode = Arc::clone(&mode);
    let server_stop = Arc::clone(&stop);
    let server = std::thread::spawn(move || {
        while !server_stop.load(Ordering::Acquire) {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            if server_stop.load(Ordering::Acquire) {
                break;
            }
            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let response: &[u8] = match server_mode.load(Ordering::Acquire) {
                MODE_MIHOMO => {
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 21\r\nConnection: close\r\n\r\n{\"version\":\"v1.18.0\"}"
                }
                MODE_SINGBOX => {
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 31\r\nConnection: close\r\n\r\n{\"version\":\"sing-box 1.13.11\"}"
                }
                _ => {
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                }
            };
            let _ = stream.write_all(response);
            let _ = stream.flush();
        }
    });

    let root = TempDir::new("clashtui-monitor-wake");
    let state_file = root.join("state.txt");
    std::fs::write(&state_file, "inactive\n").unwrap();
    #[cfg(unix)]
    let status_cmd = serde_json::json!({
        "program": "/bin/sh",
        "args": ["-c", "cat state.txt"]
    });
    #[cfg(windows)]
    let status_cmd = serde_json::json!({
        "program": "cmd.exe",
        "args": ["/c", "type", "state.txt"]
    });
    std::fs::write(
        root.join(crate::scripts::config::FILE_NAME),
        serde_json::json!({
            "root": ".",
            "actions": [{ "id": "status_core", "cmd": status_cmd }]
        })
        .to_string(),
    )
    .unwrap();
    let scripts = crate::scripts::config::load(&root).map_err(|e| format!("{e:#}"));

    let (tx, mut rx) = UiBus::channel();
    let (coordinator, client) = Coordinator::new(tx.clone());
    let cancel = CancelToken::new().unwrap();
    let probe_url = url.clone();
    let monitor = CoreMonitor::start_with(CoreType::Mihomo, tx.clone(), move || {
        crate::functions::restful::core_detect::probe_from(&probe_url, None, 2)
    });
    let view = monitor.view();
    let scripts = Arc::new(scripts);
    let commands = commands::Commands::new(
        Arc::clone(&scripts),
        [CoreSection::default(), CoreSection::default()],
        tx.clone(),
        client,
        cancel,
    );
    let mut app = App::new(
        CoreType::Mihomo,
        scripts,
        monitor,
        commands,
        tx,
        key::default_keymaps(),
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

    // Ready on startup -> API reachable, zero Status tasks submitted.
    pump_until_status(&mut app, &mut rx, &view, |s| {
        matches!(s, CoreStatus::Ready { .. })
    })
    .await;
    assert!(!view.api_unreachable());
    app.sync();
    assert!(!app.commands.is_busy());
    assert_eq!(view.service_status(CoreType::Mihomo), None);

    // Mismatch -> still API reachable, zero Status tasks submitted.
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

    // API goes offline -> Unreachable & api_unreachable = true; status_core transitions immediately to Stopped.
    mode.store(MODE_OFFLINE, Ordering::Release);
    let started = Instant::now();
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
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "expected immediate Unreachable -> Stopped transition, took {:?}",
        started.elapsed()
    );

    // External startup makes API Ready -> App::sync clears stale Inactive cache.
    mode.store(MODE_MIHOMO, Ordering::Release);
    app.on_event(Event::Core(CoreEvent::ConfigChanged));
    pump_until_status(&mut app, &mut rx, &view, |s| {
        matches!(s, CoreStatus::Ready { .. })
    })
    .await;
    assert!(!view.api_unreachable());
    app.sync();
    assert_eq!(view.service_status(CoreType::Mihomo), None);

    // Subsequent API failure while process is alive must report Unreachable, NOT stale Stopped.
    std::fs::write(&state_file, "active\n").unwrap();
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

    drop(app);
    drop(coordinator);
    stop.store(true, Ordering::Release);
    let _ = std::net::TcpStream::connect(addr);
    server.join().unwrap();
}

#[test]
fn terminal_event_batching_drains_in_popup_and_stops_on_popup_close_or_normal_key() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

    let mut h = TestHarness::idle(CoreType::Mihomo, Err("no scripts".into()));

    // Outside a popup, normal key presses stop the batch and mark dirty,
    // while ignored non-press events keep draining without marking dirty.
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

    // Dismiss help panel.
    assert!(!h.app.handle_terminal_event(
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
        &mut resized,
        &mut dirty,
    ));
    assert!(dirty);
    assert!(!h.app.help.is_active());

    // Inside an Input popup, typing and pasting continue draining until Enter closes the popup.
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

    // Closing the popup stops draining so trailing keys never bleed into the underlying page.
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
