use std::collections::HashSet;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_yml::Value;

use super::actions::{Action, AppAction, default_bindings, keymaps_from_config, resolve_scope};
use crate::tui::key::{
    BindingView, ChordView, InputPolicy, Key, KeySequence, Keymaps, Match, Matcher, Scope, config,
};
use crate::tui::tab::{files, logs};

fn maps(yaml: &str) -> Keymaps<Action> {
    keymaps_from_config(serde_yml::from_str(yaml).unwrap(), "mihomo").unwrap()
}

fn try_maps(yaml: &str) -> anyhow::Result<Keymaps<Action>> {
    keymaps_from_config(serde_yml::from_str(yaml)?, "mihomo")
}

type DocList = Vec<(String, String)>;

fn docs<A>(view: BindingView<'_, A>) -> DocList {
    view.iter()
        .map(|b| (b.key_text.clone(), b.desc.clone()))
        .collect()
}

fn hint_rows<A>(view: &ChordView<'_, A>) -> DocList {
    view.rows()
        .map(|(key, desc)| (key, desc.to_owned()))
        .collect()
}

fn scope_docs(scope: Scope, overrides: Value) -> anyhow::Result<Vec<(String, String)>> {
    let (name, overrides) = match scope {
        Scope::Profile => (
            "file",
            Value::Mapping([("profile".into(), overrides)].into_iter().collect()),
        ),
        Scope::Template => (
            "file",
            Value::Mapping([("template".into(), overrides)].into_iter().collect()),
        ),
        _ => (scope.name(), overrides),
    };
    let maps = keymaps_from_config([(name.into(), overrides)].into_iter().collect(), "mihomo")?;
    Ok(docs(maps.page_bindings(scope)))
}

#[test]
fn source_records_are_unique_and_global_ids_are_shared_by_every_lookup() {
    let maps = maps("{}");
    let mut seen = HashSet::new();
    for scope in Scope::ALL {
        let bindings = if scope == Scope::App {
            maps.global_bindings()
        } else {
            maps.page_bindings(scope)
        };
        let list: Vec<_> = bindings.iter().collect();
        for &b in &list {
            assert!(
                seen.insert(std::ptr::from_ref(b) as usize),
                "a binding belongs to exactly one source"
            );
            assert_eq!(b.source_scope, scope);
        }
        assert!(
            list.windows(2)
                .all(|pair| pair[0].key_text <= pair[1].key_text)
        );

        let mut matcher = Matcher::new(&maps);
        for global in maps.global_bindings().iter() {
            let mut res = Match::Unmatched;
            for key in global.on.as_slice() {
                res = matcher.feed(key, scope, scope);
            }
            assert_eq!(res, Match::Execute(global.action), "{scope:?}");
        }
    }
    assert_eq!(
        seen.len(),
        Scope::ALL
            .into_iter()
            .map(|s| if s == Scope::App {
                maps.global_bindings().len()
            } else {
                maps.page_bindings(s).len()
            })
            .sum::<usize>()
    );
}

