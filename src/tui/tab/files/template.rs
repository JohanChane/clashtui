use super::*;
use crate::functions::file::template::*;
use ratatui::style::Style;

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
    jump_target: Option<String>,
}

impl Template {
    fn visible_indices(&self) -> Vec<usize> {
        super::visible_indices(&self.items, &self.filter)
    }

    fn selected_name(&self, state: &ListState) -> Option<&str> {
        super::selected_name(&self.items, &self.filter, state)
    }
}

impl Page for Template {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "Template";

    fn poll_scope(&self) -> PollScope {
        PollScope::None
    }

    fn on_event(&mut self, event: &Event, cx: &mut EventCx<'_, Self>) {
        match event {
            Event::Init | Event::Shown => self.reload(cx),
            _ => {}
        }
    }

    fn on_action(
        &mut self,
        action: Self::Action,
        cx: &mut ActionCx<'_, Self>,
        state: &mut Self::State,
    ) {
        let ui = cx.ui().clone();
        match action {
            Action::CopyPath | Action::Operation(Operation::Edit | Operation::EditProviders) => {
                use crate::scripts::ActionRequest;
                let selected = self.selected_name(state).map(str::to_owned);
                let commands = cx.commands();
                let result = (|| -> anyhow::Result<()> {
                    let core = crate::config::CONFIG.current_core();
                    let path = if matches!(action, Action::Operation(Operation::EditProviders)) {
                        crate::config::core_data_dir(core).join("template_proxy_providers.yaml")
                    } else {
                        let name = selected.ok_or_else(|| anyhow::anyhow!("Nothing selected"))?;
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
                    Confirm::err(&ui, format!("{error:#}"));
                }
            }
            Action::Switch => {}
            Action::MoveDown => {
                let len = self.visible_indices().len();
                filter::move_list_cursor(state, len, CursorMove::Down);
            }
            Action::MoveUp => {
                let len = self.visible_indices().len();
                filter::move_list_cursor(state, len, CursorMove::Up);
            }
            Action::GoTop => {
                let len = self.visible_indices().len();
                filter::move_list_cursor(state, len, CursorMove::First);
            }
            Action::GoBottom => {
                let len = self.visible_indices().len();
                filter::move_list_cursor(state, len, CursorMove::Last);
            }
            Action::Operation(op) => {
                log::debug!("Template::Operation: {op:?}");
                match op {
                    Operation::Search => {
                        super::prompt_filter(ui, |t: &mut Self, f| t.filter = f).spawn_at(cx)
                    }
                    Operation::FzfFind => super::prompt_find(
                        "Find Template",
                        super::finder_items(&self.items, &self.filter),
                        ui,
                        |t: &mut Self, target| t.jump_target = target,
                    )
                    .spawn_at(cx),
                    Operation::Generate => {
                        let Some(name) = self.selected_name(state).map(str::to_owned) else {
                            return;
                        };
                        actions::generate(name, ui).spawn_at(cx);
                    }
                    Operation::Delete => {
                        let Some(name) = self.selected_name(state).map(str::to_owned) else {
                            return;
                        };
                        actions::delete(name, ui).spawn_at(cx);
                    }
                    Operation::Preview => {
                        let Some(name) = self.selected_name(state).map(str::to_owned) else {
                            return;
                        };
                        actions::preview(name, ui).spawn_at(cx);
                    }
                    Operation::Edit | Operation::EditProviders => {
                        unreachable!("handled in command branch above")
                    }
                }
            }
        }
    }

    fn render(
        &mut self,
        f: &mut Frame,
        area: Rect,
        state: &mut Self::State,
        is_focused: bool,
        cx: &RenderCx<'_>,
    ) {
        let visible =
            super::apply_finder_target(&self.items, &self.filter, &mut self.jump_target, state);

        let theme = Theme::get();
        let section = theme.section("file");
        let unfocused_border = section.border.fg(Color::Rgb(100, 100, 100));
        let unfocused_highlight = Style::new();

        let block = Footer::new().filter(&self.filter).apply(
            Block::bordered()
                .border_style(if is_focused {
                    section.border
                } else {
                    unfocused_border
                })
                .title(Self::TITLE),
            cx.notice_active,
        );

        let iter = visible.iter().map(|&idx| self.items[idx].as_str());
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
    fn reload(&mut self, cx: &mut EventCx<'_, Self>) {
        let ui = cx.ui().clone();
        async move {
            let templates = tri!(&ui, get_all_templates());
            wrapper(move |content: &mut Self| content.items = templates)
        }
        .spawn_at(cx);
    }
}

mod actions {
    use super::*;

    type CB = crate::tui::page::CallBack<Template>;
    type C = Template;

    pub(super) async fn generate(name: String, ui: UiTx) -> CB {
        let profile_name = format!("{name}.tpl");
        let core = crate::config::CONFIG.current_core();
        match tokio::task::spawn_blocking(move || apply_template(core, &name, &profile_name, false))
            .await
        {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                Confirm::err(&ui, e);
                return do_nothing();
            }
            Err(e) => {
                Confirm::err(&ui, e);
                return do_nothing();
            }
        }
        ui.emit(FileEvent::ProfilesChanged);
        do_nothing()
    }

    pub(super) async fn delete(name: String, ui: UiTx) -> CB {
        let rx = Confirm::title("Delete template?".to_string())
            .with_prompt(format!("Delete {name}?\nEnter to confirm, Esc to cancel"))
            .send(&ui);
        if rx.await.is_err() {
            return do_nothing();
        }

        let path = crate::config::templates_dir(crate::config::CONFIG.current_core()).join(&name);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                Confirm::err(&ui, e);
                return do_nothing();
            }
        }

        let templates = tri!(&ui, get_all_templates());
        wrapper(move |content: &mut C| {
            content.items = templates;
        })
    }

