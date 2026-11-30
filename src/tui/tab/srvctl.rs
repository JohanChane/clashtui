use super::dev::*;
use crate::{
    config::CoreType,
    scripts::{self, ActionRequest, ServiceState, config::ActionDefinition},
    tui::commands::CommandEvent,
};
use ratatui::widgets::ListItem;

newtype_tab!(CoreSrvCtlTab(SrvCtlContent), Srvctl);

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
    Esc,
    MoveUp,
    MoveDown,
}

impl Document for Action {
    fn get_doc(&self) -> &'static str {
        use crate::tui::key::consts::*;
        match self {
            Self::Execute => "Execute",
            Self::Esc => "Cancel",
            Self::MoveUp => MOVE_UP,
            Self::MoveDown => MOVE_DOWN,
        }
    }
}

#[derive(Default)]
struct SrvCtlContent {
    entries: Vec<&'static ActionDefinition>,
    core: CoreType,
    statuses: [Option<Result<ServiceState, ()>>; 2],
    error: Option<String>,
}
impl Page for SrvCtlContent {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "CoreSrvCtl";
    fn command_done(&mut self, event: &CommandEvent, _: &mut Cx<Self>) {
        match event {
            CommandEvent::Status { core, result, .. } => {
                self.statuses[core.index()] =
                    Some(result.as_ref().map(|report| report.state).map_err(|_| ()))
            }
            CommandEvent::Script { target, .. } if target.changes_service => {
                self.statuses[target.core.index()] = None
            }
            CommandEvent::SingboxProfileApplied {
                result: Ok(crate::functions::service::SingboxReloadOutcome::Reloaded(_)),
                ..
            } => self.statuses[CoreType::Singbox.index()] = None,
            CommandEvent::CoreSwitched { src, .. } => self.statuses[src.index()] = None,
            _ => (),
        }
    }
    fn on_event(&mut self, event: &Event, _: &mut Cx<Self>) {
        if *event != Event::Init {
            return;
        }
        self.core = crate::config::CONFIG.core_type();
        match scripts::get() {
            Ok(config) => self.entries = config.menu(self.core).collect(),
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }
    fn on_action(&mut self, action: Action, cx: &mut Cx<Self>, state: &mut ListState) {
        let commands = cx.commands();
        if state.selected().is_none() {
            state.select(Some(0));
        }
        match action {
            Action::Esc => {}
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
        use ratatui::{
            text::{Line, Span},
            widgets::Paragraph,
        };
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
            let report = self.statuses[core.index()].as_ref();
            let label = report.map_or("...", |report| {
                report.as_ref().map_or("unknown", |state| state.as_str())
            });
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
        let block = Block::bordered()
            .border_style(section.border)
            .title(format!("{} — {}", Self::TITLE, self.core))
            .title_bottom(Line::from(status).right_aligned());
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