#[test]
fn global_bindings_keep_tab_aliases_and_omit_fully_unbound_targets() {
    let maps = maps(
        "app: [{on: '<F2>', action: TabLogs}, {on: [z, l], action: TabLogs}, {on: '6', action: null}]",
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
}

#[test]
fn inspection_expands_records_and_chord_candidates() {
    let maps = maps("app: [{on: [g, p], action: TabPrev, desc: Previous page}]");
    let text = maps.describe(Scope::Logs);
    assert!(text.contains("app\tg p\tApp(TabPrev)\tPrevious page\n"));
    assert!(text.contains("logs\tg g\tLogs(GoTop)\tGo to top\n"));
    assert!(text.contains("Prefix g: candidates [g="));
    let keys: Vec<_> = maps
        .effective_bindings(Scope::Logs)
        .map(|(_, b)| b.key_text.as_str())
        .collect();
    assert!(keys.windows(2).all(|pair| pair[0] <= pair[1]));
    assert_eq!(
        maps.effective_bindings(Scope::App).len(),
        maps.global_bindings().len()
    );
}

#[test]
fn core_specific_scopes_override_common_only_for_selected_core() {
    let yaml = "app: [{on: x, action: Help}]\nlogs: [{on: x, action: Clear}]\nfile:\n  profile: [{on: e, action: Edit}]\nmihomo:\n  app: [{on: y, action: Quit}]\n  logs: [{on: y, action: Clear}]\n  file:\n    template: [{on: p, action: Preview}]\nsing-box:\n  logs: [{on: z, action: Clear}]";
    let input = serde_yml::from_str(yaml).unwrap();
    let mut map = config::sections(input, "mihomo").unwrap();
    assert!(map.contains_key(&Scope::Profile));
    assert!(map.contains_key(&Scope::Template));

    let logs_bindings = resolve_scope(
        logs::default_bindings(),
        map.remove(&Scope::Logs).unwrap(),
        Action::Logs,
    )
    .unwrap();
    let logs_maps = Keymaps::from_bindings([(Scope::Logs, logs_bindings)].into()).unwrap();
    let mut logs_matcher = Matcher::new(&logs_maps);
    assert_eq!(
        logs_matcher.feed(&"y".parse().unwrap(), Scope::Logs, Scope::Logs),
        Match::Execute(Action::Logs(logs::Action::Clear))
    );
    assert_eq!(
        logs_matcher.feed(&"x".parse().unwrap(), Scope::Logs, Scope::Logs),
        Match::Unmatched
    );
    assert_eq!(
        logs_matcher.feed(&"z".parse().unwrap(), Scope::Logs, Scope::Logs),
        Match::Unmatched
    );

    let app_bindings = resolve_scope(
        default_bindings(),
        map.remove(&Scope::App).unwrap(),
        Action::App,
    )
    .unwrap();
    let app_maps = Keymaps::from_bindings([(Scope::App, app_bindings)].into()).unwrap();
    let mut app_matcher = Matcher::new(&app_maps);
    assert_eq!(
        app_matcher.feed(&"x".parse().unwrap(), Scope::App, Scope::App),
        Match::Unmatched
    );
    assert_eq!(
        app_matcher.feed(&"y".parse().unwrap(), Scope::App, Scope::App),
        Match::Execute(Action::App(AppAction::Quit))
    );
    assert_eq!(
        app_matcher.feed(&"q".parse().unwrap(), Scope::App, Scope::App),
        Match::Execute(Action::App(AppAction::Quit))
    );
}

#[test]
fn file_actions_use_plain_names_and_reject_nested_actions() {
    for (name, description) in [
        ("Import", "Import (URL or file)"),
        ("Delete", "Delete"),
        ("Edit", "Edit"),
        ("Preview", "Preview"),
        ("Update", "Update"),
        ("UpdateAll", "Update all"),
        ("Search", "Search/Filter"),
        ("Check", "Check config"),
        ("FzfFind", "Find profile"),
        ("ToggleNoPp", "Toggle no proxy-provider"),
        ("ToggleUpdateWithProxy", "Toggle update with proxy"),
        ("Traffic", "Show traffic"),
        ("GoTop", "Go to top"),
        ("GoBottom", "Go to bottom"),
    ] {
        let input = serde_yml::from_str(&format!("- {{on: x, action: {name}}}")).unwrap();
        let docs = scope_docs(Scope::Profile, input).unwrap();
        assert!(docs.contains(&("x".into(), description.into())), "{name}");
    }
    for (name, description) in [
        ("Generate", "Generate"),
        ("Delete", "Delete"),
        ("Edit", "Edit"),
        ("EditProviders", "Edit proxy providers"),
        ("Preview", "Preview"),
        ("Search", "Search/Filter"),
        ("FzfFind", "Find template"),
    ] {
        let input = serde_yml::from_str(&format!("- {{on: x, action: {name}}}")).unwrap();
        let docs = scope_docs(Scope::Template, input).unwrap();
        assert!(docs.contains(&("x".into(), description.into())), "{name}");
    }
    let unknown: Value = serde_yml::from_str("- {on: x, action: UnknownAction}").unwrap();
    assert!(scope_docs(Scope::Profile, unknown.clone()).is_err());
    assert!(scope_docs(Scope::Template, unknown).is_err());
    assert!(
        scope_docs(
            Scope::Profile,
            serde_yml::from_str("- {on: x, action: Generate}").unwrap()
        )
        .is_err()
    );
    assert!(
        scope_docs(
            Scope::Template,
            serde_yml::from_str("- {on: x, action: Update}").unwrap()
        )
        .is_err()
    );
}

#[test]
fn sorting_uses_public_names_without_nested_configuration() {
    for (name, description) in [
        ("SortByName", "Sort by name"),
        ("SortByDelay", "Sort by delay"),
        ("ResetSort", "Reset sort"),
        ("GlobalSortByName", "Global sort by name"),
        ("GlobalSortByDelay", "Global sort by delay"),
        ("GlobalResetSort", "Global reset sort"),
    ] {
        let input = serde_yml::from_str(&format!("- {{on: x, action: {name}}}")).unwrap();
        let docs = scope_docs(Scope::Proxies, input).unwrap();
        assert!(docs.contains(&("x".into(), description.into())), "{name}");
    }
    for name in [
        "Host", "Rule", "Chains", "Download", "Upload", "DlSpeed", "UlSpeed",
    ] {
        let input = serde_yml::from_str(&format!("- {{on: x, action: SortBy{name}}}")).unwrap();
        scope_docs(Scope::Connections, input).unwrap();
    }
    assert!(
        scope_docs(
            Scope::Proxies,
            serde_yml::from_str("- {on: x, action: ByDelay}").unwrap()
        )
        .is_err()
    );
    assert!(
        scope_docs(
            Scope::Connections,
            serde_yml::from_str("- {on: x, action: Host}").unwrap()
        )
        .is_err()
    );
}

mod global_bindings {
    use super::*;

    fn global_maps(value: Value) -> anyhow::Result<Keymaps<Action>> {
        let bindings = resolve_scope(default_bindings(), value, Action::App)?;
        Keymaps::from_bindings([(Scope::App, bindings)].into())
    }

    fn compile_globals(yaml: &str) -> anyhow::Result<(Keymaps<Action>, DocList)> {
        let maps = global_maps(serde_yml::from_str(yaml)?)?;
        let docs = docs(maps.global_bindings());
        Ok((maps, docs))
    }

    fn resolve_global(map: &Keymaps<Action>, keys: &[&str]) -> Option<AppAction> {
        let mut input = Matcher::new(map);
        let mut action = None;
        for text in keys {
            action = match input.feed(&text.parse().unwrap(), Scope::App, Scope::App) {
                Match::Execute(Action::App(action)) => Some(action),
                _ => None,
            };
        }
        action
    }

    #[test]
    fn default_global_chords_execute_and_clear_pending_state() {
        let (map, docs) = compile_globals("[]").unwrap();
        let mut input = Matcher::new(&map);
        let prefix = "<C-g>".parse().unwrap();
        for (key, expected, description) in [
            (
                "c",
                AppAction::OpenClashtuiCoreDir,
                "Open ClashTui core dir",
            ),
            ("m", AppAction::OpenCoreConfigDir, "Open core config dir"),
            ("f", AppAction::RestartCoreService, "Restart core service"),
            ("t", AppAction::CloseAllConnections, "Close all connections"),
        ] {
            assert_eq!(input.feed(&prefix, Scope::App, Scope::App), Match::Pending);
            let hints = input.hints(Scope::App).unwrap();
            assert_eq!(hints.prefix, prefix);
            assert_eq!(hints.bindings().len(), 4);
            assert!(
                hints
                    .rows()
                    .any(|(candidate, desc)| candidate == key && desc == description)
            );
            assert_eq!(
                input.feed(&key.parse().unwrap(), Scope::App, Scope::App),
                Match::Execute(Action::App(expected))
            );
            assert!(input.hints(Scope::App).is_none());
            assert!(docs.contains(&(format!("<C-g> {key}"), description.into())));
        }
        for key in ["<Esc>", "q", "?", "<Tab>", "1", "x"] {
            input.feed(&prefix, Scope::App, Scope::App);
            assert_eq!(
                input.feed(&key.parse().unwrap(), Scope::App, Scope::App),
                Match::Cancelled
            );
            assert!(input.hints(Scope::App).is_none());
        }
        input.feed(&prefix, Scope::App, Scope::App);
        input.cancel();
        assert!(input.hints(Scope::App).is_none());
        assert_eq!(
            input.feed(&"q".parse().unwrap(), Scope::App, Scope::App),
            Match::Execute(Action::App(AppAction::Quit))
        );
        assert_eq!(
            input.feed(&"?".parse().unwrap(), Scope::App, Scope::App),
            Match::Execute(Action::App(AppAction::Help))
        );
    }

    #[test]
    fn previous_tab_normalizes_shift_tab_and_supports_rebinding() {
        let (map, docs) = compile_globals("[]").unwrap();
        for event in [
            KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT),
        ] {
            assert_eq!(
                Matcher::new(&map).feed(&event.into(), Scope::App, Scope::App),
                Match::Execute(Action::App(AppAction::TabPrev))
            );
        }
        assert_eq!(resolve_global(&map, &["<Tab>"]), Some(AppAction::TabNext));
        assert!(docs.contains(&("<S-Tab>".into(), "Tab Previous".into())));

        let (map, docs) = compile_globals(
            "- {on: '<S-Tab>', action: null}\n- {on: [g, p], action: TabPrev, desc: Previous page}",
        )
        .unwrap();
        assert!(resolve_global(&map, &["<S-Tab>"]).is_none());
        assert_eq!(resolve_global(&map, &["g", "p"]), Some(AppAction::TabPrev));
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
        assert_eq!(
            resolve_global(&map, &["<C-g>", "r"]),
            Some(AppAction::RestartCoreService)
        );
        assert_eq!(
            resolve_global(&map, &["<C-g>", "c"]),
            Some(AppAction::CloseAllConnections)
        );
        assert_eq!(
            resolve_global(&map, &["<C-g>", "m"]),
            Some(AppAction::OpenCoreConfigDir)
        );
        assert!(resolve_global(&map, &["<C-g>", "f"]).is_none());
        assert!(resolve_global(&map, &["q"]).is_none());
        assert!(resolve_global(&map, &["1"]).is_none());
        assert_eq!(resolve_global(&map, &["Q"]), Some(AppAction::Quit));
        assert_eq!(resolve_global(&map, &["<F1>"]), Some(AppAction::Help));
        assert_eq!(resolve_global(&map, &["x"]), Some(AppAction::TabStatus));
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
            ("TabStatus", AppAction::TabStatus),
            ("TabFile", AppAction::TabFile),
            ("TabProxies", AppAction::TabProxies),
            ("TabConnections", AppAction::TabConnections),
            ("TabLogs", AppAction::TabLogs),
            ("TabSettings", AppAction::TabSettings),
            ("TabCoreSrvCtl", AppAction::TabCoreSrvCtl),
            ("OpenClashtuiCoreDir", AppAction::OpenClashtuiCoreDir),
            ("OpenCoreConfigDir", AppAction::OpenCoreConfigDir),
            ("RestartCoreService", AppAction::RestartCoreService),
            ("CloseAllConnections", AppAction::CloseAllConnections),
        ] {
            let (map, _) = compile_globals(&format!("- {{on: '<F2>', action: {name}}}")).unwrap();
            assert_eq!(resolve_global(&map, &["<F2>"]), Some(expected), "{name}");
        }
        for yaml in [
            "- {on: x, action: UnknownAction}",
            "- {on: x, action: 'Tab 3'}",
            "- {on: x, action: {Tab: 3}}",
            "- {on: x, action: {Global: RestartCoreService}}",
            "- {on: x, action: Clear}",
            "- {on: x, action: Help, typo: true}",
            "- {on: ['<C-g>'], action: Help}",
            "- {on: x, action: Help}\n- {on: x, action: Quit}",
        ] {
            assert!(compile_globals(yaml).is_err(), "accepted {yaml}");
        }
    }
}

