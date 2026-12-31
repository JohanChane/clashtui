use std::collections::HashSet;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::actions::{Action, AppAction, keymaps_from_config};
use crate::tui::key::{
    ChordView, InputPolicy, Key, KeySequence, Keymaps, Match, Matcher, Scope, config,
};
use crate::tui::tab::{files, logs};

type DocList = Vec<(String, String)>;

fn try_maps(yaml: &str) -> anyhow::Result<Keymaps<Action>> {
    keymaps_from_config(serde_yml::from_str(yaml)?, "mihomo")
}

fn maps(yaml: &str) -> Keymaps<Action> {
    try_maps(yaml).unwrap()
}

fn press(input: &mut Matcher<'_, Action>, scope: Scope, key: &str) -> Match<Action> {
    input.feed(&key.parse().unwrap(), scope, scope)
}

fn resolve_in(map: &Keymaps<Action>, scope: Scope, keys: &[&str]) -> Option<Action> {
    let mut input = Matcher::new(map);
    let mut action = None;
    for text in keys {
        action = match press(&mut input, scope, text) {
            Match::Execute(act) => Some(act),
            _ => None,
        };
    }
    action
}

fn hint_rows<A>(view: &ChordView<'_, A>) -> DocList {
    view.rows()
        .map(|(key, desc)| (key, desc.to_owned()))
        .collect()
}

#[test]
fn reference_configuration_matches_all_builtin_bindings_and_unique_sources() {
    fn bindings(maps: &Keymaps<Action>, scope: Scope) -> Vec<(KeySequence, Action, &str)> {
        maps.effective_bindings(scope)
            .map(|(_, binding)| (binding.on, binding.action, binding.desc.as_str()))
            .collect()
    }

    let reference: serde_yml::Mapping = serde_yml::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/contrib/default_configs/default_keymap.yaml"
    )))
    .unwrap();
    for core in ["mihomo", "sing-box"] {
        let defaults = keymaps_from_config(serde_yml::Mapping::new(), core).unwrap();
        let compiled = keymaps_from_config(reference.clone(), core).unwrap();
        let sections = config::sections(reference.clone(), core).unwrap();
        let mut seen = HashSet::new();
        for scope in Scope::ALL {
            let entries = sections[&scope].as_sequence().unwrap();
            let expected = if scope == Scope::App {
                defaults.global_bindings()
            } else {
                defaults.page_bindings(scope)
            };
            assert_eq!(entries.len(), expected.len(), "{core}: {scope:?}");
            assert!(entries.iter().all(|entry| !entry["action"].is_null()));
            assert_eq!(
                bindings(&compiled, scope),
                bindings(&defaults, scope),
                "{core}: {scope:?}"
            );
            for b in expected.iter() {
                assert!(seen.insert(std::ptr::from_ref(b) as usize));
                assert_eq!(b.source_scope, scope);
            }
        }
    }

    // Wrong-scope actions are rejected cleanly at YAML load time.
    assert!(try_maps("file: {profile: [{on: x, action: Generate}]}").is_err());
    assert!(try_maps("file: {template: [{on: x, action: Update}]}").is_err());
    assert!(try_maps("app: [{on: x, action: Clear}]").is_err());
}

#[test]
fn inspection_expands_records_and_chord_candidates() {
    let maps = maps("app: [{on: [g, p], action: TabPrev, desc: Previous page}]");
    let text = maps.describe(Scope::Logs);
    assert!(text.contains("app\tg p\tApp(TabPrev)\tPrevious page\n"));
    assert!(text.contains("logs\tg g\tLogs(GoTop)\tGo to top\n"));
    assert!(text.contains("Prefix g: candidates [g="));
    assert_eq!(
        maps.effective_bindings(Scope::App).len(),
        maps.global_bindings().len()
    );
}

