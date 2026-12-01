use super::dev::*;
use crate::{
    config::CoreType,
    scripts::{ActionDefinition, ActionRequest, ScriptConfig, ServiceState},
    tui::widget::footer::Footer,
};
use ratatui::widgets::ListItem;
use std::sync::Arc;

newtype_tab!(CoreSrvCtlTab(SrvCtlContent), Srvctl);

impl CoreSrvCtlTab {
    pub fn new(scripts: Arc<Result<ScriptConfig, String>>) -> Self {
        Self(crate::tui::page::Host::new(SrvCtlContent::new(scripts)))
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
        Self::new(Arc::new(Err("Scripts have not been initialized".into())))
    }
}

impl SrvCtlContent {
    fn new(scripts: Arc<Result<ScriptConfig, String>>) -> Self {
        Self {
            scripts,
            entries: Vec::new(),
            core: CoreType::default(),
            error: None,
        }
    }
}

impl Page for SrvCtlContent {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "CoreSrvCtl";
    fn on_event(&mut self, event: &Event, _: &mut Cx<Self>) {
        if *event != Event::Init {
            return;
        }
        self.core = crate::config::CONFIG.core_type();
        match self.scripts.as_ref() {
            Ok(config) => self.entries = config.menu(self.core).cloned().collect(),
            Err(error) => self.error = Some(error.clone()),
        }
    }
    fn on_action(&mut self, action: Action, cx: &mut Cx<Self>, state: &mut ListState) {
        if self.error.is_some() {
            return;
        }
        let commands = cx.commands();
        if state.selected().is_none() {
            state.select(Some(0));
        }
        match action {
            Action::MoveUp => {
                state.select(Some(state.selected().unwrap_or(0).saturating_sub(1)));
            }
            Action::MoveDown => {
                if state.selected().unwrap_or(0) < self.entries.len() {
                    state.select(Some(state.selected().unwrap_or(0) + 1));
                }
            }
            Action::Execute => {
                if state.selected() == Some(self.entries.len()) {
                    let dst = CoreType::ALL[1 - self.core.index()];
                    if let Err(error) = commands.switch_core(self.core, dst) {
                        Confirm::err(format!("Failed to switch core to {dst}: {error:#}"));
                    }
                } else if let Some(entry) =
                    state.selected().and_then(|index| self.entries.get(index))
                    && let Err(error) =
                        commands.submit(self.core, ActionRequest::Run(entry.id.clone()))
                {
                    Confirm::err(format!("{error:#}"));
                }
            }
        }
    }
    fn render(&self, frame: &mut Frame, area: Rect, state: &mut Self::State, _: bool) {
        use ratatui::{text::Span, widgets::Paragraph};
        if state.selected().is_none() {
            state.select(Some(0));
        }
        let theme = Theme::get();
        let section = theme.section("srvctl");
        let mut status = Vec::new();
        for core in CoreType::ALL {
            if !status.is_empty() {
                status.push(Span::raw("   "));
            }
            let report = monitor::service_status(core);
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
        let block = Footer::new().spans(status).apply(
            Block::bordered()
                .border_style(section.border)
                .title(format!("{} — {}", Self::TITLE, self.core)),
        );
        if let Some(error) = &self.error {
            frame.render_widget(
                Paragraph::new(error.as_str())
                    .wrap(ratatui::widgets::Wrap { trim: false })
                    .block(block),
                area,
            );
            return;
        }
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
        frame.render_stateful_widget(
            List::new(items).highlight_style(section.highlight),
            inner,
            state,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, style::Modifier};

    #[test]
    fn footer_pads_dual_core_status_between_border_and_corner() {
        let content = SrvCtlContent::default();
        let mut state = ListState::default();
        let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true))
            .unwrap();
        let buf = terminal.backend().buffer();
        let bottom: String = (0..60).map(|x| buf[(x, 7)].symbol()).collect();
        assert!(
            bottom.ends_with("─ ► mihomo: ...   sing-box: ... ┘"),
            "bottom: {bottom:?}"
        );
        for x in 0..60 {
            assert!(!buf[(x, 7)].modifier.contains(Modifier::REVERSED));
        }
    }
}
