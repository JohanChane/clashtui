//! Script definitions and action protocol, independent of the caller's UI or global state.

mod action;
pub mod config;
pub(crate) mod variables;

/// Built-in protocol action IDs referenced by clashtui.
pub mod id {
    pub const STOP_CORE: &str = "stop_core";
    pub const RESTART_CORE: &str = "restart_core";
    pub const RELOAD_CORE: &str = "reload_core";
    pub const STATUS_CORE: &str = "status_core";
    pub const COPY: &str = "copy";
    pub const EDIT_FILE: &str = "edit_file";
    pub const OPEN_DIR: &str = "open_dir";
}

#[allow(unused_imports)]
pub use action::{AUTH_REQUIRED_EXIT_CODE, SCRIPT_DIR_ENV};
pub use action::{
    ActionRequest, ActionResult, RunMode, ServiceState, StatusReport, check_process_output,
};
#[allow(unused_imports)]
pub use config::InteractiveMode;
pub use config::{ActionDefinition, OutputMode, ScriptConfig};
pub use variables::ScriptEnv;
