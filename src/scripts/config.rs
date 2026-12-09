//! Read and validate scripts.json once; retain definitions, not execution state.
use super::variables::{validate_host_path, validate_template};
use crate::config::CoreType;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
pub const FILE_NAME: &str = "scripts.json";

#[derive(Debug)]
pub struct ScriptConfig {
    pub(super) config_root: PathBuf,
    pub(super) root: PathBuf,
    pub(super) actions: Vec<ActionDefinition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionDefinition {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cores"
    )]
    pub cores: Option<Vec<CoreType>>,
    /// Whether completing this action invalidates the target core's runtime/service status cache.
    /// Defaults to `true` for built-in core lifecycle actions and `false` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_core: Option<bool>,
    pub cmd: CommandTemplate,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecMode {
    /// Run in the background with captured output; handled according to `output`.
    #[default]
    Background,
    /// Hand off the foreground terminal directly; wait for Enter before returning to the TUI.
    Interactive,
    /// Run in `background` first; escalate to foreground terminal only on exit code 77 with a TTY.
    Auto,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CommandTemplate {
    pub program: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub mode: ExecMode,
    #[serde(default)]
    pub output: OutputMode,
    #[serde(default)]
    pub keep_children_on_success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    /// Silent on exit 0; show escaped diagnostics on nonzero exit or execution error.
    #[default]
    ErrorOnly,
    /// Show captured escaped output on both success and failure (or exit status when empty).
    Show,
    /// Hide captured stdout/stderr on both success and failure.
    Silent,
    /// Forward raw stdout to the host terminal on exit 0 (e.g. OSC 52); show escaped stderr if any.
    RawStdout,
}

fn deserialize_cores<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<Vec<CoreType>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    // Omission means all cores; an explicit null is not an array.
    Vec::<CoreType>::deserialize(deserializer).map(Some)
}

pub fn load(config_root: &Path) -> Result<ScriptConfig> {
    let path = config_root.join(FILE_NAME);
    let text = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "Failed to read {}; run the installer or create scripts.json manually",
            path.display()
        )
    })?;
    let config =
        parse(config_root, &text).with_context(|| format!("Invalid {}", path.display()))?;
    for core in CoreType::ALL {
        ensure!(
            config
                .actions
                .iter()
                .any(|action| action.id == super::id::STATUS_CORE && action.applies_to(core)),
            "Invalid {}: scripts.json must define `status_core` for {core}",
            path.display()
        );
    }
    Ok(config)
}

#[cfg(test)]
impl ScriptConfig {
    pub(crate) fn test_config() -> std::sync::Arc<Self> {
        std::sync::Arc::new(
            parse(
                &std::env::temp_dir(),
                r#"{"root":".","actions":[{"id":"status_core","cmd":{"program":"tool","args":[]}}]}"#,
            )
            .unwrap(),
        )
    }
}

pub(crate) fn parse(config_root: &Path, text: &str) -> Result<ScriptConfig> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Manifest {
        root: String,
        actions: Vec<ActionDefinition>,
    }
    let Manifest { root, actions } =
        serde_json::from_str(text).context("Invalid script configuration JSON")?;
    ensure!(!root.trim().is_empty(), "root: directory must not be empty");
    ensure!(!root.contains('\0'), "root: NUL is not allowed");
    validate_host_path(&root)?;
    validate(&actions)?;
    let config_root = std::path::absolute(config_root)?;
    let root = config_root.join(root);
    Ok(ScriptConfig {
        config_root,
        root,
        actions,
    })
}

impl ActionDefinition {
    pub(super) fn applies_to(&self, core: CoreType) -> bool {
        self.cores
            .as_ref()
            .is_none_or(|cores| cores.contains(&core))
    }

    pub fn refreshes_core(&self) -> bool {
        self.refresh_core
            .unwrap_or_else(|| super::id::is_core_lifecycle(&self.id))
    }
}

