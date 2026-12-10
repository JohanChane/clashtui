use super::*;
use ratatui::crossterm::event::KeyEvent;
use serde_yml::Value;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
enum TestAction {
    MoveUp,
    MoveDown,
    GoTop,
    Clear,
}

impl Document for TestAction {
    fn get_doc(&self) -> &'static str {
        match self {
            Self::MoveUp => "Move up",
            Self::MoveDown => "Move down",
            Self::GoTop => "Go to top",
            Self::Clear => "Clear logs",
        }
    }
}

impl ScopedAction for TestAction {
    fn scope(self) -> Scope {
        Scope::Logs
    }
}

fn defaults() -> DefaultBindings<TestAction> {
    DefaultBindings::new()
        .with_keys([
            (KeyCode::Char('j'), TestAction::MoveDown),
            (KeyCode::Char('k'), TestAction::MoveUp),
        ])
        .with_chords(
            KeyCode::Char('g'),
            [(KeyCode::Char('g'), TestAction::GoTop)],
        )
}

fn runtime_maps(
    bindings: Vec<config::ResolvedBinding<TestAction>>,
) -> anyhow::Result<Keymaps<TestAction>> {
    Keymaps::from_bindings([(Scope::Logs, bindings)].into())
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

fn compile(yaml: &str) -> anyhow::Result<(Keymaps<TestAction>, DocList)> {
    let maps = runtime_maps(config::resolve(defaults(), serde_yml::from_str(yaml)?)?)?;
    let descriptions = docs(maps.page_bindings(Scope::Logs));
    Ok((maps, descriptions))
}

fn resolve(map: &Keymaps<TestAction>, keys: &[&str]) -> Option<TestAction> {
    let mut input = Matcher::new(map);
    let mut result = None;
    for key in keys {
        result = match input.feed(&key.parse().unwrap(), Scope::Logs, Scope::Logs) {
            Match::Execute(action) => Some(action),
            _ => None,
        };
    }
    assert!(
        input.hints(Scope::Logs).is_none(),
        "test sequence must finish or cancel the chord"
    );
    result
}

mod configuration {
    use super::*;

    #[test]
    fn partial_overrides_keep_other_defaults_and_replace_exact_sequences() {
        let (map, docs) = compile("- on: j\n  action: Clear\n  desc: 清空日志").unwrap();
        assert_eq!(resolve(&map, &["j"]), Some(TestAction::Clear));
        assert_eq!(resolve(&map, &["k"]), Some(TestAction::MoveUp));
        assert_eq!(resolve(&map, &["g", "g"]), Some(TestAction::GoTop));
        assert!(docs.contains(&("j".into(), "清空日志".into())));
        assert!(docs.contains(&("k".into(), "Move up".into())));
    }

    #[test]
    fn replacing_a_chord_changes_action_and_description() {
        let (map, docs) = compile("- on: [g, g]\n  action: Clear\n  desc: Custom chord").unwrap();
        assert_eq!(resolve(&map, &["g", "g"]), Some(TestAction::Clear));
        assert_eq!(docs.iter().filter(|(key, _)| key == "g g").count(), 1);
        assert!(docs.contains(&("g g".into(), "Custom chord".into())));
    }

    #[test]
    fn duplicate_and_prefix_conflicts_are_rejected_before_building_the_map() {
        for yaml in [
            "- {on: x, action: Clear}\n- {on: x, action: MoveUp}",
            "- {on: [x, x], action: Clear}\n- {on: [x, x], action: MoveUp}",
            "- {on: G, action: Clear}\n- {on: '<S-g>', action: MoveUp}",
        ] {
            let err = compile(yaml).err().unwrap();
            assert!(format!("{err:#}").contains("duplicate key binding"));
        }
        for yaml in [
            "- {on: g, action: Clear}",
            "- {on: [j, j], action: Clear}",
            "- {on: x, action: Clear}\n- {on: [x, x], action: MoveUp}",
            "- {on: [x, x], action: MoveUp}\n- {on: x, action: Clear}",
        ] {
            let err = compile(yaml).err().unwrap();
            assert!(format!("{err:#}").contains("prefix conflict"), "{err:#}");
        }
    }

    #[test]
    fn bad_configurations_return_errors_instead_of_panicking() {
        for yaml in [
            "- {on: [], action: Clear}",
            "- {on: [g, g, g], action: Clear}",
            "- {on: '', action: Clear}",
            "- {on: gg, action: Clear}",
            "- {on: '<Unknown>', action: Clear}",
            "- {on: x, action: UnknownAction}",
            "- {on: x, action: 'MoveDown 30%'}",
            "- {on: x}",
            "- {on: x, action: Clear, typo: true}",
            "- {on: [x, 3], action: Clear}",
            "true",
        ] {
            assert!(
                compile(yaml).is_err(),
                "accepted invalid configuration: {yaml}"
            );
        }
    }

    #[test]
    fn malformed_scopes_are_rejected() {
        for yaml in ["log: []", "file: []", "file: {unknown: []}", "mihomo: []"] {
            assert!(config::sections(serde_yml::from_str(yaml).unwrap(), "mihomo").is_err());
        }
    }

    #[test]
    fn missing_and_empty_keymap_files_use_defaults_but_invalid_yaml_does_not() {
        let dir = crate::test_support::TempDir::new("clashtui-keymap");
        let path = dir.join("keymap.yaml");
        assert!(read_keymap(&path).unwrap().is_empty());
        assert!(!path.exists());
        std::fs::write(&path, "{}\n").unwrap();
        assert!(read_keymap(&path).unwrap().is_empty());
        std::fs::write(&path, "# User overrides\n").unwrap();
        assert!(read_keymap(&path).unwrap().is_empty());
        std::fs::write(&path, "logs: [").unwrap();
        assert!(read_keymap(&path).is_err());
    }

    #[test]
    fn unbinding_allows_single_keys_and_chords_to_replace_each_other() {
        let (map, docs) =
            compile("- {on: j, action: null}\n- {on: [j, j], action: Clear}").unwrap();
        assert_eq!(resolve(&map, &["j", "j"]), Some(TestAction::Clear));
        assert!(!docs.iter().any(|(key, _)| key == "j"));
        let (map, _) = compile("- {on: [g, g], action: null}\n- {on: g, action: Clear}").unwrap();
        assert_eq!(resolve(&map, &["g"]), Some(TestAction::Clear));
        let (map, _) = compile("- {on: j, action: null}").unwrap();
        assert_eq!(resolve(&map, &["j"]), None);
        assert_eq!(resolve(&map, &["k"]), Some(TestAction::MoveUp));
    }
}

mod matching {
    use super::*;

    #[test]
    fn chords_and_modified_keys_dispatch_with_updated_descriptions() {
        let (map, docs) = compile("- on: [g, e]\n  action: Clear\n  desc: Clear by chord\n- on: [\"<C-g>\", \"<A-x>\"]\n  action: MoveDown\n- on: \"<C-j>\"\n  action: MoveDown").unwrap();
        assert_eq!(resolve(&map, &["g", "e"]), Some(TestAction::Clear));
        assert_eq!(resolve(&map, &["g", "g"]), Some(TestAction::GoTop));
        assert_eq!(
            resolve(&map, &["<C-g>", "<A-x>"]),
            Some(TestAction::MoveDown)
        );
        assert_eq!(resolve(&map, &["<C-j>"]), Some(TestAction::MoveDown));
        assert_eq!(resolve(&map, &["j"]), Some(TestAction::MoveDown));
        assert!(docs.contains(&("g e".into(), "Clear by chord".into())));
    }

    #[test]
    fn unmatched_second_key_clears_pending_state() {
        let (map, _) = compile("[]").unwrap();
        assert_eq!(resolve(&map, &["g", "x"]), None);
        assert_eq!(resolve(&map, &["j"]), Some(TestAction::MoveDown));
    }

    #[test]
    fn ascii_letters_and_backtab_keep_their_normalized_forms() {
        let uppercase = "G".parse::<Key>().unwrap();
        for (c, modifiers) in [
            ('G', KeyModifiers::NONE),
            ('G', KeyModifiers::SHIFT),
            ('g', KeyModifiers::SHIFT),
        ] {
            assert_eq!(
                Key::from(KeyEvent::new(KeyCode::Char(c), modifiers)),
                uppercase
            );
        }
        assert_eq!("<S-g>".parse::<Key>().unwrap(), uppercase);
        assert_eq!(uppercase.to_string(), "G");
        assert_eq!(
            Key::from(KeyEvent::new(
                KeyCode::BackTab,
                KeyModifiers::CONTROL | KeyModifiers::SHIFT
            )),
            "<C-S-Tab>".parse().unwrap()
        );
    }

    #[test]
    fn shifted_characters_do_not_replace_or_unbind_plain_defaults() {
        for (c, plain, shifted) in [
            ('1', "1", "<S-1>"),
            ('/', "/", "<S-/>"),
            ('!', "!", "<S-!>"),
            ('?', "?", "<S-?>"),
            (' ', "<Space>", "<S-Space>"),
            ('é', "é", "<S-é>"),
        ] {
            for action in ["Clear", "null"] {
                let defaults =
                    DefaultBindings::new().with_keys([(KeyCode::Char(c), TestAction::MoveDown)]);
                let config =
                    serde_yml::from_str(&format!("- {{on: '{shifted}', action: {action}}}"))
                        .unwrap();
                let map = runtime_maps(config::resolve(defaults, config).unwrap()).unwrap();
                let mut input = Matcher::new(&map);
                let plain_event = KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
                let shifted_event = KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT);
                assert_eq!(
                    input.feed(&plain_event.into(), Scope::Logs, Scope::Logs),
                    Match::Execute(TestAction::MoveDown),
                    "{shifted}: {action} must not change {plain}"
                );
                let expected = if action == "Clear" {
                    Match::Execute(TestAction::Clear)
                } else {
                    Match::Unmatched
                };
                assert_eq!(
                    input.feed(&shifted_event.into(), Scope::Logs, Scope::Logs),
                    expected,
                    "{shifted}: {action}"
                );
                let descriptions = docs(map.page_bindings(Scope::Logs));
                assert!(descriptions.contains(&(plain.into(), "Move down".into())));
                if action == "Clear" {
                    assert!(descriptions.contains(&(shifted.into(), "Clear logs".into())));
                }
            }
        }
    }

    #[test]
    fn key_notation_round_trips() {
        for text in [
            "j",
            "G",
            "S",
            "C",
            "A",
            "D",
            "1",
            "!",
            "-",
            "é",
            "?",
            "中",
            " ",
            "<",
            ">",
            "<C-u>",
            "<A-x>",
            "<D-x>",
            "<C-S-a>",
            "<S-g>",
            "<S-s>",
            "<S-1>",
            "<S-/>",
            "<S-!>",
            "<S-?>",
            "<S-Space>",
            "<S-é>",
            "<C-S-1>",
            "<A-S-/>",
            "<D-S-Space>",
            "<S-Up>",
            "<BackTab>",
            "<C-->",
            "<C-<>",
            "<C->>",
            "<Space>",
            "<F12>",
            "<PageDown>",
        ] {
            let key: Key = text.parse().unwrap();
            assert_eq!(key.to_string().parse::<Key>().unwrap(), key, "{text}");
        }
        for text in [
            "",
            "gg",
            "<C->",
            "<F0>",
            "<F25>",
            "<NoSuchKey>",
            "<C-j",
            "C-j>",
        ] {
            assert!(text.parse::<Key>().is_err(), "accepted {text}");
        }
    }

    #[test]
    fn bare_characters_in_angle_brackets_report_how_to_write_them() {
        for character in [
            'S', 'C', 'A', 'D', 'g', '1', '!', '-', '<', '>', ' ', 'é', '中',
        ] {
            let text = format!("<{character}>");
            let error = text.parse::<Key>().unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("write `{character}` without angle brackets")),
                "{text}: {error}"
            );
        }
    }

    #[test]
    fn pending_hints_follow_overrides_unbinding_and_stable_key_order() {
        let (map, _) = compile("- {on: [g, z], action: Clear, desc: Last}\n- {on: [g, a], action: MoveUp, desc: First}\n- {on: [g, g], action: null}").unwrap();
        let mut input = Matcher::new(&map);
        assert_eq!(
            input.feed(&"g".parse().unwrap(), Scope::Logs, Scope::Logs),
            Match::Pending
        );
        let hints = input.hints(Scope::Logs).unwrap();
        assert_eq!(hints.prefix, "g".parse().unwrap());
        assert_eq!(
            hint_rows(&hints),
            vec![("a".into(), "First".into()), ("z".into(), "Last".into())]
        );
        assert_eq!(
            input.feed(&"a".parse().unwrap(), Scope::Logs, Scope::Logs),
            Match::Execute(TestAction::MoveUp)
        );
        assert!(input.hints(Scope::Logs).is_none());
    }

    #[test]
    fn escape_cancels_pending_input_and_is_reserved_as_a_second_key() {
        let (map, _) =
            compile("- {on: '<Esc>', action: Clear}\n- {on: [g, '<C-Esc>'], action: MoveDown}")
                .unwrap();
        let mut input = Matcher::new(&map);
        input.feed(&"g".parse().unwrap(), Scope::Logs, Scope::Logs);
        assert_eq!(
            input.feed(&"<Esc>".parse().unwrap(), Scope::Logs, Scope::Logs),
            Match::Cancelled
        );
        assert!(input.hints(Scope::Logs).is_none());
        assert_eq!(resolve(&map, &["<Esc>"]), Some(TestAction::Clear));
        assert_eq!(resolve(&map, &["g", "<C-Esc>"]), Some(TestAction::MoveDown));
        let err = compile("- {on: [g, '<Esc>'], action: Clear}")
            .err()
            .unwrap();
        assert!(format!("{err:#}").contains("Esc is reserved"));
    }
}

