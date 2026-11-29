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
    terminal.draw(|f| app.popup.render(f, f.area())).unwrap();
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
fn default_global_chords_execute_and_clear_pending_state() {
    let (map, docs) = compile_globals("[]").unwrap();
    let mut input = Matcher::new(&map);
    let prefix = "<C-g>".parse().unwrap();
    for (key, expected, description) in [
        ("c", GlobalAction::OpenCoreDataDir, "Open ClashTui core dir"),
        (
            "m",
            GlobalAction::OpenCoreInstallDir,
            "Open core dir (bin/config)",
        ),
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
        Some(AppAction::Global(GlobalAction::OpenCoreInstallDir))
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
            "OpenCoreDataDir",
            AppAction::Global(GlobalAction::OpenCoreDataDir),
        ),
        (
            "OpenCoreInstallDir",
            AppAction::Global(GlobalAction::OpenCoreInstallDir),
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

#[test]
fn terminal_event_batching_drains_in_popup_and_stops_on_popup_close_or_normal_key() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    const CHILD: &str = "CLASHTUI_TEST_BATCH_DRAIN";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tui::app::tests::terminal_event_batching_drains_in_popup_and_stops_on_popup_close_or_normal_key",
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

    let root = std::env::temp_dir().join(format!("clashtui-batch-drain-{}", fastrand::u64(..)));
    crate::config::init(Some(root.clone())).unwrap();
    key::load().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = runtime.enter();
    let mut app = App::new();

    // Outside a popup, normal key presses stop the batch, while ignored/resize events continue.
    let mut resized = false;
    assert!(!app.handle_terminal_event(
        Event::Key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE)),
        &mut resized
    ));
    assert!(app.help.is_active());
    assert!(app.handle_terminal_event(
        Event::Key(KeyEvent::new_with_kind(
            KeyCode::Char('?'),
            KeyModifiers::NONE,
            KeyEventKind::Release
        )),
        &mut resized
    ));
    assert!(app.handle_terminal_event(Event::Resize(120, 40), &mut resized));
    assert!(resized);
    assert!(!app.handle_terminal_event(Event::Paste("ignored".into()), &mut resized));
    assert!(app.help.is_active());
    // Dismiss help panel.
    assert!(!app.handle_terminal_event(
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
        &mut resized
    ));
    assert!(!app.help.is_active());

    // Inside an Input popup, typing and pasting continue draining until Enter closes the popup.
    let mut rx = popmsg::prelude::Input::new()
        .with_title("URL or File Path".into())
        .build_and_send();
    app.popup.sync();
    assert_eq!(app.popup.len(), 1);

    assert!(app.handle_terminal_event(Event::Paste("https://sub.test/".into()), &mut resized));
    for ch in "path".chars() {
        assert!(app.handle_terminal_event(
            Event::Key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)),
            &mut resized
        ));
        assert!(app.handle_terminal_event(
            Event::Key(KeyEvent::new_with_kind(
                KeyCode::Char(ch),
                KeyModifiers::NONE,
                KeyEventKind::Release
            )),
            &mut resized
        ));
    }
    assert_eq!(app.popup.len(), 1);

    // Closing the popup stops draining so trailing keys never bleed into the underlying page.
    assert!(!app.handle_terminal_event(
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        &mut resized
    ));
    assert_eq!(app.popup.len(), 0);
    assert_eq!(rx.try_recv().unwrap(), "https://sub.test/path");

    std::fs::remove_dir_all(root).unwrap();
}
