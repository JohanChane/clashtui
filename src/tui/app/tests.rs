use super::actions::GlobalAction;
use super::*;
use crate::tui::key::{self, Keymaps, Match, Matcher, Scope};

#[test]
fn core_switch_failure_stays_open_and_success_exits_on_any_key() {
    use crate::config::CoreType;
    const CHILD: &str = "CLASHTUI_TEST_CORE_SWITCH_NOTICE";
    // Config, keymaps and QUIT are process-global; isolate this app-level test.
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tui::app::tests::core_switch_failure_stays_open_and_success_exits_on_any_key",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let root = std::env::temp_dir().join(format!("clashtui-switch-notice-{}", fastrand::u64(..)));
    crate::config::init(Some(root.clone())).unwrap();
    key::load().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = runtime.enter();
    let mut app = App::new();
    app.core_switch_done(
        CoreType::Mihomo,
        CoreType::Singbox,
        &Err(anyhow::anyhow!("disk full")),
    );
    assert!(app.switched_core.is_none());
    assert!(!QUIT.load(Ordering::Relaxed));
    app.popup.sync();
    assert!(app.popup.check());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal.draw(|f| app.popup.render(f)).unwrap();
    let screen = |terminal: &ratatui::Terminal<ratatui::backend::TestBackend>| -> String {
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    };
    assert!(screen(&terminal).contains("Failed to switch core to sing-box: disk full"));
    app.handle_key_event(&"<Enter>".parse().unwrap());
    assert!(!QUIT.load(Ordering::Relaxed));

    app.core_switch_done(CoreType::Mihomo, CoreType::Singbox, &Ok(()));
    assert_eq!(app.switched_core, Some(CoreType::Singbox));
    assert!(!QUIT.load(Ordering::Relaxed));
    terminal
        .draw(|f| render_core_switched(CoreType::Singbox, f))
        .unwrap();
    assert!(screen(&terminal).contains("Switched to sing-box."));
    assert!(screen(&terminal).contains("Press any key to exit clashtui."));
    for key in ["x", "q", "<Esc>", "<Tab>", "<C-c>", "<Enter>"] {
        QUIT.store(false, Ordering::Relaxed);
        app.handle_key_event(&key.parse().unwrap());
        assert!(QUIT.load(Ordering::Relaxed), "did not exit for {key}");
    }
    assert!(
        app.commands
            .submit(CoreType::Mihomo, crate::scripts::ActionRequest::Status)
            .is_err()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn offline_profile_apply_shows_bottom_notice_without_popup() {
    use crate::config::CoreType;
    use crate::functions::service::CoreReloadOutcome;
    const CHILD: &str = "CLASHTUI_TEST_PROFILE_SAVED_NOTICE";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tui::app::tests::offline_profile_apply_shows_bottom_notice_without_popup",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let root = std::env::temp_dir().join(format!("clashtui-saved-notice-{}", fastrand::u64(..)));
    crate::config::init(Some(root.clone())).unwrap();
    key::load().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = runtime.enter();
    let mut app = App::new();

    app.profile_applied(CoreType::Singbox, true, &Ok(CoreReloadOutcome::ReloadedApi));
    assert!(app.notice.is_none());

    app.profile_applied(CoreType::Singbox, true, &Ok(CoreReloadOutcome::Saved));
    let expected = "Profile saved (sing-box service is not running)";
    assert_eq!(app.notice.as_ref().map(|(m, _)| m.as_str()), Some(expected));
    app.popup.sync();
    assert!(!app.popup.check());

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 10)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let bottom_row: String = (0..80)
        .map(|x| terminal.backend().buffer()[(x, 9)].symbol())
        .collect();
    assert!(bottom_row.contains(expected), "bottom row: {bottom_row:?}");

    // Expired notice is cleared during sync.
    app.notice = Some((
        expected.into(),
        std::time::Instant::now() - std::time::Duration::from_secs(1),
    ));
    app.sync();
    assert!(app.notice.is_none());

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn default_global_chords_execute_and_clear_pending_state() {
    let (map, docs) = compile_globals("[]").unwrap();
    let mut input = Matcher::new(&map);
    let prefix = "<C-g>".parse().unwrap();
    for (key, expected, description) in [
        (
            "c",
            GlobalAction::OpenClashtuiCoreDir,
            "Open ClashTui core dir",
        ),
        ("m", GlobalAction::OpenCoreConfigDir, "Open core config dir"),
        (
            "f",
            GlobalAction::RestartCoreService,
            "Restart core service",
        ),
        (
            "t",
            GlobalAction::CloseAllConnections,
            "Close all connections",
        ),
    ] {
        assert!(matches!(
            input.feed(&prefix, Scope::App, Scope::App),
            Match::Pending
        ));
        let hints = input.hints(Scope::App).unwrap();
        assert_eq!(hints.prefix, prefix);
        assert_eq!(hints.bindings().len(), 4);
        assert!(
            hints
                .rows()
                .any(|(candidate, desc)| candidate == key && desc == description)
        );
        assert!(
            matches!(input.feed(&key.parse().unwrap(), Scope::App, Scope::App),
            Match::Execute(key::Action::App(AppAction::Global(action))) if action == expected)
        );
        assert!(input.hints(Scope::App).is_none());
        assert!(docs.contains(&(format!("<C-g> {key}"), description.into())));
    }
    for key in ["<Esc>", "q", "?", "<Tab>", "1", "x"] {
        input.feed(&prefix, Scope::App, Scope::App);
        assert!(matches!(
            input.feed(&key.parse().unwrap(), Scope::App, Scope::App),
            Match::Cancelled
        ));
        assert!(input.hints(Scope::App).is_none());
    }
    input.feed(&prefix, Scope::App, Scope::App);
    input.cancel();
    assert!(input.hints(Scope::App).is_none());
    assert!(matches!(
        input.feed(&"q".parse().unwrap(), Scope::App, Scope::App),
        Match::Execute(key::Action::App(AppAction::Quit))
    ));
    assert!(matches!(
        input.feed(&"?".parse().unwrap(), Scope::App, Scope::App),
        Match::Execute(key::Action::App(AppAction::Help))
    ));
}

fn global_maps(value: serde_yml::Value) -> anyhow::Result<Keymaps> {
    let bindings = km::bindings(value)?;
    Keymaps::from_bindings([(Scope::App, bindings)].into())
}

fn compile_globals(yaml: &str) -> anyhow::Result<(Keymaps, Vec<(String, String)>)> {
    let maps = global_maps(serde_yml::from_str(yaml)?)?;
    let docs = maps
        .global_bindings()
        .iter()
        .map(|b| (b.key_text.clone(), b.desc.clone()))
        .collect();
    Ok((maps, docs))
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
fn previous_tab_normalizes_shift_tab_and_supports_rebinding() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let (map, docs) = compile_globals("[]").unwrap();
    for event in [
        KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
        KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT),
    ] {
        assert!(matches!(
            Matcher::new(&map).feed(&event.into(), Scope::App, Scope::App),
            Match::Execute(key::Action::App(AppAction::TabPrev))
        ));
    }
    assert!(matches!(
        resolve_global(&map, &["<Tab>"]),
        Some(AppAction::TabNext)
    ));
    assert!(docs.contains(&("<S-Tab>".into(), "Tab Previous".into())));

    let (map, docs) = compile_globals(
        "- {on: '<S-Tab>', action: null}\n- {on: [g, p], action: TabPrev, desc: Previous page}",
    )
    .unwrap();
    assert!(resolve_global(&map, &["<S-Tab>"]).is_none());
    assert!(matches!(
        resolve_global(&map, &["g", "p"]),
        Some(AppAction::TabPrev)
    ));
    assert!(docs.contains(&("g p".into(), "Previous page".into())));
    assert!(!docs.iter().any(|(key, _)| key == "<S-Tab>"));
}

#[test]
fn global_overrides_add_replace_unbind_and_update_hints() {
    let (map, docs) = compile_globals(
        r#"
- {on: ["<C-g>", r], action: RestartCoreService, desc: 重启核心}
- {on: ["<C-g>", f], action: null}
- {on: ["<C-g>", c], action: CloseAllConnections, desc: Close instead}
- {on: "<F1>", action: Help}
- {on: q, action: null}
- {on: Q, action: Quit}
- {on: "1", action: null}
- {on: x, action: TabStatus, desc: Custom status}
"#,
    )
    .unwrap();
    assert!(matches!(
        resolve_global(&map, &["<C-g>", "r"]),
        Some(AppAction::Global(GlobalAction::RestartCoreService))
    ));
    assert!(matches!(
        resolve_global(&map, &["<C-g>", "c"]),
        Some(AppAction::Global(GlobalAction::CloseAllConnections))
    ));
    assert!(matches!(
        resolve_global(&map, &["<C-g>", "m"]),
        Some(AppAction::Global(GlobalAction::OpenCoreConfigDir))
    ));
    assert!(resolve_global(&map, &["<C-g>", "f"]).is_none());
    assert!(resolve_global(&map, &["q"]).is_none());
    assert!(resolve_global(&map, &["1"]).is_none());
    assert!(matches!(
        resolve_global(&map, &["Q"]),
        Some(AppAction::Quit)
    ));
    assert!(matches!(
        resolve_global(&map, &["<F1>"]),
        Some(AppAction::Help)
    ));
    assert!(matches!(
        resolve_global(&map, &["x"]),
        Some(AppAction::Tab(TabTarget::Status))
    ));
    assert!(docs.contains(&("x".into(), "Custom status".into())));
    assert!(
        !docs
            .iter()
            .any(|(key, _)| ["1", "1~7", "q", "<C-g> f"].contains(&key.as_str()))
    );
    let hints = map
        .chord_view(Scope::App, "<C-g>".parse().unwrap())
        .unwrap();
    assert!(
        hints
            .rows()
            .any(|(key, desc)| key == "r" && desc == "重启核心")
    );
    assert!(
        hints
            .rows()
            .any(|(key, desc)| key == "c" && desc == "Close instead")
    );
    assert!(!hints.rows().any(|(key, _)| key == "f"));
}

#[test]
fn all_global_actions_have_plain_names_and_reject_parameters() {
    for (name, expected) in [
        ("Quit", AppAction::Quit),
        ("Help", AppAction::Help),
        ("TabNext", AppAction::TabNext),
        ("TabPrev", AppAction::TabPrev),
        ("TabStatus", AppAction::Tab(TabTarget::Status)),
        ("TabFile", AppAction::Tab(TabTarget::File)),
        ("TabProxies", AppAction::Tab(TabTarget::Proxies)),
        ("TabConnections", AppAction::Tab(TabTarget::Connections)),
        ("TabLogs", AppAction::Tab(TabTarget::Logs)),
        ("TabSettings", AppAction::Tab(TabTarget::Settings)),
        ("TabCoreSrvCtl", AppAction::Tab(TabTarget::CoreSrvCtl)),
        (
            "OpenClashtuiCoreDir",
            AppAction::Global(GlobalAction::OpenClashtuiCoreDir),
        ),
        (
            "OpenCoreConfigDir",
            AppAction::Global(GlobalAction::OpenCoreConfigDir),
        ),
        (
            "RestartCoreService",
            AppAction::Global(GlobalAction::RestartCoreService),
        ),
        (
            "CloseAllConnections",
            AppAction::Global(GlobalAction::CloseAllConnections),
        ),
    ] {
        let (map, _) = compile_globals(&format!("- {{on: '<F2>', action: {name}}}")).unwrap();
        assert!(resolve_global(&map, &["<F2>"]) == Some(expected), "{name}");
    }
    for yaml in [
        "- {on: x, action: Tab1}",
        "- {on: x, action: Tab7}",
        "- {on: x, action: Tab0}",
        "- {on: x, action: Tab8}",
        "- {on: x, action: 'Tab 3'}",
        "- {on: x, action: {Tab: 3}}",
        "- {on: x, action: {Global: RestartCoreService}}",
        "- {on: x, exec: 'echo hello'}",
        "- {on: x, action: Clear}",
        "common: {}",
        "- {on: ['<C-g>'], action: Help}",
        "- {on: x, action: Help}\n- {on: x, action: Quit}",
    ] {
        assert!(compile_globals(yaml).is_err(), "accepted {yaml}");
    }
}

#[test]
fn core_specific_app_scope_overrides_common_and_inherits_defaults() {
    let input = serde_yml::from_str(
        r#"
app: [{on: x, action: Help}]
mihomo:
  app: [{on: y, action: Quit}]
"#,
    )
    .unwrap();
    let mut scopes = key::config::sections(input, "mihomo").unwrap();
    let map = global_maps(scopes.remove(&Scope::App).unwrap()).unwrap();
    assert!(resolve_global(&map, &["x"]).is_none());
    assert!(matches!(
        resolve_global(&map, &["y"]),
        Some(AppAction::Quit)
    ));
    assert!(matches!(
        resolve_global(&map, &["q"]),
        Some(AppAction::Quit)
    ));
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
    let screen: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(screen.contains("1 Status"));
    assert!(screen.contains("2 File"));
    assert!(screen.contains("5 Logs"));
    assert!(screen.contains("6 Settings"));
    assert!(!screen.contains("8 Status"));
    assert!(!screen.contains("1 Logs"));
    assert!(!screen.contains("z f File"));
}

fn drain_commands(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while app.commands.is_busy() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for commands to finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
        app.sync();
    }
}

