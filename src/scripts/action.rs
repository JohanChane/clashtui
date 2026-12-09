//! Built-in action inputs and status protocol; execution is supplied by the caller.
use super::{
    config::{ActionDefinition, ExecMode, OutputMode, ScriptConfig},
    id,
    variables::{ScriptContext, ScriptEnv, validate_host_path},
};
use crate::{
    command::{
        CapturedOutput, CommandError, CommandResult, CommandSpec, Input, ProcessOutput,
        ProcessOutputMode,
    },
    config::CoreType,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub const AUTH_REQUIRED_EXIT_CODE: i32 = 77;
pub const SCRIPT_DIR_ENV: &str = "CLASHTUI_SCRIPT_DIR";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecPhase {
    Background,
    Interactive { escalated: bool },
}

#[derive(Debug)]
pub enum ActionRequest {
    Run(String),
    Copy(String),
    EditFile(PathBuf),
    OpenDir(PathBuf),
    Status,
}

impl ActionRequest {
    pub fn id(&self) -> &str {
        match self {
            Self::Run(id) => id,
            Self::Copy(_) => id::COPY,
            Self::EditFile(_) => id::EDIT_FILE,
            Self::OpenDir(_) => id::OPEN_DIR,
            Self::Status => id::STATUS_CORE,
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::EditFile(path) | Self::OpenDir(path) => Some(path),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub enum ActionResult {
    Completed {
        display: OutputMode,
        process: CommandResult<ProcessOutput>,
    },
    Status(StatusReport),
}

impl ActionResult {
    pub fn into_status(self) -> Result<StatusReport> {
        match self {
            Self::Status(report) => Ok(report),
            Self::Completed { .. } => bail!("Invalid status_core result"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceState {
    Active,
    Inactive,
    Missing,
}

impl ServiceState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Inactive => "inactive",
            Self::Missing => "missing",
        }
    }
}

#[derive(Debug, Clone)]
pub struct StatusReport {
    pub state: ServiceState,
    pub diagnostic: Option<String>,
}

impl StatusReport {
    pub fn log_diagnostic(&self, core: CoreType) {
        if let Some(diagnostic) = &self.diagnostic {
            log::warn!("{core}: status_core: {diagnostic}");
        }
    }
}

/// Validate that a completed process ran and exited with status 0, preserving `CommandError`
/// as the error source while honoring `OutputMode::Silent`.
pub fn check_process_output(
    display: OutputMode,
    process: CommandResult<ProcessOutput>,
) -> Result<ProcessOutput> {
    let output = match process {
        Ok(output) => output,
        Err(mut error) => {
            if display == OutputMode::Silent {
                error.captured = CapturedOutput::default();
            }
            return Err(anyhow::Error::new(error));
        }
    };
    ensure!(
        output.status.success(),
        "Command exited: {}{}",
        output.status,
        if display == OutputMode::Silent {
            String::new()
        } else {
            let diagnostic = output.captured.diagnostic();
            if diagnostic.is_empty() {
                String::new()
            } else {
                format!("\n{diagnostic}")
            }
        }
    );
    Ok(output)
}

#[derive(Debug)]
pub struct PresentedOutput {
    pub status: std::process::ExitStatus,
    pub display: OutputMode,
    pub stdout_forwarded: bool,
    pub diagnostic: String,
}

/// Validate a completed process via [`check_process_output`], forward raw stdout when
/// `display == OutputMode::RawStdout`, and return formatted diagnostic output for CLI/TUI.
pub fn forward_completed_output(
    display: OutputMode,
    process: CommandResult<ProcessOutput>,
) -> Result<PresentedOutput> {
    use std::io::Write;

    let output = check_process_output(display, process)?;
    let (stdout_forwarded, diagnostic) = match display {
        OutputMode::Silent | OutputMode::ErrorOnly => (false, String::new()),
        OutputMode::Show => (false, output.captured.diagnostic()),
        OutputMode::RawStdout => {
            ensure!(
                !output.captured.stdout_truncated,
                "Terminal output exceeded its limit; nothing was forwarded"
            );
            let forwarded = !output.captured.stdout.is_empty();
            if forwarded {
                let mut stdout = std::io::stdout().lock();
                stdout.write_all(&output.captured.stdout)?;
                stdout.flush()?;
            }
            let mut text = crate::command::display_output(&output.captured.stderr);
            if output.captured.stderr_truncated {
                text.push_str("\n[output truncated]");
            }
            (forwarded, text)
        }
    };
    Ok(PresentedOutput {
        status: output.status,
        display,
        stdout_forwarded,
        diagnostic,
    })
}

impl ScriptConfig {
    fn find(&self, core: CoreType, action_id: &str) -> Option<&ActionDefinition> {
        self.actions
            .iter()
            .find(|action| action.applies_to(core) && action.id == action_id)
    }

    pub fn refreshes_core(&self, core: CoreType, action_id: &str) -> bool {
        self.find(core, action_id)
            .map(ActionDefinition::refreshes_core)
            .unwrap_or_else(|| id::is_core_lifecycle(action_id))
    }

    pub fn menu(&self, core: CoreType) -> impl Iterator<Item = &ActionDefinition> {
        self.actions.iter().filter(move |action| {
            action.applies_to(core) && action.label.is_some() && !id::is_reserved(&action.id)
        })
    }

    fn build_spec(
        &self,
        program: OsString,
        args: Vec<OsString>,
        stdin: Input,
        output: ProcessOutputMode,
        action: &ActionDefinition,
    ) -> CommandSpec {
        CommandSpec::new(program, args)
            .cwd(self.root.clone())
            .env(SCRIPT_DIR_ENV, self.root.as_os_str())
            .stdin(stdin)
            .output(output)
            .timeout(action.cmd.timeout_secs.map(Duration::from_secs))
            .keep_children(action.cmd.keep_children_on_success)
    }

    pub fn execute(
        &self,
        env: ScriptEnv<'_>,
        request: ActionRequest,
        cancel: &AtomicBool,
        resolve_proxy_port: impl FnOnce() -> Result<u16>,
        mut run: impl FnMut(ExecPhase, CommandSpec) -> CommandResult<ProcessOutput>,
    ) -> Result<ActionResult> {
        if cancel.load(Ordering::Acquire) {
            return Err(CommandError::cancelled().into());
        }
        if let ActionRequest::Run(action_id) = &request {
            ensure!(
                !id::is_reserved(action_id),
                "{action_id} cannot be invoked as a plain Run action"
            );
        }
        let status = matches!(request, ActionRequest::Status);
        let Some(action) = self.find(env.core, request.id()) else {
            bail!(
                "{} does not support {} in scripts.json",
                env.core,
                request.id()
            );
        };
        if let ActionRequest::Copy(text) = &request {
            ensure!(text.len() <= 1024 * 1024, "Copy text exceeds 1 MiB");
        }
        let mut context = ScriptContext {
            config: self,
            env,
            path: request.path(),
            proxy_port: None,
            resolve_proxy_port: Some(resolve_proxy_port),
        };
        let program = context.expand(&action.cmd.program)?;
        ensure!(!program.trim().is_empty(), "Empty command program");
        validate_host_path(&program)?;
        let path = Path::new(&program);
        let program = if !path.is_absolute()
            && (program.contains('/') || (cfg!(windows) && program.contains('\\')))
        {
            self.root.join(path).into_os_string()
        } else {
            program.into()
        };
        let args: Vec<OsString> = action
            .cmd
            .args
            .iter()
            .map(|arg| context.expand(arg).map(Into::into))
            .collect::<Result<_>>()?;
        let capture_output = ProcessOutputMode::Capture {
            stdout_limit: if !status && action.cmd.output == OutputMode::RawStdout {
                2 * 1024 * 1024
            } else {
                64 * 1024
            },
            stderr_limit: 64 * 1024,
            fail_on_stdout_overflow: status || action.cmd.output == OutputMode::RawStdout,
        };
        if cancel.load(Ordering::Acquire) {
            return Err(CommandError::cancelled().into());
        }

        if status {
            let spec = self.build_spec(program, args, Input::Closed, capture_output, action);
            let output = run(ExecPhase::Background, spec)?;
            ensure!(
                output.status.success(),
                "status_core failed ({}): {}",
                output.status,
                output.captured.diagnostic()
            );
            let state = parse_status(&output.captured.stdout)
                .with_context(|| output.captured.diagnostic())?;
            let mut diagnostic = crate::command::display_output(&output.captured.stderr)
                .trim()
                .to_owned();
            if output.captured.stderr_truncated {
                diagnostic.push_str("\n[output truncated]");
            }
            return Ok(ActionResult::Status(StatusReport {
                state,
                diagnostic: (!diagnostic.is_empty()).then_some(diagnostic),
            }));
        }

        match action.cmd.mode {
            ExecMode::Background => {
                let stdin = match request {
                    ActionRequest::Copy(text) => Input::Bytes(text.into_bytes()),
                    _ => Input::Closed,
                };
                let spec = self.build_spec(program, args, stdin, capture_output, action);
                let process = run(ExecPhase::Background, spec);
                Ok(ActionResult::Completed {
                    display: action.cmd.output,
                    process,
                })
            }
            ExecMode::Interactive => {
                let spec = self.build_spec(
                    program,
                    args,
                    Input::Inherit,
                    ProcessOutputMode::Inherit,
                    action,
                );
                let process = run(ExecPhase::Interactive { escalated: false }, spec);
                Ok(ActionResult::Completed {
                    display: OutputMode::Silent,
                    process,
                })
            }
            ExecMode::Auto => {
                let capture_spec = self.build_spec(
                    program.clone(),
                    args.clone(),
                    Input::Closed,
                    capture_output,
                    action,
                );
                match run(ExecPhase::Background, capture_spec) {
                    Ok(out) if out.status.code() == Some(AUTH_REQUIRED_EXIT_CODE) => {
                        if cancel.load(Ordering::Acquire) {
                            return Ok(ActionResult::Completed {
                                display: action.cmd.output,
                                process: Err(CommandError::cancelled()),
                            });
                        }
                        if !env.stdin_is_terminal {
                            let diagnostic = if action.cmd.output == OutputMode::Silent {
                                String::new()
                            } else {
                                out.captured.diagnostic()
                            };
                            if diagnostic.is_empty() {
                                bail!(
                                    "Command requires interactive authentication (exit code {AUTH_REQUIRED_EXIT_CODE}), but stdin is not a terminal"
                                );
                            }
                            bail!(
                                "Command requires interactive authentication (exit code {AUTH_REQUIRED_EXIT_CODE}), but stdin is not a terminal\n{diagnostic}"
                            );
                        }
                        let inherit_spec = self.build_spec(
                            program,
                            args,
                            Input::Inherit,
                            ProcessOutputMode::Inherit,
                            action,
                        );
                        let attempt2 =
                            run(ExecPhase::Interactive { escalated: true }, inherit_spec);
                        Ok(ActionResult::Completed {
                            display: OutputMode::Silent,
                            process: attempt2,
                        })
                    }
                    attempt1 => Ok(ActionResult::Completed {
                        display: action.cmd.output,
                        process: attempt1,
                    }),
                }
            }
        }
    }
}

fn parse_status(output: &[u8]) -> Result<ServiceState> {
    let output =
        std::str::from_utf8(output).context("status_core stdout must be UTF-8 without BOM")?;
    match output
        .strip_suffix("\r\n")
        .or_else(|| output.strip_suffix('\n'))
        .unwrap_or(output)
    {
        "active" => Ok(ServiceState::Active),
        "inactive" => Ok(ServiceState::Inactive),
        "missing" => Ok(ServiceState::Missing),
        _ => bail!("status_core must print exactly active, inactive or missing on one line"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{CapturedOutput, CommandErrorKind};
    use crate::config::CoreSection;

    fn test_env(core: CoreType, section: &CoreSection) -> ScriptEnv<'_> {
        test_env_tty(core, section, true)
    }

    fn test_env_tty(
        core: CoreType,
        section: &CoreSection,
        stdin_is_terminal: bool,
    ) -> ScriptEnv<'_> {
        ScriptEnv {
            core,
            section,
            stdin_is_terminal,
        }
    }

    fn no_port() -> Result<u16> {
        bail!("unexpected proxy_port lookup")
    }

    use crate::test_support::exit_status;

    fn output(text: &[u8]) -> ProcessOutput {
        ProcessOutput {
            status: exit_status(0),
            captured: CapturedOutput {
                stdout: text.into(),
                ..Default::default()
            },
        }
    }

    fn output_with_status(code: i32, stdout: &[u8], stderr: &[u8]) -> ProcessOutput {
        ProcessOutput {
            status: exit_status(code),
            captured: CapturedOutput {
                stdout: stdout.into(),
                stderr: stderr.into(),
                ..Default::default()
            },
        }
    }

    fn expected_script_dir(config: &ScriptConfig) -> OsString {
        config.root.as_os_str().to_os_string()
    }

    #[test]
    fn copy_keeps_bytes_in_background_and_retains_command_error_source() {
        let section = CoreSection::default();
        let config = super::super::config::parse(
            &std::env::temp_dir(),
            &serde_json::json!({
                "root": ".",
                "actions": [{
                    "id": "copy",
                    "cmd": {
                        "program": "tool",
                        "args": [],
                        "mode": "background",
                        "output": "raw_stdout"
                    }
                }]
            })
            .to_string(),
        )
        .unwrap();
        let expected_dir = expected_script_dir(&config);
        let result = config
            .execute(
                test_env(CoreType::Mihomo, &section),
                ActionRequest::Copy("中文 ${path}".into()),
                &AtomicBool::new(false),
                no_port,
                |phase, spec| {
                    assert_eq!(phase, ExecPhase::Background);
                    assert_eq!(
                        spec.envs,
                        [(OsString::from(SCRIPT_DIR_ENV), expected_dir.clone())]
                    );
                    assert!(
                        matches!(spec.stdin, Input::Bytes(ref bytes) if bytes == "中文 ${path}".as_bytes())
                    );
                    assert!(!matches!(spec.output, ProcessOutputMode::Inherit));
                    Err(CommandError::cancelled())
                },
            )
            .unwrap();
        let ActionResult::Completed { display, process } = result else {
            panic!()
        };
        assert_eq!(display, OutputMode::RawStdout);
        assert_eq!(
            process.as_ref().unwrap_err().kind,
            CommandErrorKind::Cancelled
        );
        // check_process_output preserves CommandError as the anyhow source.
        let checked_err = check_process_output(display, process).unwrap_err();
        assert_eq!(
            checked_err.downcast_ref::<CommandError>().unwrap().kind,
            CommandErrorKind::Cancelled
        );
        assert!(
            config
                .execute(
                    test_env(CoreType::Mihomo, &section),
                    ActionRequest::Run(id::COPY.into()),
                    &AtomicBool::new(false),
                    no_port,
                    |_, _| panic!()
                )
                .is_err()
        );
        assert!(
            config
                .execute(
                    test_env(CoreType::Mihomo, &section),
                    ActionRequest::Copy("x".repeat(1024 * 1024 + 1)),
                    &AtomicBool::new(false),
                    no_port,
                    |_, _| panic!()
                )
                .is_err()
        );
    }

    #[test]
    fn internal_status_uses_configured_cmd_rejects_plain_run_and_keeps_stderr() {
        let section = CoreSection::default();
        let config = super::super::config::parse(
            &std::env::temp_dir(),
            r#"{"root":".","actions":[{"id":"status_core","cmd":{"program":"tool","args":[],"timeout_secs":10}}]}"#,
        )
        .unwrap();
        let expected_dir = expected_script_dir(&config);
        assert!(
            config
                .execute(
                    test_env(CoreType::Mihomo, &section),
                    ActionRequest::Run(id::STATUS_CORE.into()),
                    &AtomicBool::new(false),
                    no_port,
                    |_, _| panic!()
                )
                .is_err()
        );
        let result = config
            .execute(
                test_env(CoreType::Mihomo, &section),
                ActionRequest::Status,
                &AtomicBool::new(false),
                no_port,
                |phase, spec| {
                    assert_eq!(phase, ExecPhase::Background);
                    assert_eq!(
                        spec.envs,
                        [(OsString::from(SCRIPT_DIR_ENV), expected_dir.clone())]
                    );
                    assert!(matches!(spec.stdin, Input::Closed));
                    assert!(matches!(
                        spec.output,
                        ProcessOutputMode::Capture {
                            stdout_limit: 65536,
                            stderr_limit: 65536,
                            fail_on_stdout_overflow: true
                        }
                    ));
                    assert!(!spec.keep_children_on_success);
                    assert_eq!(spec.timeout, Some(Duration::from_secs(10)));
                    let mut output = output(b"active\r\n");
                    output.captured.stderr = b"warning".to_vec();
                    output.captured.stderr_truncated = true;
                    Ok(output)
                },
            )
            .unwrap();
        let report = result.into_status().unwrap();
        assert_eq!(report.state, ServiceState::Active);
        assert_eq!(
            report.diagnostic.as_deref(),
            Some("warning\n[output truncated]")
        );
        for invalid in [
            "active\n\n",
            " active",
            "ACTIVE",
            "active extra",
            "\u{feff}active",
        ] {
            assert!(parse_status(invalid.as_bytes()).is_err());
        }
    }

    #[test]
    fn context_actions_are_hidden_and_target_path_is_literal() {
        let section = CoreSection::default();
        let config = super::super::config::parse(
            &std::env::temp_dir(),
            r#"{"root":".","actions":[
                {"id":"edit_file","cmd":{"program":"tool","args":["${path}"],"mode":"interactive"}},
                {"id":"custom","label":"Visible","cmd":{"program":"tool","args":[]}},
                {"id":"hidden","cmd":{"program":"tool","args":[]}}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            config
                .menu(CoreType::Mihomo)
                .map(|a| a.id.as_str())
                .collect::<Vec<_>>(),
            ["custom"]
        );
        let path = std::env::temp_dir().join("中文 ${root}");
        config
            .execute(
                test_env(CoreType::Mihomo, &section),
                ActionRequest::EditFile(path.clone()),
                &AtomicBool::new(false),
                no_port,
                |phase, spec| {
                    assert_eq!(phase, ExecPhase::Interactive { escalated: false });
                    assert_eq!(spec.args, [path.clone().into_os_string()]);
                    Ok(output(b""))
                },
            )
            .unwrap();
        assert!(
            config
                .execute(
                    test_env(CoreType::Mihomo, &section),
                    ActionRequest::Status,
                    &AtomicBool::new(false),
                    no_port,
                    |_, _| panic!(),
                )
                .is_err()
        );
    }

    #[test]
    fn auto_mode_handles_stage1_completion_escalation_non_tty_and_cancel() {
        let section = CoreSection::default();
        let config = super::super::config::parse(
            &std::env::temp_dir(),
            r#"{"root":"scripts","actions":[
                {"id":"start_core","cmd":{"program":"tool","args":["${root}","${proxy_port}"],"mode":"auto","timeout_secs":15,"keep_children_on_success":true}},
                {"id":"quiet_core","cmd":{"program":"tool","args":[],"mode":"auto","output":"silent"}}
            ]}"#,
        )
        .unwrap();
        let expected_dir = expected_script_dir(&config);

        // 1. Stage 1 exit 0: single Background call, preserves ErrorOnly display.
        let mut calls = 0;
        let result = config
            .execute(
                test_env(CoreType::Singbox, &section),
                ActionRequest::Run("start_core".into()),
                &AtomicBool::new(false),
                || Ok(7890),
                |phase, spec| {
                    calls += 1;
                    assert_eq!(phase, ExecPhase::Background);
                    assert!(matches!(spec.stdin, Input::Closed));
                    assert!(matches!(spec.output, ProcessOutputMode::Capture { .. }));
                    assert_eq!(
                        spec.envs,
                        [(OsString::from(SCRIPT_DIR_ENV), expected_dir.clone())]
                    );
                    assert_eq!(spec.args, [expected_dir.clone(), OsString::from("7890")]);
                    Ok(output(b"done"))
                },
            )
            .unwrap();
        assert_eq!(calls, 1);
        let ActionResult::Completed { display, process } = result else {
            panic!()
        };
        assert_eq!(display, OutputMode::ErrorOnly);
        assert!(process.unwrap().status.success());

        // 2. Stage 1 nonzero (not 77): single call, no escalation, retains stderr diagnostic.
        let mut calls = 0;
        let result = config
            .execute(
                test_env(CoreType::Singbox, &section),
                ActionRequest::Run("start_core".into()),
                &AtomicBool::new(false),
                || Ok(7890),
                |phase, _| {
                    calls += 1;
                    assert_eq!(phase, ExecPhase::Background);
                    Ok(output_with_status(1, b"", b"unit failed"))
                },
            )
            .unwrap();
        assert_eq!(calls, 1);
        let ActionResult::Completed { display, process } = result else {
            panic!()
        };
        assert_eq!(display, OutputMode::ErrorOnly);
        let err = check_process_output(display, process).unwrap_err();
        assert!(err.to_string().contains("unit failed"));

        // 3. Stage 1 exit 77 + TTY: escalates with identical expanded spec, proxy_port resolved once.
        let mut port_lookups = 0;
        let mut seen = Vec::new();
        let result = config
            .execute(
                test_env(CoreType::Singbox, &section),
                ActionRequest::Run("start_core".into()),
                &AtomicBool::new(false),
                || {
                    port_lookups += 1;
                    Ok(2080)
                },
                |phase, spec| {
                    let is_inherit = matches!(spec.output, ProcessOutputMode::Inherit);
                    let stdin_inherit = matches!(spec.stdin, Input::Inherit);
                    let stdin_closed = matches!(spec.stdin, Input::Closed);
                    seen.push((
                        phase,
                        spec.program,
                        spec.args,
                        spec.cwd,
                        spec.envs,
                        spec.timeout,
                        spec.keep_children_on_success,
                        is_inherit,
                        stdin_inherit,
                        stdin_closed,
                    ));
                    if seen.len() == 1 {
                        Ok(output_with_status(AUTH_REQUIRED_EXIT_CODE, b"", b""))
                    } else {
                        Ok(output(b""))
                    }
                },
            )
            .unwrap();
        assert_eq!(port_lookups, 1);
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].0, ExecPhase::Background);
        assert!(!seen[0].7 && seen[0].9);
        assert_eq!(seen[1].0, ExecPhase::Interactive { escalated: true });
        assert!(seen[1].7 && seen[1].8);
        assert_eq!(seen[0].1, seen[1].1);
        assert_eq!(seen[0].2, seen[1].2);
        assert_eq!(seen[0].3, seen[1].3);
        assert_eq!(seen[0].4, seen[1].4);
        assert_eq!(seen[0].5, seen[1].5);
        assert_eq!(seen[0].6, seen[1].6);
        let ActionResult::Completed { display, process } = result else {
            panic!()
        };
        assert_eq!(display, OutputMode::Silent);
        assert!(process.unwrap().status.success());

        // 4. Stage 1 exit 77 + non-TTY: no stage 2, returns clear error directly (not fabricated CommandErrorKind::Io).
        for (action_id, expect_diagnostic) in [("start_core", true), ("quiet_core", false)] {
            let mut calls = 0;
            let err = config
                .execute(
                    test_env_tty(CoreType::Singbox, &section, false),
                    ActionRequest::Run(action_id.into()),
                    &AtomicBool::new(false),
                    || Ok(2080),
                    |phase, _| {
                        calls += 1;
                        assert_eq!(phase, ExecPhase::Background);
                        Ok(output_with_status(
                            AUTH_REQUIRED_EXIT_CODE,
                            b"stage1-out",
                            b"stage1-err",
                        ))
                    },
                )
                .unwrap_err();
            assert_eq!(calls, 1);
            assert!(err.downcast_ref::<CommandError>().is_none());
            let formatted = err.to_string();
            assert!(formatted.contains("interactive authentication"));
            assert!(formatted.contains("terminal"));
            assert_eq!(formatted.contains("stage1-err"), expect_diagnostic);
        }

        // 5. Stage 1 exit 77 + cancelled: no stage 2, returns Cancelled.
        let cancel = AtomicBool::new(false);
        let mut calls = 0;
        let result = config
            .execute(
                test_env(CoreType::Singbox, &section),
                ActionRequest::Run("start_core".into()),
                &cancel,
                || Ok(2080),
                |phase, _| {
                    calls += 1;
                    assert_eq!(phase, ExecPhase::Background);
                    cancel.store(true, Ordering::Release);
                    Ok(output_with_status(AUTH_REQUIRED_EXIT_CODE, b"", b""))
                },
            )
            .unwrap();
        assert_eq!(calls, 1);
        let ActionResult::Completed { process, .. } = result else {
            panic!()
        };
        assert_eq!(process.unwrap_err().kind, CommandErrorKind::Cancelled);
    }

    #[cfg(unix)]
    #[test]
    fn unix_shell_lib_and_service_scripts_follow_auth_exit_protocol() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::test_support::TempDir::new("clashtui-sh-proto");
        let stubs = dir.join("stubs");
        std::fs::create_dir_all(&stubs).unwrap();

        let write_exec = |name: &str, body: &str| {
            let path = stubs.join(name);
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };

        // Ensure run_privileged always exercises the non-root sudo path even in root containers.
        write_exec(
            "id",
            "#!/bin/sh\nif [ \"${1:-}\" = -u ]; then printf '1000\\n'; else exec /usr/bin/id \"$@\"; fi\n",
        );
        // Mock sudo that validates -n and LC_ALL=C and simulates classic sudo, sudo-rs, and errors.
        write_exec(
            "sudo",
            r#"#!/bin/sh
if [ "${1:-}" != "-n" ] || [ "${2:-}" != "--" ]; then
    printf 'unexpected sudo args: %s\n' "$*" >&2
    exit 99
fi
shift 2
case "${MOCK_SUDO_MODE:-ok}" in
    ok)
        exec "$@"
        ;;
    need_pw)
        if [ "${LC_ALL:-}" = C ]; then
            printf 'sudo: a password is required\n' >&2
        else
            printf 'sudo: 需要密码\n' >&2
        fi
        exit 1
        ;;
    need_tty)
        if [ "${LC_ALL:-}" = C ]; then
            printf 'sudo: a terminal is required to read the password\n' >&2
        else
            printf 'sudo: 需要终端\n' >&2
        fi
        exit 1
        ;;
    sudo_rs)
        if [ "${LC_ALL:-}" = C ]; then
            printf 'sudo: interactive authentication is required\n' >&2
        else
            printf 'sudo: 需要交互认证\n' >&2
        fi
        exit 1
        ;;
    denied)
        printf 'user is not in the sudoers file\n' >&2
        exit 1
        ;;
    cmd_fail)
        printf 'backend failure detail\n' >&2
        exit 42
        ;;
