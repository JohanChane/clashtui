use super::*;
use crate::functions::file::template::*;
use crate::tui::widget::footer::Footer;
use ratatui::style::Style;
use std::cell::Cell;

key_map!(
    Template,
    Action,
    DefaultBindings::new()
        .with_keys([
            (KeyCode::Left, Action::Switch),
            (KeyCode::Right, Action::Switch),
            (KeyCode::Char('h'), Action::Switch),
            (KeyCode::Char('l'), Action::Switch),
            (KeyCode::Down, Action::MoveDown),
            (KeyCode::Up, Action::MoveUp),
            (KeyCode::Char('j'), Action::MoveDown),
            (KeyCode::Char('k'), Action::MoveUp),
            (KeyCode::Char('D'), Action::Operation(Operation::Delete)),
            (KeyCode::Char('e'), Action::Operation(Operation::Edit)),
            (
                KeyCode::Char('E'),
                Action::Operation(Operation::EditProviders)
            ),
            (KeyCode::Char('p'), Action::Operation(Operation::Preview)),
            (KeyCode::Enter, Action::Operation(Operation::Generate)),
            (KeyCode::Char('f'), Action::Operation(Operation::FzfFind)),
            (KeyCode::Char('G'), Action::GoBottom),
            (KeyCode::Char('/'), Action::Operation(Operation::Search)),
        ])
        .with_chords(KeyCode::Char('g'), [(KeyCode::Char('g'), Action::GoTop)])
        .with_chords(KeyCode::Char('y'), [(KeyCode::Char('p'), Action::CopyPath)])
);

#[derive_aliases::derive(..Action, Debug)]
pub(in crate::tui) enum Action {
    CopyPath,
    Switch,
    MoveUp,
    MoveDown,
    GoTop,
    GoBottom,

    // Expose file operations as plain action names in user configuration.
    #[serde(untagged)]
    Operation(Operation),
}
impl Document for Action {
    fn get_doc(&self) -> &'static str {
        use crate::tui::key::consts::*;
        match self {
            Self::CopyPath => "Copy template path",
            Self::Switch => "Switch panel",
            Self::MoveUp => MOVE_UP,
            Self::MoveDown => MOVE_DOWN,
            Self::GoTop => GO_TOP,
            Self::GoBottom => GO_BOTTOM,
            Self::Operation(Operation::Generate) => "Generate",
            Self::Operation(Operation::Delete) => "Delete",
            Self::Operation(Operation::Edit) => "Edit",
            Self::Operation(Operation::EditProviders) => "Edit proxy providers",
            Self::Operation(Operation::Preview) => "Preview",
            Self::Operation(Operation::Search) => FILTER,
            Self::Operation(Operation::FzfFind) => "Find template",
        }
    }
}

#[derive_aliases::derive(..Action, Debug)]
pub(in crate::tui) enum Operation {
    Generate,
    Delete,
    Edit,
    EditProviders,
    Preview,
    Search,
    FzfFind,
}

#[derive(Default)]
pub(super) struct Template {
    items: Vec<String>,
    filter: Filter,
    jump_target: Cell<Option<String>>,
}

impl Page for Template {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "Template";

    fn on_event(&mut self, event: &Event, cx: &mut Cx<Self>) {
        match event {
            Event::Init | Event::Shown => self.reload(cx),
            _ => {}
        }
    }

    fn on_action(&mut self, action: Self::Action, cx: &mut Cx<Self>, state: &mut Self::State) {
        let commands = cx.commands();
        match action {
            Action::CopyPath | Action::Operation(Operation::Edit | Operation::EditProviders) => {
                use crate::scripts::ActionRequest;
                let result = (|| -> anyhow::Result<()> {
                    let core = crate::config::CONFIG.core_type();
                    let path = if matches!(action, Action::Operation(Operation::EditProviders)) {
                        crate::config::core_data_dir(core).join("template_proxy_providers.yaml")
                    } else {
                        let name = self
                            .selected_name(state)
                            .ok_or_else(|| anyhow::anyhow!("Nothing selected"))?;
                        crate::config::templates_dir(core).join(name)
                    };
                    commands.submit(
                        core,
                        if matches!(action, Action::CopyPath) {
                            ActionRequest::Copy(super::path_text(&path))
                        } else {
                            ActionRequest::EditFile(path)
                        },
                    )
                })();
                if let Err(error) = result {
                    Confirm::err(format!("{error:#}"));
                }
            }
            Action::Switch => {}
            Action::MoveDown => state.select_next(),
            Action::MoveUp => state.select_previous(),
            Action::GoTop => state.select_first(),
            Action::GoBottom => state.select_last(),

            Action::Operation(action) => {
                log::debug!("Template::Operation: {action:?}");
                match action {
                    Operation::Search => {
                        super::prompt_filter(|t: &mut Self, f| t.filter = f).spawn_at(cx)
                    }
                    Operation::FzfFind => super::prompt_find(
                        "Find Template",
                        super::finder_items(&self.items, &self.filter),
                        |t: &mut Self, target| t.jump_target.set(target),
                    )
                    .spawn_at(cx),
                    _ => {
                        let Some(name) = self.selected_name(state).cloned() else {
                            return;
                        };
                        log::debug!("Template::Operation name={name}");
                        action.act(name).spawn_at(cx);
                    }
                }
            }
        }
    }