    pub(super) async fn preview(name: String, ui: UiTx) -> CB {
        let path = crate::config::templates_dir(crate::config::CONFIG.current_core()).join(&name);
        let content = tri!(&ui, std::fs::read_to_string(&path));
        let prompt = if content.is_empty() {
            "Template file is empty.".to_owned()
        } else {
            content
        };
        Confirm::title(format!("Preview: {name}"))
            .with_prompt(prompt)
            .send(&ui);
        do_nothing()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn finder_target_is_resolved_at_render_and_a_removed_target_does_not_jump() {
        let mut content = Template {
            items: vec!["first".into(), "second".into()],
            ..Template::default()
        };
        let mut state = ListState::default().with_selected(Some(0));
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        content.jump_target = Some("second".into());
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(state.selected(), Some(1));

        content.jump_target = Some("removed".into());
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn filtered_selection_targets_visible_template_name() {
        let mut content = Template {
            items: vec![
                "alpha.yaml".into(),
                "Beta.yaml".into(),
                "beta-2.yaml".into(),
            ],
            ..Template::default()
        };
        content.filter.set("BETA");
        let mut state = ListState::default().with_selected(Some(0));
        assert_eq!(content.selected_name(&state), Some("Beta.yaml"));

        let len = content.visible_indices().len();
        filter::move_list_cursor(&mut state, len, CursorMove::Down);
        assert_eq!(content.selected_name(&state), Some("beta-2.yaml"));
    }

    #[test]
    fn filtered_finder_scopes_templates_preserves_filter_and_selects_visible_index() {
        let mut content = Template {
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
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        content.jump_target = Some("singbox-mixed.json".into());
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(content.filter.raw(), "singbox");
        assert_eq!(state.selected(), Some(1));
        assert_eq!(content.selected_name(&state), Some("singbox-mixed.json"));
    }

    #[test]
    fn filter_badge_uses_slash_prefix_and_outer_padding() {
        use ratatui::style::Modifier;

        let mut content = Template {
            items: vec!["my-tpl".into()],
            filter: Filter::new(" tpl"),
            ..Template::default()
        };
        let mut state = ListState::default();
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        let buf = terminal.backend().buffer();
        let bottom = crate::test_support::buffer_row(&terminal, 9);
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
