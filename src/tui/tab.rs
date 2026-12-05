mod dev {
    pub(in crate::tui) use crate::tui::key::DefaultBindings;
    pub use crate::tui::key::Document;
    pub use crossterm::event::KeyCode;
    pub use ratatui::prelude::{Frame, Rect};
    pub use ratatui::style::{Color, Stylize as _};
    pub use ratatui::widgets::{Block, List, ListState, StatefulWidget};

    pub use crate::tui::popup::prelude::*;
    pub(crate) use crate::tui::theme::Theme;

    pub(in crate::tui) use crate::tui::bus::UiTx;
    pub(in crate::tui) use crate::tui::event::{CoreEvent, CoreStatus, Event, FileEvent};
    pub(in crate::tui) use crate::tui::monitor::MonitorView;
    pub(in crate::tui) use crate::tui::ops;
    pub(in crate::tui) use crate::tui::page::{Cx, FutureSetExt, Page, do_nothing, wrapper};
    pub(in crate::tui) use crate::tui::utils::{human_bytes, spinner_char};
}

macro_rules! tri {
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
    ($ui:expr, $e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => {
                Confirm::err($ui, e);
                return do_nothing();
            }
        }
    };
}

macro_rules! newtype_tab {
    ($(#[$m:meta])* $tab:ident($inner:ident), $scope:ident) => {
        newtype_tab!($(#[$m])* $tab($inner), $scope, custom);
        impl $tab {
            pub(in crate::tui) fn with_ctx(
                ui: crate::tui::bus::UiTx,
                monitor: crate::tui::monitor::MonitorView,
            ) -> Self {
                Self(crate::tui::page::Host::default_with(ui, monitor))
            }
        }
    };
    ($(#[$m:meta])* $tab:ident($inner:ident), $scope:ident, custom) => {
        $(#[$m])*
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
            fn sync(&mut self, now: std::time::Instant) {
                self.0.sync(now);
            }
            fn next_tick(&self) -> Option<std::time::Instant> {
                self.0.next_tick()
            }
            fn is_animating(&self) -> bool {
                self.0.is_animating()
            }
            fn poll_tasks(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
                self.0.poll_tasks(cx)
            }
        }
    };
    (@no_action $(#[$m:meta])* $tab:ident($inner:ident)) => {
        $(#[$m])*
        pub struct $tab(crate::tui::page::Host<$inner>);
        impl $tab {
            pub(in crate::tui) fn with_ctx(
                ui: crate::tui::bus::UiTx,
                monitor: crate::tui::monitor::MonitorView,
            ) -> Self {
                Self(crate::tui::page::Host::default_with(ui, monitor))
            }
        }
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
            fn sync(&mut self, now: std::time::Instant) {
                self.0.sync(now);
            }
            fn next_tick(&self) -> Option<std::time::Instant> {
                self.0.next_tick()
            }
            fn is_animating(&self) -> bool {
                self.0.is_animating()
            }
            fn poll_tasks(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
                self.0.poll_tasks(cx)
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
    fn sync(&mut self, now: std::time::Instant);
    fn next_tick(&self) -> Option<std::time::Instant>;
    fn is_animating(&self) -> bool;
    fn poll_tasks(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()>;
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
        fn sync(&mut self, now: std::time::Instant) {
            match self {
                $(Self::$item(inner) => inner.sync(now),)+
            }
        }
        fn next_tick(&self) -> Option<std::time::Instant> {
            match self {
                $(Self::$item(inner) => inner.next_tick(),)+
            }
        }
        fn is_animating(&self) -> bool {
            match self {
                $(Self::$item(inner) => inner.is_animating(),)+
            }
        }
        fn poll_tasks(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
            match self {
                $(Self::$item(inner) => inner.poll_tasks(cx),)+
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
