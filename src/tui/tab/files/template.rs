use super::*;
use crate::config::CONFIG;
use crate::profile::template::*;
use ratatui::style::Style;

pub(in crate::tui) fn default_bindings() -> DefaultBindings<Action> {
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
            (KeyCode::Char('D'), Action::Delete),
            (KeyCode::Char('e'), Action::Edit),
            (KeyCode::Char('E'), Action::EditProviders),
            (KeyCode::Char('p'), Action::Preview),
            (KeyCode::Enter, Action::Generate),
            (KeyCode::Char('f'), Action::FzfFind),
            (KeyCode::Char('G'), Action::GoBottom),
            (KeyCode::Char('/'), Action::Search),
        ])
        .with_chords(KeyCode::Char('g'), [(KeyCode::Char('g'), Action::GoTop)])
        .with_chords(KeyCode::Char('y'), [(KeyCode::Char('p'), Action::CopyPath)])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(in crate::tui) enum Action {
    CopyPath,
    Switch,
    MoveUp,
    MoveDown,
    GoTop,
    GoBottom,
    Generate,
    Delete,
    Edit,
    EditProviders,
    Preview,
    Search,
    FzfFind,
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
            Self::Generate => "Generate",
            Self::Delete => "Delete",
            Self::Edit => "Edit",
            Self::EditProviders => "Edit proxy providers",
            Self::Preview => "Preview",
            Self::Search => FILTER,
            Self::FzfFind => "Find template",
        }
    }
}

#[derive(Default)]
pub(super) struct Template {
    items: Vec<String>,
    list: FilteredList<String>,
}

impl Template {
    fn visible_indices(&self) -> Vec<usize> {
        super::visible_indices(&self.items, &self.list)
    }

    fn selected_name(&self, state: &ListState) -> Option<&str> {
        super::selected_name(&self.items, &self.list, state)
    }

    fn reload(&mut self, cx: &mut EventCx<'_, Self>) {
        let ui = cx.ui().clone();
        cx.spawn_opt(async move {
            match get_all_templates() {
                Ok(templates) => Some(move |content: &mut Self| content.items = templates),
                Err(e) => {
                    Confirm::err(&ui, e);
                    None
                }
            }
        });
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
        if matches!(event, Event::Init | Event::Shown) {
            self.reload(cx);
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
            Action::CopyPath | Action::Edit | Action::EditProviders => {
                use crate::scripts::ActionRequest;
                let selected = self.selected_name(state).map(str::to_owned);
                let commands = cx.commands();
                let result = (|| -> anyhow::Result<()> {
                    let core = CONFIG.current_core();
                    let path = if action == Action::EditProviders {
                        CONFIG
                            .core_data_dir(core)
                            .join("template_proxy_providers.yaml")
                    } else {
                        let name = selected.ok_or_else(|| anyhow::anyhow!("Nothing selected"))?;
                        CONFIG.templates_dir(core).join(name)
                    };
                    commands.submit(
                        core,
                        if action == Action::CopyPath {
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
                filter::move_list_cursor(state, self.visible_indices().len(), CursorMove::Down)
            }
            Action::MoveUp => {
                filter::move_list_cursor(state, self.visible_indices().len(), CursorMove::Up)
            }
            Action::GoTop => {
                filter::move_list_cursor(state, self.visible_indices().len(), CursorMove::First)
            }
            Action::GoBottom => {
                filter::move_list_cursor(state, self.visible_indices().len(), CursorMove::Last)
            }
            Action::Search => FilteredList::prompt_search(cx, |t| &mut t.list),
            Action::FzfFind => {
                let candidates = super::finder_candidates(&self.items, &self.list);
                FilteredList::prompt_fzf(cx, "Find Template", candidates, |t| &mut t.list);
            }
            Action::Generate => {
                let Some(name) = self.selected_name(state).map(str::to_owned) else {
                    return;
                };
                cx.spawn_task(actions::generate(name, ui));
            }
            Action::Delete => {
                let Some(name) = self.selected_name(state).map(str::to_owned) else {
                    return;
                };
                cx.spawn_opt(actions::delete(name, ui));
            }
            Action::Preview => {
                let Some(name) = self.selected_name(state).map(str::to_owned) else {
                    return;
                };
                cx.spawn_task(actions::preview(name, ui));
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
        let visible = super::resolve_jump(&self.items, &mut self.list, state);

        let section = &Theme::get().file;
        let unfocused_border = section.border.fg(Color::Rgb(100, 100, 100));
        let unfocused_highlight = Style::new();

        let block = Footer::new().filter(&self.list.filter).apply(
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

mod actions {
    use super::*;

    pub(super) async fn generate(name: String, ui: UiTx) {
        let profile_name = format!("{name}.tpl");
        let core = CONFIG.current_core();
        match tokio::task::spawn_blocking(move || apply_template(core, &name, &profile_name, false))
            .await
        {
            Ok(Ok(())) => ui.emit(FileEvent::ProfilesChanged),
            Ok(Err(e)) => Confirm::err(&ui, e),
            Err(e) => Confirm::err(&ui, e),
        }
    }

    pub(super) async fn delete(
        name: String,
        ui: UiTx,
    ) -> Option<impl FnOnce(&mut Template) + Send + 'static> {
        if Confirm::title("Delete template?".to_owned())
            .with_prompt(format!("Delete {name}?\nEnter to confirm, Esc to cancel"))
            .send(&ui)
            .await
            .is_err()
        {
            return None;
        }

        let path = CONFIG.templates_dir(CONFIG.current_core()).join(&name);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                Confirm::err(&ui, e);
                return None;
            }
        }

        match get_all_templates() {
            Ok(templates) => Some(move |content: &mut Template| content.items = templates),
            Err(e) => {
                Confirm::err(&ui, e);
                None
            }
        }
    }

    pub(super) async fn preview(name: String, ui: UiTx) {
        let path = CONFIG.templates_dir(CONFIG.current_core()).join(&name);
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) => {
                Confirm::err(&ui, e);
                return;
            }
        };
        let prompt = if content.is_empty() {
            "Template file is empty.".to_owned()
        } else {
            content
        };
        Confirm::title(format!("Preview: {name}"))
            .with_prompt(prompt)
            .send(&ui);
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
        content.list.jump_target = Some("second".into());
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(state.selected(), Some(1));

        content.list.jump_target = Some("removed".into());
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
        content.list.filter.set("BETA");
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
            list: FilteredList {
                filter: Filter::new("singbox"),
                jump_target: None,
            },
        };
        let (names, _): (Vec<_>, Vec<_>) =
            super::super::finder_candidates(&content.items, &content.list)
                .into_iter()
                .unzip();
        assert_eq!(names, vec!["SingBox-tun.json", "singbox-mixed.json"]);

        let mut state = ListState::default().with_selected(Some(0));
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        content.list.jump_target = Some("singbox-mixed.json".into());
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(content.list.filter.raw(), "singbox");
        assert_eq!(state.selected(), Some(1));
        assert_eq!(content.selected_name(&state), Some("singbox-mixed.json"));
    }

    #[test]
    fn filter_badge_uses_slash_prefix_and_outer_padding() {
        use ratatui::style::Modifier;

        let mut content = Template {
            items: vec!["my-tpl".into()],
            list: FilteredList {
                filter: Filter::new(" tpl"),
                jump_target: None,
            },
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
        let bottom = crate::tui::buffer_row(&terminal, 9);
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