esac
"#,
        );
        write_exec(
            "systemctl",
            r#"#!/bin/sh
if [ "${1:-}" = show ]; then
    printf 'LoadState=loaded\nActiveState=inactive\n'
    exit 0
fi
exit 0
"#,
        );
        write_exec(
            "rc-service",
            r#"#!/bin/sh
if [ "${1:-}" = "--exists" ]; then
    exit 0
fi
if [ "${2:-}" = status ]; then
    printf ' * status: stopped\n'
    exit 3
fi
exit 0
"#,
        );
        write_exec(
            "launchctl",
            r#"#!/bin/sh
if [ "${1:-}" = print ]; then
    printf 'state = running\n'
    exit 0
fi
exit 0
"#,
        );

        let manifest_scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("contrib/scripts");
        let path_env = format!(
            "{}:{}",
            stubs.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let cancel = AtomicBool::new(false);

        let run_sh = |script_body: Option<&str>,
                      args: Vec<OsString>,
                      inject_dir: Option<&Path>,
                      sudo_mode: &str| {
            let mut full_args = Vec::new();
            if let Some(body) = script_body {
                full_args.push("-c".into());
                full_args.push(body.into());
            }
            full_args.extend(args);
            let mut envs = vec![
                ("PATH".into(), path_env.clone().into()),
                ("LC_ALL".into(), "zh_CN.UTF-8".into()),
                ("MOCK_SUDO_MODE".into(), sudo_mode.into()),
            ];
            if let Some(dir) = inject_dir {
                envs.push((SCRIPT_DIR_ENV.into(), dir.as_os_str().to_os_string()));
            }
            crate::command::run(
                CommandSpec {
                    program: "/bin/sh".into(),
                    args: full_args,
                    cwd: Some(manifest_scripts.clone()),
                    envs,
                    stdin: Input::Closed,
                    output: ProcessOutputMode::Capture {
                        stdout_limit: 64 * 1024,
                        stderr_limit: 64 * 1024,
                        fail_on_stdout_overflow: false,
                    },
                    timeout: Some(Duration::from_secs(5)),
                    keep_children_on_success: false,
                },
                &cancel,
            )
            .unwrap()
        };

        // 1. Direct lib/clashtui.sh tests (with set -eu, non-English LC_ALL, stdout/stderr isolation, || fail).
        let lib_ok = run_sh(
            Some(
                r#"set -eu
. "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"
out=$(run_privileged printf 'hello-stdout')
printf '%s|%s' "$out" "$LC_ALL"
"#,
            ),
            vec![],
            Some(&manifest_scripts),
            "ok",
        );
        assert_eq!(lib_ok.status.code(), Some(0));
        assert_eq!(lib_ok.captured.stdout, b"hello-stdout|zh_CN.UTF-8");
        assert!(lib_ok.captured.stderr.is_empty());

        for auth_mode in ["need_pw", "need_tty", "sudo_rs"] {
            let res = run_sh(
                Some(
                    r#"set -eu
. "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"
run_privileged true || fail 'must not override 77'
"#,
                ),
                vec![],
                Some(&manifest_scripts),
                auth_mode,
            );
            assert_eq!(
                res.status.code(),
                Some(AUTH_REQUIRED_EXIT_CODE),
                "mode {auth_mode} stderr={:?}",
                String::from_utf8_lossy(&res.captured.stderr)
            );
            assert!(res.captured.stderr.is_empty());
        }

        let lib_cmd_fail = run_sh(
            Some(
                r#"set -u
. "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"
run_privileged true
"#,
            ),
            vec![],
            Some(&manifest_scripts),
            "cmd_fail",
        );
        assert_eq!(lib_cmd_fail.status.code(), Some(42));
        assert!(
            String::from_utf8_lossy(&lib_cmd_fail.captured.stderr)
                .contains("backend failure detail")
        );

        let lib_or_fail = run_sh(
            Some(
                r#"set -eu
. "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"
run_privileged true || fail 'wrapped error'
"#,
            ),
            vec![],
            Some(&manifest_scripts),
            "denied",
        );
        assert_eq!(lib_or_fail.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&lib_or_fail.captured.stderr);
        assert!(stderr.contains("not in the sudoers file"));
        assert!(stderr.contains("wrapped error"));

        // 2. Real service.sh scripts (systemd, openrc, launchd) both with CLASHTUI_SCRIPT_DIR and without.
        for (rel_script, op, expect_fail_code) in [
            ("coresrvctrl/systemd/service.sh", "start", 42),
            ("coresrvctrl/openrc/service.sh", "start", 42),
            ("coresrvctrl/launchd/service.sh", "enable-autostart", 42),
            // launchd stop exercises `run_launchctl unload "$plist" || fail ...`
            ("coresrvctrl/launchd/service.sh", "stop", 1),
        ] {
            let script_path = manifest_scripts.join(rel_script);
            for inject_dir in [Some(manifest_scripts.as_path()), None] {
                let mk_args = || {
                    vec![
                        script_path.as_os_str().to_os_string(),
                        "--operation".into(),
                        op.into(),
                        "--scope".into(),
                        "system".into(),
                        "--service-name".into(),
                        "clashtui_mihomo".into(),
                    ]
                };

                // Skip launchd stop "ok" because post-unload query_status inspects /Library/LaunchDaemons.
                if !(rel_script.contains("launchd") && op == "stop") {
                    let ok = run_sh(None, mk_args(), inject_dir, "ok");
                    assert_eq!(
                        ok.status.code(),
                        Some(0),
                        "{rel_script} {op} inject={:?} stderr={:?}",
                        inject_dir.is_some(),
                        String::from_utf8_lossy(&ok.captured.stderr)
                    );
                }

                for auth_mode in ["need_pw", "sudo_rs"] {
                    let auth = run_sh(None, mk_args(), inject_dir, auth_mode);
                    assert_eq!(
                        auth.status.code(),
                        Some(AUTH_REQUIRED_EXIT_CODE),
                        "{rel_script} {op} {auth_mode} inject={:?} stderr={:?}",
                        inject_dir.is_some(),
                        String::from_utf8_lossy(&auth.captured.stderr)
                    );
                }

                let failed = run_sh(None, mk_args(), inject_dir, "cmd_fail");
                assert_eq!(
                    failed.status.code(),
                    Some(expect_fail_code),
                    "{rel_script} {op} cmd_fail inject={:?}",
                    inject_dir.is_some()
                );
                assert!(
                    String::from_utf8_lossy(&failed.captured.stderr)
                        .contains("backend failure detail"),
                    "{rel_script} {op} lost stderr"
                );
            }
        }

        // 3. End-to-end ScriptConfig::execute -> command::run with unix.json template and CLASHTUI_SCRIPT_DIR.
        let unix_template = std::fs::read_to_string(manifest_scripts.join("unix.json")).unwrap();
        let rendered = unix_template
            .replace("${backend}", "systemd")
            .replace("\"${scope}\"", "\"system\"");
        let config = super::super::config::parse(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("contrib")
                .as_path(),
            &rendered,
        )
        .unwrap();
        let mut section = CoreSection::default();
        section.core_service.service_name = "clashtui_mihomo".into();

        // Passwordless start finishes in stage 1 with ErrorOnly.
        let mut modes = Vec::new();
        let ok_res = config
            .execute(
                test_env(CoreType::Mihomo, &section),
                ActionRequest::Run("start_core".into()),
                &cancel,
                no_port,
                |mode, mut spec| {
                    modes.push(mode);
                    spec.envs.push(("PATH".into(), path_env.clone().into()));
                    spec.envs.push(("MOCK_SUDO_MODE".into(), "ok".into()));
                    crate::command::run(spec, &cancel)
                },
            )
            .unwrap();
        assert_eq!(modes, [ExecPhase::Background]);
        let ActionResult::Completed { display, process } = ok_res else {
            panic!()
        };
        assert_eq!(display, OutputMode::ErrorOnly);
        assert!(process.unwrap().status.success());

        // Auth-required start on TTY triggers stage 2 escalation after real service.sh exits 77.
        let mut modes = Vec::new();
        let esc_res = config
            .execute(
                test_env(CoreType::Mihomo, &section),
                ActionRequest::Run("start_core".into()),
                &cancel,
                no_port,
                |mode, mut spec| {
                    modes.push(mode);
                    if mode == ExecPhase::Background {
                        spec.envs.push(("PATH".into(), path_env.clone().into()));
                        spec.envs.push(("MOCK_SUDO_MODE".into(), "need_pw".into()));
                        crate::command::run(spec, &cancel)
                    } else {
                        Ok(output(b""))
                    }
                },
            )
            .unwrap();
        assert_eq!(
            modes,
            [
                ExecPhase::Background,
                ExecPhase::Interactive { escalated: true }
            ]
        );
        let ActionResult::Completed { display, process } = esc_res else {
            panic!()
        };
        assert_eq!(display, OutputMode::Silent);
        assert!(process.unwrap().status.success());
    }

    #[cfg(unix)]
    #[test]
    fn unix_shell_named_args_and_script_entry_contracts() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::test_support::TempDir::new("clashtui-sh-args");
        let stubs = dir.join("stubs");
        std::fs::create_dir_all(&stubs).unwrap();

        let write_exec = |name: &str, body: &str| {
            let path = stubs.join(name);
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };

        write_exec(
            "systemctl",
            "#!/bin/sh\nif [ \"${1:-}\" = show ]; then printf 'LoadState=loaded\\nActiveState=active\\n'; fi\nexit 0\n",
        );
        write_exec(
            "rc-service",
            "#!/bin/sh\nif [ \"${1:-}\" = '--exists' ]; then exit 0; fi\nif [ \"${2:-}\" = status ]; then printf ' * status: started\\n'; fi\nexit 0\n",
        );
        write_exec(
            "launchctl",
            "#!/bin/sh\nif [ \"${1:-}\" = print ]; then printf 'state = running\\n'; fi\nexit 0\n",
        );
        write_exec(
            "uname",
            "#!/bin/sh\nprintf '%s\\n' \"${MOCK_UNAME:-Linux}\"\n",
        );
        write_exec(
            "open",
            "#!/bin/sh\nprintf 'open:%d:%s\\n' \"$#\" \"${1-}\"\n",
        );
        write_exec(
            "xdg-open",
            "#!/bin/sh\nprintf 'xdg-open:%d:%s\\n' \"$#\" \"${1-}\"\n",
        );

        let manifest_scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("contrib/scripts");
        let path_env = format!(
            "{}:{}",
            stubs.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let cancel = AtomicBool::new(false);

        let run_lib = |fn_name: &str, post_echo: &str, args: &[&str]| {
            let body = format!(
                "set -eu\n. \"$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh\"\npath=untouched\n{fn_name} \"$@\"\n{post_echo}\n"
            );
            let mut full_args: Vec<OsString> = vec!["-c".into(), body.into(), "test-sh".into()];
            full_args.extend(args.iter().map(OsString::from));
            crate::command::run(
                CommandSpec {
                    program: "/bin/sh".into(),
                    args: full_args,
                    cwd: Some(dir.to_path_buf()),
                    envs: vec![
                        ("PATH".into(), path_env.clone().into()),
                        (
                            SCRIPT_DIR_ENV.into(),
                            manifest_scripts.as_os_str().to_os_string(),
                        ),
                    ],
                    stdin: Input::Closed,
                    output: ProcessOutputMode::Capture {
                        stdout_limit: 64 * 1024,
                        stderr_limit: 64 * 1024,
                        fail_on_stdout_overflow: false,
                    },
                    timeout: Some(Duration::from_secs(5)),
                    keep_children_on_success: false,
                },
                &cancel,
            )
            .unwrap()
        };

        let run_script = |rel_script: &str,
                          args: &[&str],
                          inject_dir: Option<&Path>,
                          extra_envs: &[(&str, &str)],
                          stdin: Input| {
            let script_path = manifest_scripts.join(rel_script);
            let mut full_args: Vec<OsString> = Vec::new();
            let mut envs = vec![
                ("PATH".into(), path_env.clone().into()),
                ("SSH_TTY".into(), "".into()),
                ("SSH_CONNECTION".into(), "".into()),
                ("SSH_CLIENT".into(), "".into()),
                ("DISPLAY".into(), "".into()),
                ("WAYLAND_DISPLAY".into(), "".into()),
            ];
            if let Some(script_dir) = inject_dir {
                full_args.push(script_path.as_os_str().to_os_string());
                full_args.extend(args.iter().map(OsString::from));
                envs.push((SCRIPT_DIR_ENV.into(), script_dir.as_os_str().to_os_string()));
            } else {
                // Unset CLASHTUI_SCRIPT_DIR explicitly so fallback relative sourcing is genuinely exercised.
                full_args.push("-c".into());
                full_args.push("unset CLASHTUI_SCRIPT_DIR; exec /bin/sh \"$@\"".into());
                full_args.push("unset-wrapper".into());
                full_args.push(script_path.as_os_str().to_os_string());
                full_args.extend(args.iter().map(OsString::from));
            }
            for (k, v) in extra_envs {
                envs.push(((*k).into(), (*v).into()));
            }
            crate::command::run(
                CommandSpec {
                    program: "/bin/sh".into(),
                    args: full_args,
                    // Run outside contrib/scripts so relative fallback must rely on dirname "$0".
                    cwd: Some(dir.to_path_buf()),
                    envs,
                    stdin,
                    output: ProcessOutputMode::Capture {
                        stdout_limit: 64 * 1024,
                        stderr_limit: 64 * 1024,
                        fail_on_stdout_overflow: false,
                    },
                    timeout: Some(Duration::from_secs(5)),
                    keep_children_on_success: false,
                },
                &cancel,
            )
            .unwrap()
        };

        let assert_fail = |res: &ProcessOutput, expected_msg: &str, context: &str| {
            let stderr = String::from_utf8_lossy(&res.captured.stderr);
            assert_eq!(
                res.status.code(),
                Some(1),
                "{context}: expected exit 1, stderr={stderr:?}"
            );
            assert!(
                stderr.contains(expected_msg),
                "{context}: expected stderr containing {expected_msg:?}, got {stderr:?}"
            );
            assert!(
                !stderr.contains("unbound variable") && !stderr.contains("parameter not set"),
                "{context}: triggered set -u failure: {stderr:?}"
            );
        };

        // 1. Direct parse_service_args under set -eu: out-of-order, --key=val, and last-wins.
        let ok = run_lib(
            "parse_service_args",
            "printf '%s|%s|%s' \"$operation\" \"$scope\" \"$service\"",
            &[
                "--service-name",
                "clashtui_mihomo",
                "--scope=system",
                "--operation",
                "start",
            ],
        );
        assert_eq!(ok.status.code(), Some(0));
        assert_eq!(ok.captured.stdout, b"start|system|clashtui_mihomo");

        let last_wins = run_lib(
            "parse_service_args",
            "printf '%s|%s|%s' \"$operation\" \"$scope\" \"$service\"",
            &[
                "--operation",
                "stop",
                "--scope",
                "user",
                "--service-name",
                "old",
                "--operation=reload",
                "--scope=system",
                "--service-name=svc.1@test:foo-bar",
            ],
        );
        assert_eq!(last_wins.status.code(), Some(0));
        assert_eq!(
            last_wins.captured.stdout,
            b"reload|system|svc.1@test:foo-bar"
        );

        for (args, expected) in [
            (
                vec!["start", "system", "clashtui_mihomo"],
                "Unknown argument: start",
            ),
            (
                vec!["--operation", "start", "--service-name", "clashtui_mihomo"],
                "Missing required option: --scope",
            ),
            (
                vec!["--scope", "system", "--service-name", "clashtui_mihomo"],
                "Missing required option: --operation",
            ),
            (
                vec!["--operation", "start", "--scope", "system"],
                "Missing required option: --service-name",
            ),
            (
                vec![
                    "--scope",
                    "system",
                    "--service-name",
                    "clashtui_mihomo",
                    "--operation",
                ],
                "Missing value for --operation",
            ),
            (
                vec![
                    "--operation",
                    "",
                    "--scope",
                    "system",
                    "--service-name",
                    "clashtui_mihomo",
                ],
                "Missing value for --operation",
            ),
            (
                vec![
                    "--operation=",
                    "--scope",
                    "system",
                    "--service-name",
                    "clashtui_mihomo",
                ],
                "Missing value for --operation",
            ),
            (
                vec![
                    "--operation",
                    "start",
                    "--scope=",
                    "--service-name",
                    "clashtui_mihomo",
                ],
                "Missing value for --scope",
            ),
            (
                vec![
                    "--operation",
                    "start",
                    "--scope",
                    "system",
                    "--service-name=",
                ],
                "Missing value for --service-name",
            ),
            (
                vec![
                    "--operation",
                    "start",
                    "--scope",
                    "system",
                    "--service-name",
                    "-bad",
                ],
                "Invalid service name",
            ),
            (
                vec![
                    "--operation",
                    "bogus",
                    "--scope",
                    "system",
                    "--service-name",
                    "clashtui_mihomo",
                ],
                "Unknown operation: bogus",
            ),
            (
                vec![
                    "--operation",
                    "start",
                    "--scope",
                    "global",
                    "--service-name",
                    "clashtui_mihomo",
                ],
                "Unknown scope: global",
            ),
        ] {
            let res = run_lib("parse_service_args", "", &args);
            assert_fail(&res, expected, &format!("parse_service_args {args:?}"));
        }

        // 2. Direct parse_open_args under set -eu: target_path (never mutates $path), --key=val with '=' in value.
        let open_ok = run_lib(
            "parse_open_args",
            "printf '%s|%s' \"$path\" \"$target_path\"",
            &["--path", "/tmp/first", "--path=/dir/--weird=name"],
        );
        assert_eq!(open_ok.status.code(), Some(0));
        assert_eq!(open_ok.captured.stdout, b"untouched|/dir/--weird=name");

        for (args, expected) in [
            (vec!["/tmp/a"], "Unknown argument: /tmp/a"),
            (vec![], "Missing required option: --path"),
            (vec!["--path"], "Missing value for --path"),
            (vec!["--path", ""], "Missing value for --path"),
            (vec!["--path="], "Missing value for --path"),
            (
                vec!["--path", "relative/path"],
                "open.sh: --path must be absolute",
            ),
        ] {
            let res = run_lib("parse_open_args", "", &args);
            assert_fail(&res, expected, &format!("parse_open_args {args:?}"));
        }

        // 3. Direct parse_copy_args under set -eu: default auto, --backend / --backend=, negative cases.
        let copy_default = run_lib("parse_copy_args", "printf '%s' \"$backend\"", &[]);
        assert_eq!(copy_default.status.code(), Some(0));
        assert_eq!(copy_default.captured.stdout, b"auto");

        let copy_eq = run_lib(
            "parse_copy_args",
            "printf '%s' \"$backend\"",
            &["--backend", "xclip", "--backend=osc52"],
        );
        assert_eq!(copy_eq.status.code(), Some(0));
        assert_eq!(copy_eq.captured.stdout, b"osc52");

        for (args, expected) in [
            (vec!["auto"], "Unknown argument: auto"),
            (vec!["--backend"], "Missing value for --backend"),
            (vec!["--backend", ""], "Missing value for --backend"),
            (vec!["--backend="], "Missing value for --backend"),
            (
                vec!["--backend", "unknown"],
                "Unknown clipboard backend: unknown",
            ),
        ] {
            let res = run_lib("parse_copy_args", "", &args);
            assert_fail(&res, expected, &format!("parse_copy_args {args:?}"));
        }

        // 4. Real service.sh scripts: out-of-order + '=' syntax and legacy positional rejection.
        for rel_script in [
            "coresrvctrl/systemd/service.sh",
            "coresrvctrl/openrc/service.sh",
            "coresrvctrl/launchd/service.sh",
        ] {
            for inject_dir in [Some(manifest_scripts.as_path()), None] {
                let ok = run_script(
                    rel_script,
                    &[
                        "--service-name",
                        "clashtui_mihomo",
                        "--scope=system",
                        "--operation=status",
                    ],
                    inject_dir,
                    &[],
                    Input::Closed,
                );
                assert_eq!(
                    ok.status.code(),
                    Some(0),
                    "{rel_script} inject={} stderr={:?}",
                    inject_dir.is_some(),
                    String::from_utf8_lossy(&ok.captured.stderr)
                );
                assert_eq!(ok.captured.stdout, b"active\n");

                let legacy = run_script(
                    rel_script,
                    &["start", "system", "clashtui_mihomo"],
                    inject_dir,
                    &[],
                    Input::Closed,
                );
                assert_fail(&legacy, "Unknown argument: start", rel_script);
            }
        }

        // 5. Real copy.sh: default (no args), --backend osc52, --backend=osc52 (preserves trailing newlines),
        //    both with CLASHTUI_SCRIPT_DIR injected and without, plus negative cases.
        let sample = b"hello\n\n";
        let expected_osc52 = b"\x1b]52;c;aGVsbG8KCg==\x07";
        for inject_dir in [Some(manifest_scripts.as_path()), None] {
            let default_auto = run_script(
                "clipboard/copy.sh",
                &[],
                inject_dir,
                &[("SSH_TTY", "/dev/pts/0")],
                Input::Bytes(sample.to_vec()),
            );
            assert_eq!(
                default_auto.status.code(),
                Some(0),
                "copy.sh default inject={} stderr={:?}",
                inject_dir.is_some(),
                String::from_utf8_lossy(&default_auto.captured.stderr)
            );
            assert_eq!(default_auto.captured.stdout, expected_osc52);
            assert!(default_auto.captured.stderr.is_empty());

            for args in [&["--backend", "osc52"][..], &["--backend=osc52"][..]] {
                let explicit = run_script(
                    "clipboard/copy.sh",
                    args,
                    inject_dir,
                    &[],
                    Input::Bytes(sample.to_vec()),
                );
                assert_eq!(
                    explicit.status.code(),
                    Some(0),
                    "copy.sh {args:?} inject={} stderr={:?}",
                    inject_dir.is_some(),
                    String::from_utf8_lossy(&explicit.captured.stderr)
                );
                assert_eq!(explicit.captured.stdout, expected_osc52);
                assert!(explicit.captured.stderr.is_empty());
            }

            for (args, expected) in [
                (vec!["auto"], "Unknown argument: auto"),
                (vec!["--backend"], "Missing value for --backend"),
                (vec!["--backend="], "Missing value for --backend"),
                (
                    vec!["--backend", "unknown"],
                    "Unknown clipboard backend: unknown",
                ),
            ] {
                let res = run_script(
                    "clipboard/copy.sh",
                    &args,
                    inject_dir,
                    &[],
                    Input::Bytes(b"x".to_vec()),
                );
                assert_fail(&res, expected, &format!("copy.sh {args:?}"));
            }
        }

        // 6. Real open.sh: fallback ../lib/clashtui.sh loading, Darwin/Linux launch without `--` on xdg-open,
        //    updated mode: "interactive" hint, and negative cases.
        for inject_dir in [Some(manifest_scripts.as_path()), None] {
            let darwin_ok = run_script(
                "files/open.sh",
                &["--path", "/dir/--weird=name"],
                inject_dir,
                &[("MOCK_UNAME", "Darwin")],
                Input::Closed,
            );
            assert_eq!(
                darwin_ok.status.code(),
                Some(0),
                "open.sh Darwin inject={} stderr={:?}",
                inject_dir.is_some(),
                String::from_utf8_lossy(&darwin_ok.captured.stderr)
            );
            assert_eq!(darwin_ok.captured.stdout, b"open:1:/dir/--weird=name\n");

            let linux_ok = run_script(
                "files/open.sh",
                &["--path=/dir/--weird=name"],
                inject_dir,
                &[("MOCK_UNAME", "Linux"), ("DISPLAY", ":0")],
                Input::Closed,
            );
            assert_eq!(
                linux_ok.status.code(),
                Some(0),
                "open.sh Linux inject={} stderr={:?}",
                inject_dir.is_some(),
                String::from_utf8_lossy(&linux_ok.captured.stderr)
            );
            assert_eq!(linux_ok.captured.stdout, b"xdg-open:1:/dir/--weird=name\n");

            let no_desktop = run_script(
                "files/open.sh",
                &["--path", "/tmp/a"],
                inject_dir,
                &[("MOCK_UNAME", "Linux")],
                Input::Closed,
            );
            assert_fail(&no_desktop, "mode: \"interactive\"", "open.sh no desktop");

            for (args, expected) in [
                (vec!["/tmp/a"], "Unknown argument: /tmp/a"),
                (vec![], "Missing required option: --path"),
                (vec!["--path"], "Missing value for --path"),
                (vec!["--path="], "Missing value for --path"),
                (
                    vec!["--path", "relative/path"],
                    "open.sh: --path must be absolute",
                ),
            ] {
                let res = run_script("files/open.sh", &args, inject_dir, &[], Input::Closed);
                assert_fail(&res, expected, &format!("open.sh {args:?}"));
            }
        }
    }
}