fn validate(actions: &[ActionDefinition]) -> Result<()> {
    for (index, action) in actions.iter().enumerate() {
        let field = format!("actions[{index}]");
        let mut id = action.id.bytes();
        ensure!(
            id.next().is_some_and(|c| c.is_ascii_lowercase())
                && id.all(|c| c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || c == b'_'
                    || c == b'-'),
            "{field}.id: expected [a-z][a-z0-9_-]*"
        );
        if let Some(label) = &action.label {
            ensure!(!label.trim().is_empty(), "{field}.label: must not be empty");
        }
        if super::id::is_reserved(&action.id) {
            ensure!(
                action.label.is_none(),
                "{field}.label: {} must not define a menu label",
                action.id
            );
        }
        if let Some(cores) = &action.cores {
            ensure!(!cores.is_empty(), "{field}.cores: must not be empty");
            for (i, core) in cores.iter().enumerate() {
                ensure!(
                    !cores[..i].contains(core),
                    "{field}.cores[{i}]: duplicate core {core}"
                );
            }
        }
        ensure!(
            !action.cmd.program.trim().is_empty(),
            "{field}.cmd.program: must not be empty"
        );
        ensure!(
            action.cmd.timeout_secs != Some(0),
            "{field}.cmd.timeout_secs: must be positive; omit for no timeout"
        );
        if action.cmd.mode == ExecMode::Interactive {
            ensure!(
                !matches!(action.cmd.output, OutputMode::Show | OutputMode::RawStdout),
                "{field}.cmd.output: interactive commands do not capture output; omit output or use error_only/silent"
            );
        }
        if action.id == super::id::STATUS_CORE {
            ensure!(
                action.cmd.mode == ExecMode::Background,
                "{field}.cmd.mode: status_core must use mode: \"background\""
            );
            ensure!(
                !action.cmd.keep_children_on_success,
                "{field}.cmd.keep_children_on_success: status_core must not retain children"
            );
            ensure!(
                action.refresh_core != Some(true),
                "{field}.refresh_core: status_core must not set refresh_core: true"
            );
        }
        if action.id == super::id::COPY {
            ensure!(
                action.cmd.mode == ExecMode::Background,
                "{field}.cmd.mode: copy must use mode: \"background\""
            );
        }
        validate_template(&action.cmd.program).with_context(|| format!("{field}.cmd.program"))?;
        for (i, arg) in action.cmd.args.iter().enumerate() {
            validate_template(arg).with_context(|| format!("{field}.cmd.args[{i}]"))?;
        }
    }
    for core in CoreType::ALL {
        let mut seen = HashMap::new();
        for (index, action) in actions.iter().enumerate() {
            if action.applies_to(core)
                && let Some(first) = seen.insert(action.id.as_str(), index)
            {
                bail!(
                    "actions[{index}].cores: ({core}, {}) overlaps actions[{first}]",
                    action.id
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(actions: serde_json::Value) -> Result<ScriptConfig> {
        parse(
            &std::env::temp_dir(),
            &serde_json::json!({"root":"scripts", "actions": actions}).to_string(),
        )
    }

    #[test]
    fn scopes_reject_overlap_and_preserve_menu_order() {
        let action = |label: &str, cores: serde_json::Value| serde_json::json!({"id":"start_core","label":label,"cores":cores,"cmd":{"program":"tool","args":[]}});
        let config = manifest(serde_json::json!([
            action("M", serde_json::json!(["mihomo"])),
            action("S", serde_json::json!(["sing-box"]))
        ]))
        .unwrap();
        assert_eq!(
            config
                .menu(CoreType::Singbox)
                .next()
                .unwrap()
                .label
                .as_deref(),
            Some("S")
        );
        assert!(
            manifest(serde_json::json!([
                action("M", serde_json::json!(["mihomo"])),
                action("Both", serde_json::json!(["mihomo", "sing-box"]))
            ]))
            .is_err()
        );
        assert!(config.config_root.is_absolute());
        assert_eq!(config.root, std::env::temp_dir().join("scripts"));
    }

    #[test]
    fn malformed_fields_and_templates_fail_before_execution() {
        assert!(parse(&std::env::temp_dir(), "invalid").is_err());
        let valid = serde_json::json!({"id":"test","cmd":{"program":"tool","args":[]}});
        for patch in [
            serde_json::json!({"cores":null}),
            serde_json::json!({"cores":[]}),
            serde_json::json!({"cores":["mihomo","mihomo"]}),
            serde_json::json!({"cores":["unknown"]}),
            serde_json::json!({"unexpected":true}),
            serde_json::json!({"id":""}),
        ] {
            let mut action = valid.clone();
            action
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            assert!(manifest(serde_json::json!([action])).is_err());
        }
        for cmd in [
            serde_json::json!({"program":"tool"}),
            serde_json::json!({"program":"","args":[]}),
            serde_json::json!({"program":"tool","args":["${unknown}"]}),
            serde_json::json!({"program":"tool","args":["${root"]}),
            serde_json::json!({"program":"tool","args":[],"timeout_secs":0}),
            serde_json::json!({"program":"tool","args":[],"output":"bad"}),
            serde_json::json!({"program":"tool","args":[],"mode":"AUTO"}),
            serde_json::json!({"program":"tool","args":[],"mode":true}),
            serde_json::json!({"program":"tool","args":[],"mode":"interactive","output":"show"}),
            serde_json::json!({"program":"tool","args":[],"mode":"interactive","output":"raw_stdout"}),
        ] {
            assert!(manifest(serde_json::json!([{"id":"test","cmd":cmd}])).is_err());
        }
        for invalid_status in [
            serde_json::json!({"program":"tool","args":[],"mode":"interactive"}),
            serde_json::json!({"program":"tool","args":[],"mode":"auto"}),
            serde_json::json!({"program":"tool","args":[],"keep_children_on_success":true}),
        ] {
            assert!(
                manifest(serde_json::json!([{"id":"status_core","cmd":invalid_status}])).is_err()
            );
        }
        assert!(
            manifest(serde_json::json!([{"id":"status_core","refresh_core":true,"cmd":{"program":"tool","args":[]}}]))
                .is_err()
        );
        for reserved in ["status_core", "copy", "edit_file", "open_dir"] {
            assert!(
                manifest(serde_json::json!([{"id":reserved,"label":"Disallowed","cmd":{"program":"tool","args":[]}}]))
                    .is_err(),
                "{reserved} must reject label"
            );
        }
        for bad_copy_mode in ["auto", "interactive"] {
            assert!(
                manifest(serde_json::json!([
                    {"id":"copy","cmd":{"program":"tool","args":[],"mode":bad_copy_mode}}
                ]))
                .is_err()
            );
        }
    }

    #[test]
    fn load_requires_status_core_for_every_core() {
        let dir = crate::test_support::TempDir::new("clashtui-scripts-load");
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{"root":".","actions":[{"id":"start_core","cmd":{"program":"tool","args":[]}}]}"#,
        )
        .unwrap();
        let err = load(&dir).unwrap_err();
        assert!(format!("{err:#}").contains("status_core"));

        std::fs::write(
            dir.join(FILE_NAME),
            r#"{"root":".","actions":[{"id":"status_core","cores":["mihomo"],"cmd":{"program":"tool","args":[]}}]}"#,
        )
        .unwrap();
        let err = load(&dir).unwrap_err();
        assert!(format!("{err:#}").contains("sing-box"));
    }

    #[test]
    fn exec_output_modes_and_refresh_core_parse_cleanly() {
        let config = manifest(serde_json::json!([
            {"id":"start_core","cmd":{"program":"tool","args":[]}},
            {"id":"enable_autostart_core","cmd":{"program":"tool","args":[],"mode":"auto"}},
            {"id":"custom_refresh","refresh_core":true,"cmd":{"program":"tool","args":[],"mode":"interactive"}},
            {"id":"stop_core","refresh_core":false,"cmd":{"program":"tool","args":[],"output":"show"}},
            {"id":"copy","cmd":{"program":"tool","args":[],"output":"raw_stdout"}}
        ]))
        .unwrap();
        assert_eq!(config.actions[0].cmd.mode, ExecMode::Background);
        assert_eq!(config.actions[0].cmd.output, OutputMode::ErrorOnly);
        assert!(config.actions[0].refreshes_core());

        assert_eq!(config.actions[1].cmd.mode, ExecMode::Auto);
        assert!(!config.actions[1].refreshes_core());

        assert_eq!(config.actions[2].cmd.mode, ExecMode::Interactive);
        assert!(config.actions[2].refreshes_core());

        assert_eq!(config.actions[3].cmd.output, OutputMode::Show);
        assert!(!config.actions[3].refreshes_core());

        assert_eq!(config.actions[4].cmd.output, OutputMode::RawStdout);
        assert!(!config.actions[4].refreshes_core());

        assert_eq!(
            serde_json::to_value(ExecMode::Background).unwrap(),
            serde_json::json!("background")
        );
        assert_eq!(
            serde_json::to_value(ExecMode::Interactive).unwrap(),
            serde_json::json!("interactive")
        );
        assert_eq!(
            serde_json::to_value(ExecMode::Auto).unwrap(),
            serde_json::json!("auto")
        );
        assert_eq!(
            serde_json::to_value(OutputMode::Show).unwrap(),
            serde_json::json!("show")
        );
        assert_eq!(
            serde_json::to_value(OutputMode::RawStdout).unwrap(),
            serde_json::json!("raw_stdout")
        );
    }

    #[cfg(unix)]
    #[test]
    fn load_allows_symlinked_scripts_json() {
        let dir = crate::test_support::TempDir::new("clashtui-symlink");
        let real = dir.join("real-scripts.json");
        std::fs::write(
            &real,
            r#"{"root":".","actions":[{"id":"status_core","cmd":{"program":"tool","args":[]}}]}"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(&real, dir.join(FILE_NAME)).unwrap();
        let config = load(&dir).unwrap();
        assert_eq!(config.actions.len(), 1);
    }

    #[test]
    fn shipped_templates_parse_and_follow_schema_defaults() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let unix_raw =
            std::fs::read_to_string(manifest_dir.join("contrib/scripts/unix.json")).unwrap();
        let win_raw =
            std::fs::read_to_string(manifest_dir.join("contrib/scripts/windows.json")).unwrap();

        let mut candidates = vec![("windows.json".to_owned(), None, win_raw)];
        for backend in ["systemd", "openrc", "launchd"] {
            for scope in ["system", "user"] {
                let rendered = unix_raw
                    .replace("${backend}", backend)
                    .replace("\"${scope}\"", &format!("\"{scope}\""));
                candidates.push((
                    format!("unix.json ({backend}/{scope})"),
                    Some((backend, scope)),
                    rendered,
                ));
            }
        }

        for (label, unix_target, text) in candidates {
            let config = parse(&std::env::temp_dir(), &text)
                .unwrap_or_else(|e| panic!("{label} failed to parse: {e:#}"));
            let reload = config
                .actions
                .iter()
                .find(|action| action.id == "reload_core")
                .unwrap_or_else(|| panic!("{label} missing reload_core"));
            assert!(reload.applies_to(CoreType::Singbox), "{label}");
            assert!(!reload.applies_to(CoreType::Mihomo), "{label}");
            assert!(
                reload.label.is_none(),
                "{label} reload_core should be hidden"
            );

            let copy = config
                .actions
                .iter()
                .find(|action| action.id == "copy")
                .unwrap_or_else(|| panic!("{label} missing copy"));
            assert_eq!(copy.cmd.mode, ExecMode::Background, "{label} copy");
            assert_eq!(copy.cmd.output, OutputMode::RawStdout, "{label} copy");

            for id in ["edit_file", "open_dir"] {
                let action = config
                    .actions
                    .iter()
                    .find(|action| action.id == id)
                    .unwrap_or_else(|| panic!("{label} missing {id}"));
                assert_eq!(action.cmd.mode, ExecMode::Background, "{label} {id}");
                assert_eq!(action.cmd.output, OutputMode::ErrorOnly, "{label} {id}");
            }

            if let Some((backend, scope)) = unix_target {
                for (id, op, expected_mode) in [
                    ("start_core", "start", ExecMode::Auto),
                    ("stop_core", "stop", ExecMode::Auto),
                    ("restart_core", "restart", ExecMode::Auto),
                    ("reload_core", "reload", ExecMode::Auto),
                    ("status_core", "status", ExecMode::Background),
                    ("enable_autostart_core", "enable-autostart", ExecMode::Auto),
                    (
                        "disable_autostart_core",
                        "disable-autostart",
                        ExecMode::Auto,
                    ),
                ] {
                    let action = config
                        .actions
                        .iter()
                        .find(|action| action.id == id)
                        .unwrap_or_else(|| panic!("{label} missing {id}"));
                    assert_eq!(action.cmd.mode, expected_mode, "{label} {id}");
                    assert_eq!(action.cmd.output, OutputMode::ErrorOnly, "{label} {id}");
                    assert_eq!(
                        action.cmd.args,
                        [
                            format!("${{root}}/coresrvctrl/{backend}/service.sh"),
                            "--operation".to_owned(),
                            op.to_owned(),
                            "--scope".to_owned(),
                            scope.to_owned(),
                            "--service-name".to_owned(),
                            "${service_name}".to_owned(),
                        ],
                        "{label} {id} args"
                    );
                }
                assert_eq!(
                    copy.cmd.args,
                    ["${root}/clipboard/copy.sh", "--backend", "auto"],
                    "{label} copy args"
                );
                for id in ["edit_file", "open_dir"] {
                    let action = config
                        .actions
                        .iter()
                        .find(|action| action.id == id)
                        .unwrap_or_else(|| panic!("{label} missing {id}"));
                    assert_eq!(
                        action.cmd.args,
                        ["${root}/files/open.sh", "--path", "${path}"],
                        "{label} {id} args"
                    );
                }
            } else {
                assert!(
                    !copy.cmd.keep_children_on_success,
                    "windows copy should not keep children"
                );
                assert!(
                    copy.cmd.args.ends_with(&[
                        "${root}/clipboard/copy.ps1".to_owned(),
                        "-Backend".to_owned(),
                        "auto".to_owned(),
                    ]),
                    "{label} copy should pass -Backend auto, got {:?}",
                    copy.cmd.args
                );
                for id in [
                    "start_core",
                    "stop_core",
                    "restart_core",
                    "reload_core",
                    "status_core",
                    "enable_autostart_core",
                    "disable_autostart_core",
                    "install_core",
                    "uninstall_core",
                    "enable_system_proxy",
                    "disable_system_proxy",
                ] {
                    let action = config
                        .actions
                        .iter()
                        .find(|action| action.id == id)
                        .unwrap_or_else(|| panic!("{label} missing {id}"));
                    assert_eq!(action.cmd.mode, ExecMode::Background, "{label} {id}");
                    assert_eq!(action.cmd.output, OutputMode::ErrorOnly, "{label} {id}");
                    assert!(
                        action.cmd.args.iter().any(|arg| arg == "-NonInteractive"),
                        "{label} {id} should pass -NonInteractive"
                    );
                }
            }
        }
    }
}