mod windows_cross_scope {
    use super::*;

    fn press(input: &mut Matcher<'_, Action>, key: &str) -> Match<Action> {
        input.feed(&key.parse().unwrap(), Scope::Logs, Scope::Logs)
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
            maps.global_bindings()
                .iter()
                .filter(|b| b.action == Action::App(AppAction::Help))
                .map(|b| b.key_text.as_str())
                .collect::<Vec<_>>(),
            vec!["?"]
        );
        assert_eq!(
            press(&mut input, "<S-/>"),
            Match::Execute(Action::Logs(logs::Action::Search))
        );
        let expected = if cfg!(windows) {
            Match::Execute(Action::App(AppAction::Help))
        } else {
            Match::Unmatched
        };
        assert_eq!(press(&mut Matcher::new(&maps), "<S-?>"), expected);
    }

    #[test]
    fn exact_bindings_win_across_the_whole_effective_context() {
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
            assert_eq!(
                press(&mut input, "<S-!>"),
                Match::Execute(expected),
                "{yaml}"
            );
        }
    }

    #[test]
    fn explicit_unbindings_block_fallback_without_becoming_help_rows() {
        for yaml in [
            "app: [{on: '<S-?>', action: null}]",
            "logs: [{on: '<S-?>', action: null}]",
        ] {
            let maps = maps(yaml);
            let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
            assert_eq!(press(&mut input, "<S-?>"), Match::Unmatched);
            assert_eq!(
                press(&mut input, "?"),
                Match::Execute(Action::App(AppAction::Help))
            );
            assert!(
                maps.effective_bindings(Scope::Logs)
                    .all(|(_, b)| b.key_text != "<S-?>")
            );
            assert!(input.hints(Scope::Logs).is_none());
            if yaml.starts_with("logs:") {
                assert_eq!(
                    input.feed(&"<S-?>".parse().unwrap(), Scope::App, Scope::App),
                    Match::Execute(Action::App(AppAction::Help))
                );
            }
        }
    }

    #[test]
    fn exact_single_key_prevents_starting_a_fallback_chord() {
        let maps = maps("app: [{on: ['!', x], action: TabPrev}, {on: '<S-!>', action: Help}]");
        let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
        let key = "<S-!>".parse().unwrap();
        assert!(!input.starts_chord(Scope::App, &key));
        assert_eq!(
            press(&mut input, "<S-!>"),
            Match::Execute(Action::App(AppAction::Help))
        );
        assert!(input.hints(Scope::Logs).is_none());
    }

    #[test]
    fn exact_chord_prefix_owns_the_sequence_before_any_fallback() {
        let maps =
            maps("app: [{on: '!', action: TabPrev}]\nlogs: [{on: ['<S-!>', x], action: Clear}]");
        let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
        for second in ["?", "<S-?>", "!", "<Esc>", "x"] {
            assert_eq!(press(&mut input, "<S-!>"), Match::Pending);
            assert_eq!(
                input.hints(Scope::Logs).unwrap().prefix,
                "<S-!>".parse().unwrap()
            );
            assert_eq!(
                press(&mut input, second),
                if second == "x" {
                    Match::Execute(Action::Logs(logs::Action::Clear))
                } else {
                    Match::Cancelled
                }
            );
            assert!(input.hints(Scope::Logs).is_none());
        }
    }

    #[test]
    fn fallback_chords_keep_the_matched_prefix_and_exact_second_key_priority() {
        let maps = maps(
            "logs: [{on: ['!', '?'], action: Clear}, {on: ['!', '<S-?>'], action: MoveUp}, {on: ['!', '/'], action: MoveDown}]",
        );
        let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
        for (second, action) in [
            ("<S-?>", logs::Action::MoveUp),
            ("?", logs::Action::Clear),
            ("<S-/>", logs::Action::MoveDown),
        ] {
            assert_eq!(press(&mut input, "<S-!>"), Match::Pending);
            let hints = input.hints(Scope::Logs).unwrap();
            assert_eq!(hints.prefix, "!".parse().unwrap());
            assert_eq!(hints.bindings().len(), 3);
            assert_eq!(
                press(&mut input, second),
                Match::Execute(Action::Logs(action))
            );
        }
    }

    #[test]
    fn disabled_chords_block_fallback_but_do_not_hide_active_rebindings() {
        let maps = maps(
            "app: [{on: ['!', '<S-?>'], action: null}]\nlogs: [{on: ['!', '?'], action: Clear}, {on: ['!', x], action: MoveUp}, {on: '<S-!>', action: null}]",
        );
        let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
        assert_eq!(press(&mut input, "<S-!>"), Match::Unmatched);
        for (second, expected) in [
            ("<S-?>", Match::Cancelled),
            ("?", Match::Execute(Action::Logs(logs::Action::Clear))),
        ] {
            assert_eq!(press(&mut input, "!"), Match::Pending);
            assert_eq!(input.hints(Scope::Logs).unwrap().bindings().len(), 2);
            assert_eq!(press(&mut input, second), expected);
        }

        let maps =
            super::maps("app: [{on: ['<S-!>', x], action: null}, {on: ['!', x], action: TabPrev}]");
        let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
        assert_eq!(press(&mut input, "<S-!>"), Match::Unmatched);
        assert!(!input.starts_chord(Scope::Logs, &"<S-!>".parse().unwrap()));
        assert!(input.hints(Scope::Logs).is_none());

        let maps = super::maps(
            "app: [{on: ['!', '<S-?>'], action: null}]\nlogs: [{on: ['!', '<S-?>'], action: Clear}, {on: '!', action: null}]",
        );
        let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
        assert_eq!(press(&mut input, "<S-!>"), Match::Pending);
        assert_eq!(
            press(&mut input, "<S-?>"),
            Match::Execute(Action::Logs(logs::Action::Clear))
        );
    }

    #[test]
    fn chords_started_from_help_use_fallback_without_gaining_page_candidates() {
        let maps = maps(
            "app: [{on: ['!', '?'], action: TabPrev}]\nlogs: [{on: ['!', '/'], action: Clear}]",
        );
        let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
        let prefix = "<S-!>".parse().unwrap();
        assert!(input.starts_chord(Scope::App, &prefix));
        for second in ["<S-/>", "<S-?>"] {
            assert_eq!(input.feed(&prefix, Scope::Logs, Scope::App), Match::Pending);
            let hints = input.hints(Scope::Logs).unwrap();
            assert_eq!(hints.prefix, "!".parse().unwrap());
            assert_eq!(hints.bindings().len(), 1);
            assert_eq!(
                press(&mut input, second),
                if second == "<S-?>" {
                    Match::Execute(Action::App(AppAction::TabPrev))
                } else {
                    Match::Cancelled
                }
            );
        }
    }
}

