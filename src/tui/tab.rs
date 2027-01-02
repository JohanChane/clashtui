use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Instant;

use ratatui::prelude::{Frame, Rect};

use crate::config::CoreType;
use crate::scripts::ScriptConfig;
use crate::tui::app::Action;
use crate::tui::commands::Commands;
use crate::tui::event::{Event, LogEntry, UiTx};
use crate::tui::key::Scope;
use crate::tui::monitor::{MonitorView, PollScope};
use crate::tui::page::{Host, Page};

mod dev {
    pub use ratatui::crossterm::event::KeyCode;
    pub use ratatui::prelude::{Frame, Rect};
    pub use ratatui::widgets::{Block, List, ListState, StatefulWidget};

    pub(in crate::tui) use crate::profile::human_bytes;
    pub(in crate::tui) use crate::tui::event::{CoreEvent, CoreStatus, Event, FileEvent, UiTx};
    pub(in crate::tui) use crate::tui::key::{DefaultBindings, Document};
    pub(in crate::tui) use crate::tui::monitor::{MonitorView, PollScope};
    pub(in crate::tui) use crate::tui::page::{ActionCx, EventCx, Host, Page, RenderCx};
    pub(in crate::tui) use crate::tui::popup::prelude::*;
    pub(in crate::tui) use crate::tui::spinner_char;
    pub(in crate::tui) use crate::tui::theme::Theme;
    #[cfg(test)]
    pub(in crate::tui) use crate::tui::widget::filter::Filter;
    pub(in crate::tui) use crate::tui::widget::filter::{self, CursorMove, FilteredList};
    pub(in crate::tui) use crate::tui::widget::footer::Footer;
}

pub(in crate::tui) mod connections;
pub(in crate::tui) mod files;
pub(in crate::tui) mod logs;
pub(in crate::tui) mod proxies;
pub(in crate::tui) mod settings;
pub(in crate::tui) mod srvctl;
mod status;

#[allow(clippy::large_enum_variant)]
pub(in crate::tui) enum Tab {
    Status(Host<status::Status>),
    Files(files::FileTab),
    Proxies(Host<proxies::Proxies>),
    Connections(Host<connections::Connections>),
    Logs(Host<logs::Logs>),
    Settings(Host<settings::Settings>),
    SrvCtl(Host<srvctl::SrvCtl>),
}

macro_rules! dispatch_tab {
    ($self:expr, $inner:ident => $body:expr) => {
        match $self {
            Self::Status($inner) => $body,
            Self::Files($inner) => $body,
            Self::Proxies($inner) => $body,
            Self::Connections($inner) => $body,
            Self::Logs($inner) => $body,
            Self::Settings($inner) => $body,
            Self::SrvCtl($inner) => $body,
        }
    };
}

impl Tab {
    /// Construct all 7 tabs in canonical tabbar order (`1 Status` .. `7 CoreSrvCtl`).
    pub fn all(
        core: CoreType,
        scripts: Arc<ScriptConfig>,
        ui: UiTx,
        monitor: MonitorView,
    ) -> [Self; 7] {
        [
            Self::Status(Host::default_with(ui.clone(), monitor.clone())),
            Self::Files(files::FileTab::new(ui.clone(), monitor.clone())),
            Self::Proxies(Host::default_with(ui.clone(), monitor.clone())),
            Self::Connections(Host::default_with(ui.clone(), monitor.clone())),
            Self::Logs(Host::default_with(ui.clone(), monitor.clone())),
            Self::Settings(Host::default_with(ui.clone(), monitor.clone())),
            Self::SrvCtl(Host::new(srvctl::SrvCtl::new(core, scripts), ui, monitor)),
        ]
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Status(_) => status::Status::TITLE,
            Self::Files(_) => files::FileTab::TITLE,
            Self::Proxies(_) => proxies::Proxies::TITLE,
            Self::Connections(_) => connections::Connections::TITLE,
            Self::Logs(_) => logs::Logs::TITLE,
            Self::Settings(_) => settings::Settings::TITLE,
            Self::SrvCtl(_) => srvctl::SrvCtl::TITLE,
        }
    }

    pub fn input_scope(&self) -> Scope {
        match self {
            Self::Status(_) => Scope::App,
            Self::Files(tab) => tab.input_scope(),
            Self::Proxies(_) => Scope::Proxies,
            Self::Connections(_) => Scope::Connections,
            Self::Logs(_) => Scope::Logs,
            Self::Settings(_) => Scope::Settings,
            Self::SrvCtl(_) => Scope::Srvctl,
        }
    }

    pub fn poll_scope(&self) -> PollScope {
        match self {
            Self::Status(host) => host.poll_scope(),
            Self::Files(_) => PollScope::None,
            Self::Proxies(host) => host.poll_scope(),
            Self::Connections(host) => host.poll_scope(),
            Self::Logs(host) => host.poll_scope(),
            Self::Settings(host) => host.poll_scope(),
            Self::SrvCtl(host) => host.poll_scope(),
        }
    }

    pub fn handle_action(&mut self, action: Action, commands: &mut Commands) {
        match (self, action) {
            (Self::Files(tab), Action::Profile(act)) => tab.handle_profile_action(act, commands),
            (Self::Files(tab), Action::Template(act)) => tab.handle_template_action(act, commands),
            (Self::Proxies(host), Action::Proxies(act)) => host.handle_action(act, commands),
            (Self::Connections(host), Action::Connections(act)) => {
                host.handle_action(act, commands)
            }
            (Self::Logs(host), Action::Logs(act)) => host.handle_action(act, commands),
            (Self::Settings(host), Action::Settings(act)) => host.handle_action(act, commands),
            (Self::SrvCtl(host), Action::Srvctl(act)) => host.handle_action(act, commands),
            _ => unreachable!("action routed to the wrong tab"),
        }
    }

    pub fn append_logs(&mut self, session_id: u64, entries: Vec<LogEntry>) -> bool {
        if let Self::Logs(host) = self {
            let (page, state) = host.parts_mut();
            page.append_logs(session_id, entries, state)
        } else {
            false
        }
    }

    pub fn render(&mut self, f: &mut Frame, area: Rect, notice_active: bool) {
        match self {
            Self::Status(host) => host.render(f, area, true, notice_active),
            Self::Files(tab) => tab.render(f, area, notice_active),
            Self::Proxies(host) => host.render(f, area, true, notice_active),
            Self::Connections(host) => host.render(f, area, true, notice_active),
            Self::Logs(host) => host.render(f, area, true, notice_active),
            Self::Settings(host) => host.render(f, area, true, notice_active),
            Self::SrvCtl(host) => host.render(f, area, true, notice_active),
        }
    }
    pub fn deliver(&mut self, event: &Event) {
        dispatch_tab!(self, inner => inner.deliver(event));
    }

    pub fn sync(&mut self, now: Instant) {
        dispatch_tab!(self, inner => inner.sync(now));
    }

    pub fn next_tick(&self) -> Option<Instant> {
        dispatch_tab!(self, inner => inner.next_tick())
    }

    pub fn is_animating(&self) -> bool {
        dispatch_tab!(self, inner => inner.is_animating())
    }

    pub fn poll_tasks(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        dispatch_tab!(self, inner => inner.poll_tasks(cx))
    }
}
