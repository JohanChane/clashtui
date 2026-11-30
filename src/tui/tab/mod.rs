mod dev {
    pub(in crate::tui) use crate::tui::key::DefaultBindings;
    pub use crate::tui::key::Document;
    pub use crossterm::event::KeyCode;
    pub use ratatui::prelude::{Frame, Rect};
    pub use ratatui::style::{Color, Stylize as _};
    pub use ratatui::widgets::{Block, List, ListState, StatefulWidget};

    pub use crate::tui::popmsg::prelude::*;
    pub(crate) use crate::tui::theme::Theme;

    pub(in crate::tui) use crate::tui::event::{CoreEvent, CoreStatus, Event, FileEvent, emit};
    pub(in crate::tui) use crate::tui::page::{Cx, FutureSetExt, Page, do_nothing, wrapper};
    pub(in crate::tui) use crate::tui::{monitor, ops};
}

macro_rules! tri {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => {
                Confirm::err(e);
                return do_nothing();
            }
        }
    };
    ($e:expr, or_cancel) => {
        match $e {
            Ok(v) => v,
            Err(_) => {
                return do_nothing();
            }
        }
    };
    ($e:expr, or_set) => {
        match $e {
            Ok(v) => v,
            Err(e) => {
                return wrapper(move |content: &mut Self| {
                    content.error = Some(e.to_string());
                });
            }
        }
    };
}

macro_rules! newtype_tab {
    ($(#[$m:meta])* $tab:ident($inner:ident), $scope:ident) => {
        $(#[$m])*
        #[derive(Default)]
        pub struct $tab(crate::tui::page::Host<$inner>);
        impl crate::tui::tab::TuiTab for $tab {
            fn title(&self) -> &'static str { $inner::TITLE }
            fn input_scope(&self) -> crate::tui::key::Scope {
                crate::tui::key::Scope::$scope
            }
            fn handle_action(&mut self, action: crate::tui::key::Action, commands: &mut crate::tui::commands::Commands) {
                let crate::tui::key::Action::$scope(action) = action else {
                    unreachable!("action routed to the wrong page");
                };
                self.0.handle_action(action, commands);
            }
            fn render(&mut self, f: &mut ratatui::Frame, area: ratatui::layout::Rect) {
                self.0.render(f, area, true);
            }
            fn deliver(&mut self, event: &crate::tui::event::Event) {
                self.0.deliver(event);
            }
            fn command_done(&mut self, event: &crate::tui::commands::CommandEvent) { self.0.command_done(event); }
            fn sync(&mut self, now: std::time::Instant, commands: &mut crate::tui::commands::Commands) {
                self.0.sync(now, commands);
            }
        }
    };
    (@no_action $(#[$m:meta])* $tab:ident($inner:ident)) => {
        $(#[$m])*
        #[derive(Default)]
        pub struct $tab(crate::tui::page::Host<$inner>);
        impl crate::tui::tab::TuiTab for $tab {
            fn title(&self) -> &'static str { $inner::TITLE }
            fn input_scope(&self) -> crate::tui::key::Scope { crate::tui::key::Scope::App }
            fn handle_action(&mut self, _: crate::tui::key::Action, _: &mut crate::tui::commands::Commands) {
                unreachable!("this page has no local actions");
            }
            fn render(&mut self, f: &mut ratatui::Frame, area: ratatui::layout::Rect) {
                self.0.render(f, area, true);
            }
            fn deliver(&mut self, event: &crate::tui::event::Event) {
                self.0.deliver(event);
            }
            fn command_done(&mut self, event: &crate::tui::commands::CommandEvent) { self.0.command_done(event); }
            fn sync(&mut self, now: std::time::Instant, commands: &mut crate::tui::commands::Commands) {
                self.0.sync(now, commands);
            }
        }
    };
}

pub(in crate::tui) trait TuiTab {
    fn title(&self) -> &'static str;
    fn input_scope(&self) -> crate::tui::key::Scope;
    fn handle_action(
        &mut self,
        action: crate::tui::key::Action,
        commands: &mut crate::tui::commands::Commands,
    );
    fn render(&mut self, f: &mut ratatui::Frame, area: ratatui::layout::Rect);
    fn deliver(&mut self, event: &crate::tui::event::Event);
    fn command_done(&mut self, event: &crate::tui::commands::CommandEvent);
    fn sync(&mut self, now: std::time::Instant, commands: &mut crate::tui::commands::Commands);
}

pub(super) mod connections;
pub(super) mod files;
pub(super) mod logs;
pub(super) mod proxies;
pub(super) mod settings;
pub(super) mod srvctl;
mod status;

macro_rules! enum_dispatch {
    ($vis:vis enum $ident:ident {
        $($item:ident,)+
    }) => {
    #[allow(clippy::large_enum_variant, clippy::enum_variant_names)]
    $vis enum $ident {
        $($item($item),)+
    }

    $(impl From<$item> for Tab {
        fn from(value: $item) -> Self {
            Self::$item(value)
        }
    })+

    impl TuiTab for Tab {
        fn title(&self) -> &'static str {
            match self {
                $(Self::$item(inner) => inner.title(),)+
            }
        }

        fn input_scope(&self) -> crate::tui::key::Scope {
            match self {
                $(Self::$item(inner) => inner.input_scope(),)+
            }
        }
        fn handle_action(&mut self, action: crate::tui::key::Action, commands: &mut crate::tui::commands::Commands) {
            match self {
                $(Self::$item(inner) => inner.handle_action(action, commands),)+
            }
        }
        fn render(&mut self, f: &mut ratatui::Frame, area: ratatui::layout::Rect) {
            match self {
                $(Self::$item(inner) => inner.render(f, area),)+
            }
        }
        fn deliver(&mut self, event: &crate::tui::event::Event) {
            match self {
                $(Self::$item(inner) => inner.deliver(event),)+
            }
        }
        fn command_done(&mut self, event: &crate::tui::commands::CommandEvent) {
            match self { $(Self::$item(inner) => inner.command_done(event),)+ }
        }
        fn sync(&mut self, now: std::time::Instant, commands: &mut crate::tui::commands::Commands) {
            match self {
                $(Self::$item(inner) => inner.sync(now, commands),)+
            }
        }
    }

    };
}

pub mod prelude {
    pub(in crate::tui) use super::TuiTab;
    pub use super::connections::ConnectionsTab;
    pub use super::files::FileTab;
    pub use super::logs::LogsTab;
    pub use super::proxies::ProxiesTab;
    pub use super::settings::SettingsTab;
    pub use super::srvctl::CoreSrvCtlTab;
    pub use super::status::StatusTab;

    enum_dispatch!(
        pub enum Tab {
            ConnectionsTab,
            FileTab,
            ProxiesTab,
            SettingsTab,
            CoreSrvCtlTab,
            StatusTab,
            LogsTab,
        }
    );
}
