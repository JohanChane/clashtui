//! Global actions, top-level `Action` registry, and compiled `Keymaps<Action>`.

use std::sync::OnceLock;

use anyhow::Context;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use serde::de::DeserializeOwned;
use serde_yml::{Mapping, Value};

use crate::tui::event::UiTx;
use crate::tui::key::{
    self, DefaultBindings, Document, Key, Keymaps, Scope, ScopedAction, config::ResolvedBinding,
};
use crate::tui::tab;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(in crate::tui) enum AppAction {
    TabStatus,
    TabFile,
    TabProxies,
    TabConnections,
    TabLogs,
    TabSettings,
    TabCoreSrvCtl,
    TabNext,
    TabPrev,
    Quit,
    Suspend,
    Help,
    OpenClashtuiCoreDir,
    OpenCoreConfigDir,
    RestartCoreService,
    CloseAllConnections,
}

impl AppAction {
    pub const TAB_ACTIONS: [Self; 7] = [
        Self::TabStatus,
        Self::TabFile,
        Self::TabProxies,
        Self::TabConnections,
        Self::TabLogs,
        Self::TabSettings,
        Self::TabCoreSrvCtl,
    ];

    pub fn tab_index(self) -> Option<usize> {
        match self {
            Self::TabStatus => Some(0),
            Self::TabFile => Some(1),
            Self::TabProxies => Some(2),
            Self::TabConnections => Some(3),
            Self::TabLogs => Some(4),
            Self::TabSettings => Some(5),
            Self::TabCoreSrvCtl => Some(6),
            _ => None,
        }
    }

    pub(super) fn execute_global(
        self,
        commands: &mut crate::tui::commands::Commands,
        ui: &UiTx,
    ) -> anyhow::Result<()> {
        use crate::{config::CONFIG, scripts::ActionRequest};
        let core = CONFIG.current_core();
        match self {
            Self::OpenClashtuiCoreDir => {
                commands.submit(core, ActionRequest::OpenDir(CONFIG.core_data_dir(core)))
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
                tokio::task::spawn_blocking(move || match tab::connections::close_all_connections(
                    &ui,
                ) {
                    Ok(()) => ui.notice("Closed all connections"),
                    Err(error) => crate::tui::popup::Confirm::err(&ui, error),
                });
                Ok(())
            }
            _ => unreachable!("non-command global action"),
        }
    }
}

impl Document for AppAction {
    fn get_doc(&self) -> &'static str {
        match self {
            Self::TabStatus => "Switch to Status",
            Self::TabFile => "Switch to File",
            Self::TabProxies => "Switch to Proxies",
            Self::TabConnections => "Switch to Connections",
            Self::TabLogs => "Switch to Logs",
            Self::TabSettings => "Switch to Settings",
            Self::TabCoreSrvCtl => "Switch to CoreSrvCtl",
            Self::TabNext => "Tab Next",
            Self::TabPrev => "Tab Previous",
            Self::Quit => "Quit",
            Self::Suspend => "Suspend",
            Self::Help => "Help",
            Self::OpenClashtuiCoreDir => "Open ClashTui core dir",
            Self::OpenCoreConfigDir => "Open core config dir",
            Self::RestartCoreService => "Restart core service",
            Self::CloseAllConnections => "Close all connections",
        }
    }
}

pub(in crate::tui) fn default_bindings() -> DefaultBindings<AppAction> {
    DefaultBindings::new()
        .with_keys(
            AppAction::TAB_ACTIONS
                .into_iter()
                .enumerate()
                .map(|(index, action)| (KeyCode::Char((b'1' + index as u8) as char), action))
                .chain([
                    (KeyCode::Tab, AppAction::TabNext),
                    (KeyCode::BackTab, AppAction::TabPrev),
                    (KeyCode::Char('q'), AppAction::Quit),
                    (KeyCode::Char('?'), AppAction::Help),
                ]),
        )
        .with_keys([
            (
                Key {
                    code: KeyCode::Char('c'),
                    modifiers: KeyModifiers::CONTROL,
                },
                AppAction::Quit,
            ),
            (
                Key {
                    code: KeyCode::Char('z'),
                    modifiers: KeyModifiers::CONTROL,
                },
                AppAction::Suspend,
            ),
        ])
        .with_chords(
            Key {
                code: KeyCode::Char('g'),
                modifiers: KeyModifiers::CONTROL,
            },
            [
                (KeyCode::Char('c'), AppAction::OpenClashtuiCoreDir),
                (KeyCode::Char('m'), AppAction::OpenCoreConfigDir),
                (KeyCode::Char('f'), AppAction::RestartCoreService),
                (KeyCode::Char('t'), AppAction::CloseAllConnections),
            ],
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::tui) enum Action {
    App(AppAction),
    Connections(tab::connections::Action),
    Proxies(tab::proxies::Action),
    Srvctl(tab::srvctl::Action),
    Settings(tab::settings::Action),
    Logs(tab::logs::Action),
    Profile(tab::files::profile::Action),
    Template(tab::files::template::Action),
}

impl Document for Action {
    fn get_doc(&self) -> &'static str {
        match self {
            Self::App(action) => action.get_doc(),
            Self::Connections(action) => action.get_doc(),
            Self::Proxies(action) => action.get_doc(),
            Self::Srvctl(action) => action.get_doc(),
            Self::Settings(action) => action.get_doc(),
            Self::Logs(action) => action.get_doc(),
            Self::Profile(action) => action.get_doc(),
            Self::Template(action) => action.get_doc(),
        }
    }
}