#[test]
fn core_specific_scopes_override_and_validate_only_for_selected_core() {
    let yaml = r#"app: [{on: x, action: Help}]
logs: [{on: x, action: Clear}]
mihomo:
  app: [{on: "<F2>", action: Quit}]
  logs: [{on: w, action: Clear}]
sing-box:
  logs: [{on: z, action: Clear}]
"#;
    let mihomo_maps = keymaps_from_config(serde_yml::from_str(yaml).unwrap(), "mihomo").unwrap();
    assert_eq!(
        resolve_in(&mihomo_maps, Scope::App, &["<F2>"]),
        Some(Action::App(AppAction::Quit))
    );
    assert_eq!(
        resolve_in(&mihomo_maps, Scope::Logs, &["w"]),
        Some(Action::Logs(logs::Action::Clear))
    );
    assert_eq!(resolve_in(&mihomo_maps, Scope::Logs, &["x"]), None);
    assert_eq!(resolve_in(&mihomo_maps, Scope::Logs, &["z"]), None);
    // For sing-box, `app.x` remains active while `sing-box.logs` replaces `logs.x` with `z`,
    // whereas if `sing-box.logs` is omitted, `app.x` and `logs.x` collide:
    let colliding =
        "app: [{on: x, action: Help}]\nlogs: [{on: x, action: Clear}]\nmihomo:\n  app: []";
    assert!(keymaps_from_config(serde_yml::from_str(colliding).unwrap(), "mihomo").is_ok());
    assert!(keymaps_from_config(serde_yml::from_str(colliding).unwrap(), "sing-box").is_err());
}

#[test]
fn global_tab_switching_shift_tab_and_overrides() {
    let default_maps = maps("{}");
    for event in [
        KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
        KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT),
    ] {
        assert_eq!(
            Matcher::new(&default_maps).feed(&event.into(), Scope::App, Scope::App),
            Match::Execute(Action::App(AppAction::TabPrev))
        );
    }

    let maps = maps(
        r#"app:
  - {on: "<F2>", action: TabLogs}
  - {on: [z, l], action: TabLogs}
  - {on: "6", action: null}
  - {on: "<S-Tab>", action: null}
  - {on: [g, p], action: TabPrev, desc: Previous page}
  - {on: ["<C-g>", r], action: RestartCoreService, desc: 重启核心}
  - {on: ["<C-g>", f], action: null}
  - {on: q, action: null}
  - {on: Q, action: Quit}
"#,
    );
    assert_eq!(
        maps.global_bindings()
            .iter()
            .filter(|b| b.action == Action::App(AppAction::TabLogs))
            .map(|b| b.key_text.as_str())
            .collect::<Vec<_>>(),
        ["5", "<F2>", "z l"]
    );
    assert!(
        maps.global_bindings()
            .iter()
            .all(|b| b.action != Action::App(AppAction::TabSettings))
    );
    assert_eq!(resolve_in(&maps, Scope::App, &["<S-Tab>"]), None);
    assert_eq!(
        resolve_in(&maps, Scope::App, &["g", "p"]),
        Some(Action::App(AppAction::TabPrev))
    );
    assert_eq!(resolve_in(&maps, Scope::App, &["q"]), None);
    assert_eq!(
        resolve_in(&maps, Scope::App, &["Q"]),
        Some(Action::App(AppAction::Quit))
    );
    assert_eq!(resolve_in(&maps, Scope::App, &["<C-g>", "f"]), None);
    assert_eq!(
        resolve_in(&maps, Scope::App, &["<C-g>", "r"]),
        Some(Action::App(AppAction::RestartCoreService))
    );
    let hints = maps
        .chord_view(Scope::App, "<C-g>".parse().unwrap())
        .unwrap();
    assert!(hints.rows().any(|(k, d)| k == "r" && d == "重启核心"));
    assert!(!hints.rows().any(|(k, _)| k == "f"));
}