mod contexts {
    use super::*;

    fn press(input: &mut Matcher<'_, Action>, scope: Scope, key: &str) -> Match<Action> {
        input.feed(&key.parse().unwrap(), scope, scope)
    }

    #[test]
    fn file_copy_uses_only_subscription_and_path_chords() {
        let maps = try_maps("{}").unwrap();
        let mut input = Matcher::new(&maps);
        for (second, expected) in [
            (
                "s",
                Action::Profile(files::profile::Action::CopySubscription),
            ),
            ("p", Action::Profile(files::profile::Action::CopyPath)),
        ] {
            assert_eq!(press(&mut input, Scope::Profile, "y"), Match::Pending);
            let hints = hint_rows(&input.hints(Scope::Profile).unwrap());
            assert_eq!(hints.len(), 2);
            assert!(hints.contains(&("s".into(), "Copy subscription URL".into())));
            assert!(hints.contains(&("p".into(), "Copy profile path".into())));
            assert_eq!(
                press(&mut input, Scope::Profile, second),
                Match::Execute(expected)
            );
        }
        assert_eq!(press(&mut input, Scope::Template, "y"), Match::Pending);
        assert_eq!(
            hint_rows(&input.hints(Scope::Template).unwrap()),
            [("p".into(), "Copy template path".into())]
        );
        assert_eq!(
            press(&mut input, Scope::Template, "p"),
            Match::Execute(Action::Template(files::template::Action::CopyPath))
        );
        for scope in [Scope::Connections, Scope::Logs, Scope::Proxies] {
            assert_eq!(press(&mut input, scope, "y"), Match::Unmatched);
        }
        assert!(
            docs(maps.page_bindings(Scope::Profile))
                .contains(&("y s".into(), "Copy subscription URL".into()))
        );
        assert!(
            docs(maps.page_bindings(Scope::Profile))
                .contains(&("y p".into(), "Copy profile path".into()))
        );
    }

