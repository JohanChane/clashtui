use super::dev::*;
use crate::{
    config::CoreType,
    scripts::{ActionDefinition, ActionRequest, ScriptConfig, ServiceState},
};
use ratatui::{
    layout::{Constraint, Layout},
    text::Span,
    widgets::{ListItem, Paragraph, Wrap},
};
use std::sync::Arc;

newtype_tab!(CoreSrvCtlTab(SrvCtlContent), Srvctl, custom);

impl CoreSrvCtlTab {
    pub(in crate::tui) fn new(
        core: CoreType,
        scripts: Arc<Result<ScriptConfig, String>>,
        ui: UiTx,
        monitor: MonitorView,
    ) -> Self {
        Self(crate::tui::page::Host::new(
            SrvCtlContent::new(core, scripts),
            ui,
            monitor,
        ))
    }
}

key_map!(
    Srvctl,
    Action,
    DefaultBindings::new().with_keys([
        (KeyCode::Enter, Action::Execute),
        (KeyCode::Up, Action::MoveUp),
        (KeyCode::Down, Action::MoveDown),
        (KeyCode::Char('k'), Action::MoveUp),
        (KeyCode::Char('j'), Action::MoveDown),
    ])
);

#[derive_aliases::derive(..Action, Debug)]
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

struct SrvCtlContent {
    scripts: Arc<Result<ScriptConfig, String>>,
    entries: Vec<ActionDefinition>,
    core: CoreType,
    error: Option<String>,
}

impl Default for SrvCtlContent {
    fn default() -> Self {
        Self::new(
            CoreType::default(),
            Arc::new(Err("Scripts have not been initialized".into())),
        )
    }
}

impl SrvCtlContent {
    fn new(core: CoreType, scripts: Arc<Result<ScriptConfig, String>>) -> Self {
        Self {
            scripts,
            entries: Vec::new(),
            core,
            error: None,
        }
    }
}

impl Page for SrvCtlContent {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "CoreSrvCtl";

    fn poll_scope(&self) -> PollScope {
        PollScope::Both
    }

    fn on_event(&mut self, event: &Event, _: &mut EventCx<'_, Self>) {
        if *event != Event::Init {
            return;
        }
        match self.scripts.as_ref() {
            Ok(config) => self.entries = config.menu(self.core).cloned().collect(),
            Err(error) => self.error = Some(error.clone()),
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
        let section = theme.section("srvctl");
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
            let text = Span::raw(format!(
                "{}{}: {label}",
                if core == self.core { "► " } else { "" },
                core
            ));
            status.push(if matches!(report, Some(Ok(ServiceState::Inactive))) {
                text.dark_gray()
            } else {
                text
            });
        }
        let block = Footer::new().right_spans(status).apply(
            Block::bordered()
                .border_style(section.border)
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
        let list = List::new(items).highlight_style(section.highlight);

        if let Some(error) = &self.error {
            if inner.height <= 1 {
                frame.render_stateful_widget(list, inner, state);
                return;
            }
            let max_err_height = inner.height.saturating_sub(1);
            let err_lines = (error.lines().count() as u16 + 1).min(max_err_height);
            let [err_area, list_area] =
                Layout::vertical([Constraint::Length(err_lines), Constraint::Min(1)]).areas(inner);
            frame.render_widget(
                Paragraph::new(error.as_str()).wrap(Wrap { trim: false }),
                err_area,
            );
            frame.render_stateful_widget(list, list_area, state);
            return;
        }
        frame.render_stateful_widget(list, inner, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn scripts_load_error_still_renders_and_allows_switch_core() {
        let (tx, _rx) = crate::tui::bus::UiBus::channel();
        let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
        let scripts: Arc<Result<ScriptConfig, String>> =
            Arc::new(Err("broken scripts.json".into()));
        let mut commands =
            crate::tui::commands::Commands::new_for_test(Arc::clone(&scripts), tx.clone(), client);
        let mut host = crate::tui::page::Host::new(
            SrvCtlContent::new(CoreType::Mihomo, scripts),
            tx,
            MonitorView::default(),
        );
        host.deliver(&Event::Init);
        assert_eq!(host.poll_scope(), PollScope::Both);

        let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
        terminal
            .draw(|frame| host.render(frame, frame.area(), true, false))
            .unwrap();
        let screen = crate::test_support::buffer_text(&terminal);
        assert!(screen.contains("broken scripts.json"));
        assert!(screen.contains("Switch Core"));

        // Pressing Enter submits SwitchCore despite scripts.json failing to load.
        host.handle_action(Action::Execute, &mut commands);
        assert!(commands.is_busy());
    }

    #[test]
    fn footer_pads_dual_core_status_between_border_and_corner() {
        use ratatui::style::Modifier;

        let mut content = SrvCtlContent::default();
        let mut state = ListState::default();
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        let buf = terminal.backend().buffer();
        let bottom = crate::test_support::buffer_row(&terminal, 7);
        assert!(
            bottom.ends_with("─ ► mihomo: ...   sing-box: ... ┘"),
            "bottom: {bottom:?}"
        );
        for x in 0..60 {
            assert!(!buf[(x, 7)].modifier.contains(Modifier::REVERSED));
        }
    }
}
