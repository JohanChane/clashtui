//! Global actions, tab targets and their default bindings.

use crate::tui::key::{DefaultBindings, Document, Key};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum AppAction {
    TabNext,
    TabPrev,
    Quit,
    Help,
    #[serde(untagged)]
    Tab(TabTarget),
    #[serde(untagged)]
    Global(GlobalAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[repr(u8)]
pub enum TabTarget {
    #[serde(rename = "TabStatus")]
    Status,
    #[serde(rename = "TabFile")]
    File,
    #[serde(rename = "TabProxies")]
    Proxies,
    #[serde(rename = "TabConnections")]
    Connections,
    #[serde(rename = "TabLogs")]
    Logs,
    #[serde(rename = "TabSettings")]
    Settings,
    #[serde(rename = "TabCoreSrvCtl")]
    CoreSrvCtl,
}

impl TabTarget {
    pub(in crate::tui) const ALL: [Self; 7] = [
        Self::Status,
        Self::File,
        Self::Proxies,
        Self::Connections,
        Self::Logs,
        Self::Settings,
        Self::CoreSrvCtl,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub enum GlobalAction {
    OpenClashtuiCoreDir,
    OpenCoreConfigDir,
    RestartCoreService,
    CloseAllConnections,
}

impl GlobalAction {
    pub(super) fn execute(
        self,
        commands: &mut crate::tui::commands::Commands,
        ui: &crate::tui::bus::UiTx,
    ) -> anyhow::Result<()> {
        use crate::{config::CONFIG, scripts::ActionRequest};
        let core = CONFIG.current_core();
        match self {
            Self::OpenClashtuiCoreDir => {
                let dir = CONFIG.core_data_dir(core);
                commands.submit(core, ActionRequest::OpenDir(dir))
            }
            Self::OpenCoreConfigDir => {
                let dir = CONFIG.cfg_file.section(core).core.config_dir.clone();
                commands.submit(core, ActionRequest::OpenDir(dir))
            }
            Self::RestartCoreService => commands.submit(
                core,
                ActionRequest::Run(crate::scripts::id::RESTART_CORE.into()),
            ),
            Self::CloseAllConnections => {
                let ui = ui.clone();
                tokio::task::spawn_blocking(move || match crate::tui::ops::connections::close_all(
                    &ui,
                ) {
                    Ok(()) => ui.notice("Closed all connections"),
                    Err(error) => crate::tui::popup::Confirm::err(&ui, error),
                });
                Ok(())
            }
        }
    }
}

key_map!(App, AppAction, defaults());

fn defaults() -> DefaultBindings<AppAction> {
    DefaultBindings::new()
        .with_keys(
            TabTarget::ALL
                .into_iter()
                .enumerate()
                .map(|(index, tab)| {
                    (
                        KeyCode::Char((b'1' + index as u8) as char),
                        AppAction::Tab(tab),
                    )
                })
                .chain(APP_KEYS),
        )
        .with_chords(
            Key {
                code: KeyCode::Char('g'),
                modifiers: KeyModifiers::CONTROL,
            },
            [
                (
                    KeyCode::Char('c'),
                    AppAction::Global(GlobalAction::OpenClashtuiCoreDir),
                ),
                (
                    KeyCode::Char('m'),
                    AppAction::Global(GlobalAction::OpenCoreConfigDir),
                ),
                (
                    KeyCode::Char('f'),
                    AppAction::Global(GlobalAction::RestartCoreService),
                ),
                (
                    KeyCode::Char('t'),
                    AppAction::Global(GlobalAction::CloseAllConnections),
                ),
            ],
        )
}

const APP_KEYS: [(KeyCode, AppAction); 4] = [
    (KeyCode::Tab, AppAction::TabNext),
    (KeyCode::BackTab, AppAction::TabPrev),
    (KeyCode::Char('q'), AppAction::Quit),
    (KeyCode::Char('?'), AppAction::Help),
];
impl Document for AppAction {
    fn get_doc(&self) -> &'static str {
        match self {
            Self::Tab(tab) => match tab {
                TabTarget::Status => "Switch to Status",
                TabTarget::File => "Switch to File",
                TabTarget::Proxies => "Switch to Proxies",
                TabTarget::Connections => "Switch to Connections",
                TabTarget::Logs => "Switch to Logs",
                TabTarget::Settings => "Switch to Settings",
                TabTarget::CoreSrvCtl => "Switch to CoreSrvCtl",
            },
            Self::TabNext => "Tab Next",
            Self::TabPrev => "Tab Previous",
            Self::Quit => "Quit",
            Self::Help => "Help",
            Self::Global(action) => match action {
                GlobalAction::OpenClashtuiCoreDir => "Open ClashTui core dir",
                GlobalAction::OpenCoreConfigDir => "Open core config dir",
                GlobalAction::RestartCoreService => "Restart core service",
                GlobalAction::CloseAllConnections => "Close all connections",
            },
        }
    }
}