#[test]
fn status_polling_is_on_demand_and_cleans_cache_on_tab_leave() {
    use crate::config::CoreType;
    use crate::scripts::ServiceState;
    const CHILD: &str = "CLASHTUI_TEST_STATUS_ON_DEMAND";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tui::app::tests::status_polling_is_on_demand_and_cleans_cache_on_tab_leave",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let root = std::env::temp_dir().join(format!("clashtui-status-poll-{}", fastrand::u64(..)));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join(crate::scripts::config::FILE_NAME),
        r#"{"root":".","actions":[]}"#,
    )
    .unwrap();
    crate::config::init(Some(root.clone())).unwrap();
    key::load().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = runtime.enter();
    let mut app = App::new();

    let current = crate::config::CONFIG.current_core();
    let other = CoreType::ALL[1 - current.index()];

    // 1. Non-CoreSrvCtl tab while API is reachable (or before first failure): zero Status tasks.
    assert!(!monitor::is_api_unreachable());
    app.sync();
    app.sync();
    assert!(!app.commands.is_busy());
    assert_eq!(monitor::service_status(current), None);
    assert_eq!(monitor::service_status(other), None);

    // 2. Non-CoreSrvCtl tab while API is unreachable: polls current core only, never other core.
    monitor::set_api_unreachable(true);
    let before = std::time::Instant::now();
    app.sync();
    assert!(app.commands.is_busy());
    assert!(app.monitor.status_due(current) > before);
    assert!(app.monitor.status_due(other) <= std::time::Instant::now());
    drain_commands(&mut app);
    assert_eq!(
        monitor::service_status(current),
        Some(Ok(ServiceState::Unsupported))
    );
    assert_eq!(monitor::service_status(other), None);
    assert!(!app.commands.is_busy());

    // 3. monitor.invalidate clears SERVICE_STATUS and API_UNREACHABLE so sync waits for probe.
    app.monitor.invalidate(current);
    assert!(!monitor::is_api_unreachable());
    assert_eq!(monitor::service_status(current), None);
    app.sync();
    assert!(!app.commands.is_busy());

    // 4. Entering CoreSrvCtl polls current core first, then other core immediately after.
    app.switch_tab(TabTarget::CoreSrvCtl as u8);
    let before = std::time::Instant::now();
    app.sync();
    assert!(app.commands.is_busy());
    assert_eq!(app.monitor.next_status_core(), other);
    assert!(app.monitor.status_due(current) > before);
    assert!(app.monitor.status_due(other) <= std::time::Instant::now());

    // Wait for current core to finish; the same sync immediately dispatches other core.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while monitor::service_status(current).is_none() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
        app.sync();
    }
    assert_eq!(
        monitor::service_status(current),
        Some(Ok(ServiceState::Unsupported))
    );
    assert!(
        app.commands.is_busy() || monitor::service_status(other).is_some(),
        "CoreSrvCtl should immediately poll the other core"
    );
    drain_commands(&mut app);
    assert_eq!(
        monitor::service_status(other),
        Some(Ok(ServiceState::Unsupported))
    );

    // 5. Leaving CoreSrvCtl while a Status query is in flight clears both caches, resets next_status,
    // and discards the in-flight Status result when it finishes.
    monitor::set_service_status(current, Some(Ok(ServiceState::Active)));
    monitor::set_service_status(other, Some(Ok(ServiceState::Inactive)));
    app.monitor.set_next_status_core(current);
    app.monitor.set_status_due(
        current,
        std::time::Instant::now() - std::time::Duration::from_secs(1),
    );
    app.sync();
    assert!(app.commands.is_busy());
    assert_eq!(app.monitor.next_status_core(), other);

    app.switch_tab(TabTarget::Status as u8);
    // Let the in-flight Status worker finish before sync polls it, ensuring CommandEvent::Status is filtered.
    std::thread::sleep(std::time::Duration::from_millis(30));
    app.sync();
    drain_commands(&mut app);
    assert_eq!(monitor::service_status(current), None);
    assert_eq!(monitor::service_status(other), None);
    assert_eq!(app.monitor.next_status_core(), current);
    assert!(app.monitor.status_due(current) <= std::time::Instant::now());
    assert!(app.monitor.status_due(other) <= std::time::Instant::now());

    // 6. File tab never polls status_core even while API is unreachable, and clears cached status.
    monitor::set_api_unreachable(true);
    monitor::set_service_status(current, Some(Ok(ServiceState::Inactive)));
    app.switch_tab(TabTarget::File as u8);
    app.sync();
    app.sync();
    assert_eq!(monitor::service_status(current), None);
    assert_eq!(monitor::service_status(other), None);
    assert!(!app.commands.is_busy());

    // 7. Recovering API on non-CoreSrvCtl tab clears stale SERVICE_STATUS cache.
    app.switch_tab(TabTarget::Status as u8);
    monitor::set_service_status(current, Some(Ok(ServiceState::Inactive)));
    monitor::set_api_unreachable(false);
    app.sync();
    assert_eq!(monitor::service_status(current), None);
    assert!(!app.commands.is_busy());

    // 8. Idle wakeup schedule: while the core is not Ready, all non-CoreSrvCtl tabs have zero
    // timer wakeups (0 Hz). Once the core becomes Ready, Status/Proxies/Connections resume their
    // periodic Tick while File, Logs (paused), and Settings stay quiet; bottom notices schedule
    // their exact expiry.
    app.hub.start();
    monitor::set_status(event::CoreStatus::Stopped);
    for offline_tab in [
        TabTarget::Status,
        TabTarget::Proxies,
        TabTarget::Connections,
        TabTarget::File,
        TabTarget::Logs,
        TabTarget::Settings,
    ] {
        app.switch_tab(offline_tab as u8);
        app.sync();
        assert_eq!(
            app.next_wakeup(std::time::Instant::now()),
            None,
            "{offline_tab:?} should have no timer wakeup while core is not Ready"
        );
    }

    let ready = event::CoreStatus::Ready {
        version: "test".into(),
    };
    app.switch_tab(TabTarget::Status as u8);
    app.sync();
    monitor::set_status(ready.clone());
    let now = std::time::Instant::now();
    app.sync();
    let status_wake = app
        .next_wakeup(now)
        .expect("Status tab should resume its 5s tick once core is Ready");
    assert!(status_wake >= now + std::time::Duration::from_secs(4));

    // Proxies and Connections also resume their ticks when Ready and stop when offline again.
    for (tab, min_delay) in [
        (TabTarget::Proxies, std::time::Duration::from_secs(4)),
        (
            TabTarget::Connections,
            std::time::Duration::from_millis(500),
        ),
    ] {
        monitor::set_status(event::CoreStatus::Stopped);
        app.switch_tab(tab as u8);
        app.sync();
        assert_eq!(app.next_wakeup(std::time::Instant::now()), None);
        monitor::set_status(ready.clone());
        let now = std::time::Instant::now();
        app.sync();
        let wake = app
            .next_wakeup(now)
            .unwrap_or_else(|| panic!("{tab:?} should schedule tick when core is Ready"));
        assert!(wake >= now + min_delay);
    }

    for quiet_tab in [TabTarget::File, TabTarget::Logs, TabTarget::Settings] {
        app.switch_tab(quiet_tab as u8);
        app.sync();
        assert_eq!(
            app.next_wakeup(std::time::Instant::now()),
            None,
            "{quiet_tab:?} should have no timer wakeup while idle"
        );
    }

    app.show_notice("Saved");
    let notice_until = app.notice.as_ref().unwrap().1;
    assert_eq!(
        app.next_wakeup(std::time::Instant::now()),
        Some(notice_until)
    );

    // Popups wake WAKE_UI immediately without relying on a frame timer.
    runtime.block_on(async {
        let _ = tokio::time::timeout(std::time::Duration::ZERO, WAKE_UI.notified()).await;
        Confirm::err("popup wake check");
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(10), WAKE_UI.notified())
                .await
                .is_ok()
        );
    });

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn monitor_wakes_immediately_on_service_status_and_avoids_stale_stopped() {
    use crate::config::CoreType;
    use crate::scripts::ServiceState;
    use crate::tui::event::{CoreEvent, CoreStatus, Event};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU8;
    use std::time::{Duration, Instant};

    const CHILD: &str = "CLASHTUI_TEST_MONITOR_WAKE_AND_STALE";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tui::app::tests::monitor_wakes_immediately_on_service_status_and_avoids_stale_stopped",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    const MODE_OFFLINE: u8 = 0;
    const MODE_MIHOMO: u8 = 1;
    const MODE_SINGBOX: u8 = 2;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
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

    let root = std::env::temp_dir().join(format!("clashtui-monitor-wake-{}", fastrand::u64(..)));
    std::fs::create_dir_all(root.join("mihomo")).unwrap();
    std::fs::write(root.join("config.yaml"), "{}\n").unwrap();
    std::fs::write(
        root.join("mihomo").join("core_override_config.yaml"),
        format!("external-controller: {addr}\n"),
    )
    .unwrap();
    let state_file = root.join("state.txt");
    std::fs::write(&state_file, "inactive\n").unwrap();
    #[cfg(unix)]
    let status_cmd = serde_json::json!({
        "program": "/bin/sh",
        "args": ["-c", "cat state.txt"],
        "interactive": false
    });
    #[cfg(windows)]
    let status_cmd = serde_json::json!({
        "program": "cmd.exe",
        "args": ["/c", "type", "state.txt"],
        "interactive": false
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
    crate::config::init(Some(root.clone())).unwrap();
    key::load().unwrap();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    runtime.block_on(async {
        let mut inbox = event::Inbox::open();
        let mut app = App::new();

        async fn recv_status(inbox: &mut event::Inbox, timeout: Duration) -> CoreStatus {
            tokio::time::timeout(timeout, async {
                loop {
                    if let Some(Event::Core(CoreEvent::StatusChanged(status))) = inbox.recv().await
                    {
                        return status;
                    }
                }
            })
            .await
            .expect("timed out waiting for StatusChanged")
        }

        async fn poll_status_via_sync(app: &mut App, core: CoreType, expected: ServiceState) {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                app.sync();
                if monitor::service_status(core) == Some(Ok(expected)) && !app.commands.is_busy() {
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {core} status {expected:?}, got {:?}",
                    monitor::service_status(core)
                );
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }

        // Ready on startup -> API reachable, zero Status tasks submitted.
        assert!(matches!(
            recv_status(&mut inbox, Duration::from_secs(2)).await,
            CoreStatus::Ready { .. }
        ));
        assert!(!monitor::is_api_unreachable());
        app.sync();
        assert!(!app.commands.is_busy());
        assert_eq!(monitor::service_status(CoreType::Mihomo), None);

        // Mismatch -> still API reachable, zero Status tasks submitted.
        mode.store(MODE_SINGBOX, Ordering::Release);
        app.on_event(Event::Core(CoreEvent::ConfigChanged));
        assert!(matches!(
            recv_status(&mut inbox, Duration::from_secs(2)).await,
            CoreStatus::Mismatch {
                running: CoreType::Singbox
            }
        ));
        assert!(!monitor::is_api_unreachable());
        app.sync();
        assert!(!app.commands.is_busy());

        // API goes offline -> Unreachable & API_UNREACHABLE = true.
        mode.store(MODE_OFFLINE, Ordering::Release);
        app.on_event(Event::Core(CoreEvent::ConfigChanged));
        assert!(matches!(
            recv_status(&mut inbox, Duration::from_secs(2)).await,
            CoreStatus::Unreachable { .. }
        ));
        assert!(monitor::is_api_unreachable());

        // App::sync submits status_core for current core only; Inactive wakes CoreMonitor immediately
        // to switch to Stopped without waiting for the 2s PERIOD.
        let started = Instant::now();
        poll_status_via_sync(&mut app, CoreType::Mihomo, ServiceState::Inactive).await;
        assert_eq!(monitor::service_status(CoreType::Singbox), None);
        assert_eq!(
            recv_status(&mut inbox, Duration::from_secs(1)).await,
            CoreStatus::Stopped
        );
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "expected immediate Wake::Status wakeup, took {:?}",
            started.elapsed()
        );

        // External startup makes API Ready -> App::sync clears stale Inactive cache.
        mode.store(MODE_MIHOMO, Ordering::Release);
        app.on_event(Event::Core(CoreEvent::ConfigChanged));
        assert!(matches!(
            recv_status(&mut inbox, Duration::from_secs(2)).await,
            CoreStatus::Ready { .. }
        ));
        assert!(!monitor::is_api_unreachable());
        app.sync();
        assert_eq!(monitor::service_status(CoreType::Mihomo), None);

        // Subsequent API failure while process is alive must report Unreachable, NOT stale Stopped.
        std::fs::write(&state_file, "active\n").unwrap();
        mode.store(MODE_OFFLINE, Ordering::Release);
        app.on_event(Event::Core(CoreEvent::ConfigChanged));
        assert!(matches!(
            recv_status(&mut inbox, Duration::from_secs(2)).await,
            CoreStatus::Unreachable { .. }
        ));
        poll_status_via_sync(&mut app, CoreType::Mihomo, ServiceState::Active).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(matches!(monitor::status(), CoreStatus::Unreachable { .. }));
    });

    stop.store(true, Ordering::Release);
    let _ = std::net::TcpStream::connect(addr);
    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