impl ScopedAction for Action {
    fn scope(self) -> Scope {
        match self {
            Self::App(_) => Scope::App,
            Self::Connections(_) => Scope::Connections,
            Self::Proxies(_) => Scope::Proxies,
            Self::Srvctl(_) => Scope::Srvctl,
            Self::Settings(_) => Scope::Settings,
            Self::Logs(_) => Scope::Logs,
            Self::Profile(_) => Scope::Profile,
            Self::Template(_) => Scope::Template,
        }
    }
}

pub(in crate::tui) fn resolve_scope<A: DeserializeOwned + Document>(
    defaults: DefaultBindings<A>,
    overrides: Value,
    wrap: fn(A) -> Action,
) -> anyhow::Result<Vec<ResolvedBinding<Action>>> {
    key::config::resolve(defaults, overrides)
        .map(|list| list.into_iter().map(|b| b.map_action(wrap)).collect())
}

pub(in crate::tui) fn keymaps_from_config(
    value: Mapping,
    core: &str,
) -> anyhow::Result<Keymaps<Action>> {
    use tab::{connections, files, logs, proxies, settings, srvctl};
    Keymaps::from_loaders(
        value,
        core,
        [
            (Scope::App, |v| {
                resolve_scope(default_bindings(), v, Action::App)
            }),
            (Scope::Connections, |v| {
                resolve_scope(connections::default_bindings(), v, Action::Connections)
            }),
            (Scope::Proxies, |v| {
                resolve_scope(proxies::default_bindings(), v, Action::Proxies)
            }),
            (Scope::Srvctl, |v| {
                resolve_scope(srvctl::default_bindings(), v, Action::Srvctl)
            }),
            (Scope::Settings, |v| {
                resolve_scope(settings::default_bindings(), v, Action::Settings)
            }),
            (Scope::Logs, |v| {
                resolve_scope(logs::default_bindings(), v, Action::Logs)
            }),
            (Scope::Profile, |v| {
                resolve_scope(files::profile::default_bindings(), v, Action::Profile)
            }),
            (Scope::Template, |v| {
                resolve_scope(files::template::default_bindings(), v, Action::Template)
            }),
        ],
    )
}

static KEYMAPS: OnceLock<Keymaps<Action>> = OnceLock::new();

pub(in crate::tui) fn keymaps() -> &'static Keymaps<Action> {
    KEYMAPS
        .get()
        .expect("keymaps must be loaded before starting the TUI")
}

#[cfg(test)]
pub(in crate::tui) fn default_keymaps() -> &'static Keymaps<Action> {
    static DEFAULT: std::sync::LazyLock<Keymaps<Action>> =
        std::sync::LazyLock::new(|| keymaps_from_config(Mapping::new(), "mihomo").unwrap());
    &DEFAULT
}

pub(in crate::tui) fn load_keymaps() -> anyhow::Result<()> {
    let path = crate::config::CONFIG.keymap_path();
    let core = crate::config::CONFIG.current_core().as_str();
    let raw = key::read_keymap(&path).map_err(crate::config::mark_config_error)?;
    let maps = keymaps_from_config(raw, core)
        .with_context(|| format!("failed to load keymap at {}", path.display()))
        .map_err(crate::config::mark_config_error)?;
    for scope in Scope::ALL {
        log::debug!("keymap {}:\n{}", scope.name(), maps.describe(scope));
    }
    KEYMAPS
        .set(maps)
        .map_err(|_| anyhow::anyhow!("keymaps initialized twice"))
}
