//! Script definitions and action protocol, independent of the caller's UI or global state.

mod action;
pub mod config;
#[cfg(all(test, unix))]
mod installer_shell_tests;
#[cfg(all(test, windows))]
mod powershell_tests;
#[cfg(all(test, unix))]
mod shell_tests;
pub(crate) mod variables;

/// Built-in protocol action IDs referenced by clashtui.
pub mod id {
    pub const START_CORE: &str = "start_core";
    pub const STOP_CORE: &str = "stop_core";
    pub const RESTART_CORE: &str = "restart_core";
    pub const RELOAD_CORE: &str = "reload_core";
    pub const STATUS_CORE: &str = "status_core";
    pub const INSTALL_CORE: &str = "install_core";
    pub const UNINSTALL_CORE: &str = "uninstall_core";
    pub const COPY: &str = "copy";
    pub const EDIT_FILE: &str = "edit_file";
    pub const OPEN_DIR: &str = "open_dir";

    pub fn is_core_lifecycle(action_id: &str) -> bool {
        matches!(
            action_id,
            START_CORE | STOP_CORE | RESTART_CORE | RELOAD_CORE | INSTALL_CORE | UNINSTALL_CORE
        )
    }

    pub fn is_reserved(action_id: &str) -> bool {
        matches!(action_id, STATUS_CORE | COPY | EDIT_FILE | OPEN_DIR)
    }
}

pub use action::{
    ActionRequest, ActionResult, ExecPhase, ServiceState, StatusReport, check_process_output,
    forward_completed_output,
};
pub use config::{ActionDefinition, OutputMode, ScriptConfig};
pub use variables::ScriptEnv;