mod windows_input {
    use super::*;

    #[test]
    fn generated_characters_fall_back_only_for_native_windows_input() {
        for c in ['?', '!', '1', '/', 'é', '中'] {
            let defaults =
                DefaultBindings::new().with_keys([(KeyCode::Char(c), TestAction::Clear)]);
            let maps = runtime_maps(config::resolve(defaults, Value::Null).unwrap()).unwrap();
            let event = KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT);
            let key = Key::from(event);
            for policy in [InputPolicy::Exact, InputPolicy::WindowsNative] {
                let mut input = Matcher::with_policy(&maps, policy);
                let expected = match policy {
                    InputPolicy::Exact => Match::Unmatched,
                    InputPolicy::WindowsNative => Match::Execute(TestAction::Clear),
                };
                assert_eq!(input.feed(&key, Scope::Logs, Scope::Logs), expected, "{c}");
                assert_eq!(key, Key::from(event), "fallback must not rewrite the event");
                assert_eq!(
                    input.feed(&Key::from_code(KeyCode::Char(c)), Scope::Logs, Scope::Logs),
                    Match::Execute(TestAction::Clear)
                );
            }
        }
    }

    #[test]
    fn whitespace_controls_named_keys_and_modified_combinations_stay_exact() {
        for code in [
            KeyCode::Char(' '),
            KeyCode::Char('\u{a0}'),
            KeyCode::Char('\u{2003}'),
            KeyCode::Char('\0'),
            KeyCode::Char('\n'),
            KeyCode::Char('\u{85}'),
            KeyCode::Enter,
            KeyCode::Tab,
            KeyCode::F(1),
            KeyCode::Left,
            // Existing ASCII letter normalization must not turn Shift+a into a.
            KeyCode::Char('a'),
        ] {
            let defaults = DefaultBindings::new().with_keys([(code, TestAction::Clear)]);
            let maps = runtime_maps(config::resolve(defaults, Value::Null).unwrap()).unwrap();
            let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
            assert_eq!(
                input.feed(
                    &KeyEvent::new(code, KeyModifiers::SHIFT).into(),
                    Scope::Logs,
                    Scope::Logs
                ),
                Match::Unmatched,
                "{code:?}"
            );
        }
        for extra in [
            KeyModifiers::CONTROL,
            KeyModifiers::ALT,
            KeyModifiers::SUPER,
        ] {
            let base = Key::from(KeyEvent::new(KeyCode::Char('?'), extra));
            let defaults = DefaultBindings::new().with_keys([(base, TestAction::Clear)]);
            let maps = runtime_maps(config::resolve(defaults, Value::Null).unwrap()).unwrap();
            let mut input = Matcher::with_policy(&maps, InputPolicy::WindowsNative);
            assert_eq!(
                input.feed(
                    &KeyEvent::new(KeyCode::Char('?'), extra | KeyModifiers::SHIFT).into(),
                    Scope::Logs,
                    Scope::Logs
                ),
                Match::Unmatched
            );
            assert_eq!(
                input.feed(&base, Scope::Logs, Scope::Logs),
                Match::Execute(TestAction::Clear)
            );
        }
    }
}