    #[test]
    fn reference_configuration_matches_all_builtin_bindings() {
        fn bindings(maps: &Keymaps<Action>, scope: Scope) -> Vec<(KeySequence, Action, &str)> {
            maps.effective_bindings(scope)
                .map(|(_, binding)| (binding.on, binding.action, binding.desc.as_str()))
                .collect()
        }

        let reference: serde_yml::Mapping = serde_yml::from_str(include_str!(
            "../../../contrib/default_configs/default_keymap.yaml"
        ))
        .unwrap();
        for core in ["mihomo", "sing-box"] {
            let defaults = keymaps_from_config(serde_yml::Mapping::new(), core).unwrap();
            let maps = keymaps_from_config(reference.clone(), core).unwrap();
            let sections = config::sections(reference.clone(), core).unwrap();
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
                    bindings(&maps, scope),
                    bindings(&defaults, scope),
                    "{core}: {scope:?}"
                );
            }
        }
    }

    #[test]
    fn global_collisions_report_both_scopes_sequences_and_actions() {
        for (yaml, scope, global_key, page_key) in [
            ("logs: [{on: q, action: Clear}]", "logs", "q", "q"),
            ("logs: [{on: '1', action: Clear}]", "logs", "1", "1"),
            (
                "logs: [{on: ['<C-g>', c], action: Clear}]",
                "logs",
                "<C-g> c",
                "<C-g> c",
            ),
            (
                "app: [{on: [g, g], action: Help}]",
                "connections",
                "g g",
                "g g",
            ),
            ("app: [{on: g, action: Help}]", "connections", "g", "g g"),
            ("logs: [{on: [q, x], action: Clear}]", "logs", "q", "q x"),
            (
                "logs: [{on: '<C-g>', action: Clear}]",
                "logs",
                "<C-g> c",
                "<C-g>",
            ),
            ("app: [{on: [c, x], action: Help}]", "logs", "c x", "c"),
            (
                "app: [{on: '<S-g>', action: Help}]",
                "connections",
                "G",
                "G",
            ),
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
            let error = try_maps(yaml)
                .err()
                .expect("a conflicting configuration must fail")
                .to_string();
            assert!(error.contains("key binding conflict"), "{error}");
            assert!(
                error.contains(&format!("`app` `{global_key}` (")),
                "{error}"
            );
            assert!(
                error.contains(&format!("`{scope}` `{page_key}` (")),
                "{error}"
            );
            assert!(error.contains("rebind or unbind"), "{error}");
        }
    }

    #[test]
    fn shared_prefix_uses_one_candidate_set_for_matching_help_and_hints() {
        let maps = try_maps("app: [{on: [g, p], action: TabPrev, desc: Previous page}]\nlogs: [{on: [g, g], action: GoTop, desc: First log}]").unwrap();
        assert!(
            docs(maps.page_bindings(Scope::Logs)).contains(&("g g".into(), "First log".into()))
        );
        assert!(docs(maps.global_bindings()).contains(&("g p".into(), "Previous page".into())));
        let mut input = Matcher::new(&maps);
        for second in ["g", "p"] {
            assert_eq!(press(&mut input, Scope::Logs, "g"), Match::Pending);
            assert_eq!(
                hint_rows(&input.hints(Scope::Logs).unwrap()),
                vec![
                    ("g".into(), "First log".into()),
                    ("p".into(), "Previous page".into())
                ]
            );
            let action = press(&mut input, Scope::Logs, second);
            if second == "g" {
                assert_eq!(action, Match::Execute(Action::Logs(logs::Action::GoTop)));
            } else {
                assert_eq!(action, Match::Execute(Action::App(AppAction::TabPrev)));
            }
            assert!(input.hints(Scope::Logs).is_none());
        }
    }

    #[test]
    fn unbinding_and_rebinding_remove_conflicts_before_contexts_are_compiled() {
        let maps = try_maps("app: [{on: q, action: null}, {on: x, action: Quit}, {on: ['<C-g>', c], action: null}]\nlogs: [{on: q, action: Clear}, {on: ['<C-g>', c], action: Clear}]").unwrap();
        let mut input = Matcher::new(&maps);
        assert_eq!(
            press(&mut input, Scope::Logs, "q"),
            Match::Execute(Action::Logs(logs::Action::Clear))
        );
        assert_eq!(
            press(&mut input, Scope::Logs, "x"),
            Match::Execute(Action::App(AppAction::Quit))
        );
        press(&mut input, Scope::Logs, "<C-g>");
        assert_eq!(
            press(&mut input, Scope::Logs, "c"),
            Match::Execute(Action::Logs(logs::Action::Clear))
        );
        assert!(
            !docs(maps.global_bindings())
                .iter()
                .any(|(key, _)| key == "q" || key == "<C-g> c")
        );
    }

    #[test]
    fn only_the_selected_core_participates_in_cross_scope_validation() {
        let yaml = "logs: [{on: q, action: Clear}]\nmihomo:\n  app: [{on: q, action: null}]\nsing-box:\n  app: []";
        assert!(keymaps_from_config(serde_yml::from_str(yaml).unwrap(), "mihomo").is_ok());
        assert!(keymaps_from_config(serde_yml::from_str(yaml).unwrap(), "sing-box").is_err());
    }

    #[test]
    fn separate_pages_and_file_panes_can_reuse_the_same_sequence() {
        let maps = try_maps("logs: [{on: x, action: Clear}]\nfile:\n  profile: [{on: x, action: Preview, desc: Preview profile}]\n  template: [{on: x, action: Preview, desc: Preview template}]").unwrap();
        let mut input = Matcher::new(&maps);
        assert_eq!(
            press(&mut input, Scope::Logs, "x"),
            Match::Execute(Action::Logs(logs::Action::Clear))
        );
        assert_eq!(
            press(&mut input, Scope::Profile, "x"),
            Match::Execute(Action::Profile(files::profile::Action::Preview))
        );
        assert_eq!(
            press(&mut input, Scope::Template, "x"),
            Match::Execute(Action::Template(files::template::Action::Preview))
        );
        assert!(
            docs(maps.page_bindings(Scope::Profile))
                .contains(&("x".into(), "Preview profile".into()))
        );
        assert!(
            docs(maps.page_bindings(Scope::Template))
                .contains(&("x".into(), "Preview template".into()))
        );
    }

    #[test]
    fn pending_context_is_cancelled_on_focus_change_or_explicit_cancellation() {
        let maps = try_maps("file: {template: [{on: x, action: Preview}]}").unwrap();
        let mut input = Matcher::new(&maps);
        press(&mut input, Scope::Profile, "g");
        assert!(input.hints(Scope::Template).is_none());
        assert!(matches!(
            press(&mut input, Scope::Template, "x"),
            Match::Execute(Action::Template(_))
        ));
        press(&mut input, Scope::Template, "g");
        input.cancel();
        assert!(input.hints(Scope::Template).is_none());
        assert_eq!(
            press(&mut input, Scope::Template, "q"),
            Match::Execute(Action::App(AppAction::Quit))
        );
    }

    #[test]
    fn cancelled_chords_consume_the_second_key_without_falling_through() {
        let maps = try_maps("app: [{on: [g, p], action: TabPrev}]").unwrap();
        let mut input = Matcher::new(&maps);
        for second in ["<Esc>", "q", "?", "<Tab>", "1", "<C-g>"] {
            press(&mut input, Scope::Logs, "g");
            assert_eq!(press(&mut input, Scope::Logs, second), Match::Cancelled);
            assert!(input.hints(Scope::Logs).is_none());
        }
        assert_eq!(
            press(&mut input, Scope::Logs, "q"),
            Match::Execute(Action::App(AppAction::Quit))
        );
    }

    #[test]
    fn a_second_key_can_also_be_a_global_single_key() {
        let maps = try_maps("logs: [{on: [g, q], action: Clear}]").unwrap();
        let mut input = Matcher::new(&maps);
        press(&mut input, Scope::Logs, "g");
        assert_eq!(
            press(&mut input, Scope::Logs, "q"),
            Match::Execute(Action::Logs(logs::Action::Clear))
        );
    }

    #[test]
    fn chords_started_from_help_keep_only_global_candidates() {
        let maps = try_maps("app: [{on: [g, p], action: TabPrev}]").unwrap();
        let mut input = Matcher::new(&maps);
        for second in ["g", "p"] {
            input.feed(&"g".parse().unwrap(), Scope::Logs, Scope::App);
            assert_eq!(
                hint_rows(&input.hints(Scope::Logs).unwrap()),
                vec![("p".into(), "Tab Previous".into())]
            );
            let result = press(&mut input, Scope::Logs, second);
            if second == "g" {
                assert_eq!(result, Match::Cancelled);
            } else {
                assert_eq!(result, Match::Execute(Action::App(AppAction::TabPrev)));
            }
        }
    }

    #[test]
    fn all_displayed_bindings_execute_the_action_from_the_same_context_map() {
        let maps = try_maps("app: [{on: [g, p], action: TabPrev, desc: Previous page}]\nlogs: [{on: [g, e], action: Clear, desc: Clear by chord}]").unwrap();
        for scope in Scope::ALL {
            assert_eq!(
                maps.page_bindings(scope).len() + maps.global_bindings().len(),
                maps.effective_bindings(scope).len(),
            );
            for (_, binding) in maps.effective_bindings(scope) {
                let descriptions = if matches!(binding.action, Action::App(_)) {
                    docs(maps.global_bindings())
                } else {
                    docs(maps.page_bindings(scope))
                };
                assert!(descriptions.contains(&(binding.key_text.clone(), binding.desc.clone())));
                let mut input = Matcher::new(&maps);
                let mut result = Match::Unmatched;
                for key in binding.on.as_slice() {
                    result = input.feed(key, scope, scope);
                    if matches!(result, Match::Pending) {
                        assert!(
                            input
                                .hints(scope)
                                .unwrap()
                                .bindings()
                                .iter()
                                .any(|candidate| std::ptr::eq(*candidate, binding))
                        );
                    }
                }
                assert_eq!(result, Match::Execute(binding.action));
                assert!(input.hints(scope).is_none());
            }
            assert!(
                maps.effective_bindings(scope)
                    .any(|(_, binding)| binding.action == Action::App(AppAction::TabStatus))
            );
        }
    }
}