#[test]
fn pending_chords_cancel_on_unmatched_key_focus_change_or_explicit_cancel() {
    let maps =
        maps("app: [{on: [g, p], action: TabPrev}]\nfile: {template: [{on: x, action: Preview}]}");
    let mut input = Matcher::new(&maps);

    // Default <C-g> chords execute and clear pending hints.
    assert_eq!(press(&mut input, Scope::App, "<C-g>"), Match::Pending);
    assert_eq!(input.hints(Scope::App).unwrap().bindings().len(), 4);
    assert_eq!(
        press(&mut input, Scope::App, "c"),
        Match::Execute(Action::App(AppAction::OpenClashtuiCoreDir))
    );
    assert!(input.hints(Scope::App).is_none());

    // Unmatched second keys consume the key without falling through to global single keys.
    for second in ["<Esc>", "q", "?", "<Tab>", "1", "<C-g>"] {
        assert_eq!(press(&mut input, Scope::Logs, "g"), Match::Pending);
        assert_eq!(press(&mut input, Scope::Logs, second), Match::Cancelled);
        assert!(input.hints(Scope::Logs).is_none());
    }
    assert_eq!(
        press(&mut input, Scope::Logs, "q"),
        Match::Execute(Action::App(AppAction::Quit))
    );

    // Focus change and explicit cancel clear pending chord state.
    press(&mut input, Scope::Profile, "g");
    assert!(input.hints(Scope::Template).is_none());
    assert!(matches!(
        press(&mut input, Scope::Template, "x"),
        Match::Execute(Action::Template(_))
    ));
    press(&mut input, Scope::Template, "g");
    input.cancel();
    assert!(input.hints(Scope::Template).is_none());
}

#[test]
fn cross_scope_collisions_shared_prefixes_and_help_chords() {
    for (yaml, scope, global_key, page_key) in [
        ("logs: [{on: q, action: Clear}]", "logs", "q", "q"),
        (
            "logs: [{on: ['<C-g>', c], action: Clear}]",
            "logs",
            "<C-g> c",
            "<C-g> c",
        ),
        ("app: [{on: g, action: Help}]", "connections", "g", "g g"),
        ("logs: [{on: [q, x], action: Clear}]", "logs", "q", "q x"),
        (
            "file: {profile: [{on: q, action: Preview}]}",
            "file.profile",
            "q",
            "q",
        ),
        (
            "file: {template: [{on: q, action: Preview}]}",
            "file.template",
            "q",
            "q",
        ),
    ] {
        let error = try_maps(yaml).err().unwrap().to_string();
        assert!(error.contains("key binding conflict"), "{error}");
        assert!(error.contains(&format!("`app` `{global_key}` (")));
        assert!(error.contains(&format!("`{scope}` `{page_key}` (")));
    }

    // Shared prefix across app & page merges candidates; help restricts to global candidates.
    let shared = maps(
        r#"app: [{on: [g, p], action: TabPrev, desc: Previous page}]
logs: [{on: [g, g], action: GoTop, desc: First log}, {on: [g, q], action: Clear}]
file:
  profile: [{on: x, action: Preview}]
  template: [{on: x, action: Preview}]
"#,
    );
    let mut input = Matcher::new(&shared);
    assert_eq!(press(&mut input, Scope::Logs, "g"), Match::Pending);
    assert_eq!(
        hint_rows(&input.hints(Scope::Logs).unwrap()),
        vec![
            ("g".into(), "First log".into()),
            ("p".into(), "Previous page".into()),
            ("q".into(), "Clear logs".into()),
        ]
    );
    assert_eq!(
        press(&mut input, Scope::Logs, "q"),
        Match::Execute(Action::Logs(logs::Action::Clear))
    );

    // Chords started while Help is active (`Scope::App`) expose only global candidates.
    input.feed(&"g".parse().unwrap(), Scope::Logs, Scope::App);
    assert_eq!(
        hint_rows(&input.hints(Scope::Logs).unwrap()),
        vec![("p".into(), "Previous page".into())]
    );
    assert_eq!(press(&mut input, Scope::Logs, "g"), Match::Cancelled);

    // Separate pages / panes can reuse the same key sequence.
    assert_eq!(
        press(&mut input, Scope::Profile, "x"),
        Match::Execute(Action::Profile(files::profile::Action::Preview))
    );
    assert_eq!(
        press(&mut input, Scope::Template, "x"),
        Match::Execute(Action::Template(files::template::Action::Preview))
    );

    // Unbinding global conflicts allows pages to claim those sequences.
    let rebound =
        maps("app: [{on: q, action: null}, {on: x, action: Quit}]\nlogs: [{on: q, action: Clear}]");
    assert_eq!(
        resolve_in(&rebound, Scope::Logs, &["q"]),
        Some(Action::Logs(logs::Action::Clear))
    );
    assert_eq!(
        resolve_in(&rebound, Scope::Logs, &["x"]),
        Some(Action::App(AppAction::Quit))
    );
}

