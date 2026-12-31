use super::dev::*;
use crate::{
    config::CoreType,
    scripts::{ActionDefinition, ActionRequest, ScriptConfig, ServiceState},
};
use ratatui::{text::Span, widgets::ListItem};
use std::sync::Arc;

pub(in crate::tui) fn default_bindings() -> DefaultBindings<Action> {
    DefaultBindings::new().with_keys([
        (KeyCode::Enter, Action::Execute),
        (KeyCode::Up, Action::MoveUp),
        (KeyCode::Down, Action::MoveDown),
        (KeyCode::Char('k'), Action::MoveUp),
        (KeyCode::Char('j'), Action::MoveDown),
    ])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(in crate::tui) enum Action {
    Execute,
    MoveUp,
    MoveDown,
}

impl Document for Action {
    fn get_doc(&self) -> &'static str {
        use crate::tui::key::consts::*;
        match self {
            Self::Execute => "Execute",
            Self::MoveUp => MOVE_UP,
            Self::MoveDown => MOVE_DOWN,
        }
    }
}

pub(in crate::tui) struct SrvCtl {
    scripts: Arc<ScriptConfig>,
    entries: Vec<ActionDefinition>,
    core: CoreType,
}

impl SrvCtl {
    pub fn new(core: CoreType, scripts: Arc<ScriptConfig>) -> Self {
        Self {
            scripts,
            entries: Vec::new(),
            core,
        }
    }
}

impl Page for SrvCtl {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "CoreSrvCtl";

    fn poll_scope(&self) -> PollScope {
        PollScope::Both
    }

    fn on_event(&mut self, event: &Event, _: &mut EventCx<'_, Self>) {
        if *event == Event::Init {
            self.entries = self.scripts.menu(self.core).cloned().collect();
        }
    }

    fn on_action(&mut self, action: Action, cx: &mut ActionCx<'_, Self>, state: &mut ListState) {
        let ui = cx.ui().clone();
        let commands = cx.commands();
        let item_count = self.entries.len() + 1; // entries + Switch Core
        filter::clamp_list_state(state, item_count);
        match action {
            Action::MoveUp => filter::move_list_cursor(state, item_count, CursorMove::Up),
            Action::MoveDown => filter::move_list_cursor(state, item_count, CursorMove::Down),
            Action::Execute => {
                if state.selected() == Some(self.entries.len()) {
                    let dst = CoreType::ALL[1 - self.core.index()];
                    if let Err(error) = commands.switch_core(self.core, dst) {
                        Confirm::err(&ui, format!("Failed to switch core to {dst}: {error:#}"));
                    }
                } else if let Some(entry) =
                    state.selected().and_then(|index| self.entries.get(index))
                    && let Err(error) =
                        commands.submit(self.core, ActionRequest::Run(entry.id.clone()))
                {
                    Confirm::err(&ui, format!("{error:#}"));
                }
            }
        }
    }

    fn render(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        state: &mut Self::State,
        _: bool,
        cx: &RenderCx<'_>,
    ) {
        let item_count = self.entries.len() + 1;
        filter::clamp_list_state(state, item_count);

        let theme = Theme::get();
        let mut status = Vec::new();
        for core in CoreType::ALL {
            if !status.is_empty() {
                status.push(Span::raw("   "));
            }
            let report = cx.monitor.service_status(core);
            let label = match report {
                None => "...",
                Some(Err(())) => "unknown",
                Some(Ok(state)) => state.as_str(),
            };
            let style = match report {
                Some(Ok(ServiceState::Active)) => theme.ok,
                Some(Ok(ServiceState::Inactive | ServiceState::Missing)) | None => theme.muted,
                Some(Err(())) => theme.warn,
            };
            status.push(Span::styled(
                format!(
                    "{}{}: {label}",
                    if core == self.core { "► " } else { "" },
                    core
                ),
                style,
            ));
        }
        let block = Footer::new().right_spans(status).apply(
            Block::bordered()
                .style(theme.text)
                .border_style(theme.border)
                .title(format!("{} — {}", Self::TITLE, self.core)),
            cx.notice_active,
        );
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let items: Vec<_> = self
            .entries
            .iter()
            .map(|entry| {
                ListItem::new(format!("  {}", entry.label.as_deref().unwrap_or(&entry.id)))
            })
            .chain(std::iter::once(ListItem::new("  Switch Core")))
            .collect();
        let list = List::new(items)
            .style(theme.text)
            .highlight_style(theme.selection);
        frame.render_stateful_widget(list, inner, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn renders_menu_entries_and_submits_switch_core() {
        let scripts = Arc::new(
            crate::scripts::config::parse(
                &std::env::temp_dir(),
                r#"{"root":".","actions":[
                    {"id":"start_core","label":"Start Core","cmd":{"program":"tool","args":[]}},
                    {"id":"status_core","cmd":{"program":"tool","args":[]}}
                ]}"#,
            )
            .unwrap(),
        );
        let mut ui = crate::tui::TestUi::with_scripts(Arc::clone(&scripts));
        let mut host = Host::new(
            SrvCtl::new(CoreType::Mihomo, scripts),
            ui.tx,
            MonitorView::default(),
        );
        host.deliver(&Event::Init);
        assert_eq!(host.poll_scope(), PollScope::Both);

        let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
        terminal
            .draw(|frame| host.render(frame, frame.area(), true, false))
            .unwrap();
        let screen = crate::tui::buffer_text(&terminal);
        assert!(screen.contains("Start Core"));
        assert!(screen.contains("Switch Core"));

        host.handle_action(Action::MoveDown, &mut ui.commands);
        host.handle_action(Action::Execute, &mut ui.commands);
        assert!(ui.commands.is_busy());
    }
}