    fn render(&self, f: &mut Frame, area: Rect, state: &mut Self::State, is_focused: bool) {
        super::apply_finder_target(&self.items, &self.filter, &self.jump_target, state);

        let theme = Theme::get();
        let section = theme.section("file");
        let unfocused_border = section.border.fg(Color::Rgb(100, 100, 100));
        let unfocused_highlight = Style::new();

        let block = Footer::new().filter(self.filter.as_str()).apply(
            Block::bordered()
                .border_style(if is_focused {
                    section.border
                } else {
                    unfocused_border
                })
                .title(Self::TITLE),
        );

        let iter = super::visible_names(&self.items, &self.filter).map(String::as_str);
        let widget = List::from_iter(iter)
            .block(block)
            .highlight_style(if is_focused {
                section.highlight
            } else {
                unfocused_highlight
            });
        f.render_stateful_widget(widget, area, state);
    }
}

impl Template {
    fn selected_name(&self, state: &ListState) -> Option<&String> {
        super::selected_name(&self.items, &self.filter, state)
    }

    fn reload(&mut self, cx: &mut Cx<Self>) {
        async {
            let templates = tri!(get_all_templates());
            wrapper(move |content: &mut Self| content.items = templates)
        }
        .spawn_at(cx);
    }
}

mod actions {
    use super::*;

    impl Operation {
        pub(super) async fn act(self, name: String) -> CB {
            match self {
                Self::Generate => generate(name).await,
                Self::Delete => delete(name).await,
                Self::Edit => unreachable!("Edit is submitted through Commands"),
                Self::EditProviders => unreachable!("Edit is submitted through Commands"),
                Self::Preview => preview(name).await,
                Self::Search => unreachable!("Search handled directly"),
                Self::FzfFind => unreachable!("FzfFind handled directly"),
            }
        }
    }

    type CB = crate::tui::page::CallBack<Template>;
    type C = Template;

    async fn generate(name: String) -> CB {
        let profile_name = format!("{name}.tpl");
        let is_singbox = crate::config::CONFIG.core_type() == crate::config::CoreType::Singbox;
        if is_singbox {
            tri!(apply_template_singbox(&name, &profile_name, false, false).await);
        } else {
            tri!(apply_template(&name, &profile_name));
        }
        emit(FileEvent::ProfilesChanged);
        do_nothing()
    }

    async fn delete(name: String) -> CB {
        let rx = Confirm::title("Delete template?".to_string())
            .with_prompt(format!("Delete {name}?\nEnter to confirm, Esc to cancel"))
            .build_and_send();
        if rx.await.is_err() {
            return do_nothing();
        }

        let path = crate::config::templates_dir(crate::config::CONFIG.core_type()).join(&name);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                Confirm::err(e);
                return do_nothing();
            }
        }

        let templates = tri!(get_all_templates());
        wrapper(move |content: &mut C| {
            content.items = templates;
        })
    }

    async fn preview(name: String) -> CB {
        let path = crate::config::templates_dir(crate::config::CONFIG.core_type()).join(&name);
        let content = tri!(std::fs::read_to_string(&path));
        let prompt = if content.is_empty() {
            "Template file is empty.".to_owned()
        } else {
            content
        };
        Confirm::title(format!("Preview: {name}"))
            .with_prompt(prompt)
            .build_and_send();
        do_nothing()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn finder_target_is_resolved_at_render_and_a_removed_target_does_not_jump() {
        let content = Template {
            items: vec!["first".into(), "second".into()],
            ..Template::default()
        };
        let mut state = ListState::default().with_selected(Some(0));
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        content.jump_target.set(Some("second".into()));
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true))
            .unwrap();
        assert_eq!(state.selected(), Some(1));

        content.jump_target.set(Some("removed".into()));
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true))
            .unwrap();
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn filtered_finder_scopes_templates_preserves_filter_and_selects_visible_index() {
        let content = Template {
            items: vec![
                "base.yaml".into(),
                "SingBox-tun.json".into(),
                "other.yaml".into(),
                "singbox-mixed.json".into(),
            ],
            filter: Filter::new("singbox"),
            ..Template::default()
        };
        assert_eq!(
            super::super::finder_items(&content.items, &content.filter),
            vec!["SingBox-tun.json", "singbox-mixed.json"]
        );

        let mut state = ListState::default().with_selected(Some(0));
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        content.jump_target.set(Some("singbox-mixed.json".into()));
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true))
            .unwrap();
        assert_eq!(content.filter.as_str(), Some("singbox"));
        assert_eq!(state.selected(), Some(1));
        assert_eq!(
            content.selected_name(&state).map(String::as_str),
            Some("singbox-mixed.json")
        );
    }

    #[test]
    fn filter_badge_uses_slash_prefix_and_outer_padding() {
        use ratatui::style::Modifier;

        let content = Template {
            items: vec!["my-tpl".into()],
            filter: Filter::new(" tpl"),
            ..Template::default()
        };
        let mut state = ListState::default();
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true))
            .unwrap();
        let buf = terminal.backend().buffer();
        let bottom: String = (0..60).map(|x| buf[(x, 9)].symbol()).collect();
        assert!(bottom.ends_with("─  /  tpl  ┘"), "bottom: {bottom:?}");
        let start = bottom[..bottom.find(" /  tpl ").unwrap()].chars().count();
        let end = start + " /  tpl ".chars().count();
        assert!(
            !buf[((start - 1) as u16, 9)]
                .modifier
                .contains(Modifier::REVERSED)
        );
        assert!(buf[(start as u16, 9)].modifier.contains(Modifier::REVERSED));
        assert!(!buf[(end as u16, 9)].modifier.contains(Modifier::REVERSED));
    }
}