mod windows_cross_scope {
    use super::*;

    fn feed_logs(input: &mut Matcher<'_, Action>, key: &str) -> Match<Action> {
        press(input, Scope::Logs, key)
    }

    #[test]
    fn default_help_accepts_windows_question_mark_without_a_second_binding() {
        let maps = maps("{}");
        let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
        for scope in Scope::ALL {
            let key: Key = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::SHIFT).into();
            assert_eq!(
                input.feed(&key, scope, scope),
                Match::Execute(Action::App(AppAction::Help))
            );
        }
        assert_eq!(
            feed_logs(&mut input, "<S-/>"),
            Match::Execute(Action::Logs(logs::Action::Search))
        );
    }

    #[test]
    fn exact_bindings_and_explicit_unbindings_control_windows_fallback() {
        for (yaml, expected) in [
            (
                "app: [{on: '!', action: TabPrev}]\nlogs: [{on: '<S-!>', action: Clear}]",
                Action::Logs(logs::Action::Clear),
            ),
            (
                "app: [{on: '<S-!>', action: TabPrev}]\nlogs: [{on: '!', action: Clear}]",
                Action::App(AppAction::TabPrev),
            ),
            (
                "app: [{on: '<S-!>', action: null}]\nlogs: [{on: '<S-!>', action: Clear}]",
                Action::Logs(logs::Action::Clear),
            ),
            (
                "app: [{on: '<S-!>', action: TabPrev}]\nlogs: [{on: '<S-!>', action: null}]",
                Action::App(AppAction::TabPrev),
            ),
        ] {
            let maps = maps(yaml);
            let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
            assert_eq!(feed_logs(&mut input, "<S-!>"), Match::Execute(expected));
        }

        for yaml in [
            "app: [{on: '<S-?>', action: null}]",
            "logs: [{on: '<S-?>', action: null}]",
        ] {
            let maps = maps(yaml);
            let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
            assert_eq!(feed_logs(&mut input, "<S-?>"), Match::Unmatched);
            assert_eq!(
                feed_logs(&mut input, "?"),
                Match::Execute(Action::App(AppAction::Help))
            );
            assert!(
                maps.effective_bindings(Scope::Logs)
                    .all(|(_, b)| b.key_text != "<S-?>")
            );
        }
    }

    #[test]
    fn windows_fallback_chords_respect_exact_priority_disabled_guards_and_help_scope() {
        let single_wins =
            maps("app: [{on: ['!', x], action: TabPrev}, {on: '<S-!>', action: Help}]");
        let mut input = Matcher::with_policy(&single_wins, InputPolicy::WindowsNative);
        assert!(!input.starts_chord(Scope::App, &"<S-!>".parse().unwrap()));
        assert_eq!(
            feed_logs(&mut input, "<S-!>"),
            Match::Execute(Action::App(AppAction::Help))
        );

        let exact_prefix =
            maps("app: [{on: '!', action: TabPrev}]\nlogs: [{on: ['<S-!>', x], action: Clear}]");
        let mut input = Matcher::with_policy(&exact_prefix, InputPolicy::WindowsNative);
        assert_eq!(feed_logs(&mut input, "<S-!>"), Match::Pending);
        assert_eq!(feed_logs(&mut input, "?"), Match::Cancelled);
        assert_eq!(feed_logs(&mut input, "<S-!>"), Match::Pending);
        assert_eq!(
            feed_logs(&mut input, "x"),
            Match::Execute(Action::Logs(logs::Action::Clear))
        );

        let fallback_second = maps(
            "logs: [{on: ['!', '?'], action: Clear}, {on: ['!', '<S-?>'], action: MoveUp}, {on: ['!', '/'], action: MoveDown}]",
        );
        let mut input = Matcher::with_policy(&fallback_second, InputPolicy::WindowsNative);
        for (second, action) in [
            ("<S-?>", logs::Action::MoveUp),
            ("?", logs::Action::Clear),
            ("<S-/>", logs::Action::MoveDown),
        ] {
            assert_eq!(feed_logs(&mut input, "<S-!>"), Match::Pending);
            assert_eq!(
                feed_logs(&mut input, second),
                Match::Execute(Action::Logs(action))
            );
        }

        let disabled = maps(
            "app: [{on: ['!', '<S-?>'], action: null}]\nlogs: [{on: ['!', '?'], action: Clear}, {on: '<S-!>', action: null}]",
        );
        let mut input = Matcher::with_policy(&disabled, InputPolicy::WindowsNative);
        assert_eq!(feed_logs(&mut input, "<S-!>"), Match::Unmatched);
        assert_eq!(feed_logs(&mut input, "!"), Match::Pending);
        assert_eq!(feed_logs(&mut input, "<S-?>"), Match::Cancelled);

        let help_chord = maps(
            "app: [{on: ['!', '?'], action: TabPrev}]\nlogs: [{on: ['!', '/'], action: Clear}]",
        );
        let mut input = Matcher::with_policy(&help_chord, InputPolicy::WindowsNative);
        assert_eq!(
            input.feed(&"<S-!>".parse().unwrap(), Scope::Logs, Scope::App),
            Match::Pending
        );
        assert_eq!(feed_logs(&mut input, "<S-/>"), Match::Cancelled);
        assert_eq!(
            input.feed(&"<S-!>".parse().unwrap(), Scope::Logs, Scope::App),
            Match::Pending
        );
        assert_eq!(
            feed_logs(&mut input, "<S-?>"),
            Match::Execute(Action::App(AppAction::TabPrev))
        );
    }

    #[test]
    fn connections_sort_chords_use_symmetric_keys_and_case_grouped_order() {
        use crate::tui::tab::connections;

        let default_maps = maps("{}");
        let hints = default_maps
            .chord_view(Scope::Connections, "s".parse().unwrap())
            .unwrap();
        assert_eq!(
            hint_rows(&hints),
            vec![
                ("c".into(), "Sort by Chains".into()),
                ("d".into(), "Sort by Download".into()),
                ("D".into(), "Sort by DL Speed".into()),
                ("h".into(), "Sort by Host".into()),
                ("l".into(), "Sort by Rule".into()),
                ("r".into(), "Reset Sort".into()),
                ("u".into(), "Sort by Upload".into()),
                ("U".into(), "Sort by UL Speed".into()),
            ]
        );

        for policy in [InputPolicy::Exact, InputPolicy::WindowsNative] {
            let mut input = Matcher::with_policy(&default_maps, policy);
            for (second, expected) in [
                ("d", connections::Action::SortByDownload),
                ("D", connections::Action::SortByDlSpeed),
                ("u", connections::Action::SortByUpload),
                ("U", connections::Action::SortByUlSpeed),
            ] {
                assert_eq!(
                    input.feed(
                        &"s".parse().unwrap(),
                        Scope::Connections,
                        Scope::Connections
                    ),
                    Match::Pending
                );
                assert_eq!(
                    input.feed(
                        &second.parse().unwrap(),
                        Scope::Connections,
                        Scope::Connections
                    ),
                    Match::Execute(Action::Connections(expected))
                );
            }
        }
    }
}
