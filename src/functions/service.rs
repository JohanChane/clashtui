//! Service script helpers shared between synchronous CLI commands and TUI jobs.
use crate::{
    command::{self, CommandError, CommandResult, CommandSpec, ProcessOutput, ProcessOutputMode},
    config::{self, CONFIG, CoreType},
    scripts::{self, ActionRequest, ActionResult, OutputMode, ScriptConfig, ServiceState},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug)]
pub enum SingboxReloadOutcome {
    /// Service is not running; config stays saved on disk without starting it.
    Saved,
    /// Service was running and `reload_core` ran.
    Reloaded(ActionResult),
}

pub fn singbox_api_running() -> bool {
    matches!(
        crate::functions::restful::core_detect::probe(),
        Ok((CoreType::Singbox, _))
    )
}

pub fn reload_singbox_if_running(
    scripts_config: Result<&ScriptConfig>,
    cancel: &AtomicBool,
    mut execute: impl FnMut(&ScriptConfig, ActionRequest) -> Result<ActionResult>,
    mut api_running: impl FnMut() -> bool,
) -> Result<SingboxReloadOutcome> {
    if cancel.load(Ordering::Acquire) {
        return Err(CommandError::cancelled().into());
    }
    let config = match scripts_config {
        Ok(config) => config,
        Err(script_error) => {
            if api_running() {
                bail!("Config saved, but cannot reload running sing-box: {script_error:#}");
            }
            return Ok(SingboxReloadOutcome::Saved);
        }
    };

    let ActionResult::Status(report) = execute(config, ActionRequest::Status)
        .context("Config saved, but failed to check sing-box service status")?
    else {
        bail!("Invalid status_core result");
    };
    if let Some(diagnostic) = &report.diagnostic {
        log::warn!("sing-box: status_core: {diagnostic}");
    }
    let active = match report.state {
        ServiceState::Active => true,
        ServiceState::Inactive | ServiceState::Missing => false,
        ServiceState::Unsupported => api_running(),
    };

    if cancel.load(Ordering::Acquire) {
        return Err(CommandError::cancelled().into());
    }
    if !active {
        return Ok(SingboxReloadOutcome::Saved);
    }

    let result = execute(config, ActionRequest::Run("reload_core".into()))
        .context("Config saved, but cannot reload running sing-box")?;
    Ok(SingboxReloadOutcome::Reloaded(result))
}

fn run_cli_spec(
    core: CoreType,
    id: &str,
    spec: CommandSpec,
    cancel: &Arc<AtomicBool>,
) -> CommandResult<ProcessOutput> {
    let _signals = command::signal_scope(cancel.clone()).map_err(command::CommandError::io)?;
    let interactive = matches!(spec.output, ProcessOutputMode::Inherit);
    if interactive {
        println!("{}: {id}", core.id());
    }
    let result = command::run(spec, cancel);
    if interactive && let Ok(output) = &result {
        println!("Command exited: {}", output.status);
    }
    result
}

fn present_cli_result(core: CoreType, id: &str, result: ActionResult) -> Result<String> {
    if let ActionResult::Completed { display, process } = result {
        let output = match process {
            Ok(output) => output,
            Err(error) => {
                let diagnostic = if display == OutputMode::Silent {
                    String::new()
                } else {
                    error.captured.diagnostic()
                };
                let message = format!("{error}\n{diagnostic}");
                return Err(if diagnostic.is_empty() {
                    error.into()
                } else {
                    anyhow::Error::new(error).context(message)
                });
            }
        };
        ensure!(
            output.status.success(),
            "Command exited: {}{}",
            output.status,
            if display == OutputMode::Silent {
                String::new()
            } else {
                format!("\n{}", output.captured.diagnostic())
            }
        );
        match display {
            OutputMode::Silent => (),
            OutputMode::Popup => {
                print!("{}", output.captured.diagnostic());
                std::io::stdout().flush()?;
            }
            OutputMode::Terminal => {
                std::io::stdout().write_all(&output.captured.stdout)?;
                std::io::stdout().flush()?;
                eprint!("{}", command::display_output(&output.captured.stderr));
                if output.captured.stderr_truncated {
                    eprintln!("\n[output truncated]");
                }
            }
        }
    }
    Ok(format!("{} {id}: OK", core.id()))
}

pub fn execute_current(id: &str) -> Result<String> {
    let core = CONFIG.core_type();
    let config = scripts::config::load(&config::config_dir_path())?;
    let cancel = Arc::new(AtomicBool::new(false));
    let result = config.execute(core, ActionRequest::Run(id.into()), &cancel, |spec| {
        run_cli_spec(core, id, spec, &cancel)
    })?;
    present_cli_result(core, id, result)
}

pub fn reload_singbox_cli() -> Result<bool> {
    let loaded = scripts::config::load(&config::config_dir_path());
    let cancel = Arc::new(AtomicBool::new(false));
    let outcome = reload_singbox_if_running(
        loaded
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error:#}")),
        &cancel,
        |config, request| {
            let id = request.id().to_owned();
            config.execute(CoreType::Singbox, request, &cancel, |spec| {
                run_cli_spec(CoreType::Singbox, &id, spec, &cancel)
            })
        },
        singbox_api_running,
    )?;
    match outcome {
        SingboxReloadOutcome::Saved => Ok(false),
        SingboxReloadOutcome::Reloaded(result) => {
            present_cli_result(CoreType::Singbox, "reload_core", result)
                .context("Config saved, but singbox reload_core failed")?;
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{CapturedOutput, CommandErrorKind};
    use crate::scripts::StatusReport;

    fn load_script_config(json: &str) -> ScriptConfig {
        let dir = std::env::temp_dir().join(format!(
            "clashtui-svc-test-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        std::fs::write(dir.join(scripts::config::FILE_NAME), json).unwrap();
        let config = scripts::config::load(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        config
    }

    fn ok_completed() -> ActionResult {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;
        ActionResult::Completed {
            display: OutputMode::Silent,
            process: Ok(ProcessOutput {
                status: std::process::ExitStatus::from_raw(0),
                captured: CapturedOutput::default(),
            }),
        }
    }

    fn status_report(state: ServiceState) -> ActionResult {
        ActionResult::Status(StatusReport {
            state,
            diagnostic: None,
        })
    }

    #[test]
    fn reload_runs_reload_core_when_active() {
        let config = load_script_config(
            r#"{"root":".","actions":[
                {"id":"reload_core","cores":["singbox"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);
        let mut called = Vec::new();
        let outcome = reload_singbox_if_running(
            Ok(&config),
            &cancel,
            |_, request| {
                called.push(request.id().to_owned());
                Ok(match request {
                    ActionRequest::Status => status_report(ServiceState::Active),
                    ActionRequest::Run(id) if id == "reload_core" => ok_completed(),
                    _ => panic!("unexpected request"),
                })
            },
            || panic!("api probe should not run when status_core is Active"),
        )
        .unwrap();
        assert!(matches!(outcome, SingboxReloadOutcome::Reloaded(_)));
        assert_eq!(called, ["status_core", "reload_core"]);
    }

    #[test]
    fn reload_skips_service_action_when_inactive_or_missing() {
        let config = load_script_config(
            r#"{"root":".","actions":[
                {"id":"reload_core","cores":["singbox"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);
        for state in [ServiceState::Inactive, ServiceState::Missing] {
            let outcome = reload_singbox_if_running(
                Ok(&config),
                &cancel,
                |_, request| match request {
                    ActionRequest::Status => Ok(status_report(state)),
                    _ => panic!("must not reload when service is {state:?}"),
                },
                || panic!("must not probe API when status_core reported {state:?}"),
            )
            .unwrap();
            assert!(matches!(outcome, SingboxReloadOutcome::Saved));
        }
    }

    #[test]
    fn reload_handles_unsupported_status_errors_and_missing_scripts() {
        let config = load_script_config(
            r#"{"root":".","actions":[
                {"id":"reload_core","cores":["singbox"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);

        let outcome = reload_singbox_if_running(
            Ok(&config),
            &cancel,
            |_, request| match request {
                ActionRequest::Status => Ok(status_report(ServiceState::Unsupported)),
                _ => panic!("must not reload when API is not running"),
            },
            || false,
        )
        .unwrap();
        assert!(matches!(outcome, SingboxReloadOutcome::Saved));

        let outcome = reload_singbox_if_running(
            Ok(&config),
            &cancel,
            |_, request| match request {
                ActionRequest::Status => Ok(status_report(ServiceState::Unsupported)),
                ActionRequest::Run(id) if id == "reload_core" => Ok(ok_completed()),
                _ => panic!("unexpected request"),
            },
            || true,
        )
        .unwrap();
        assert!(matches!(outcome, SingboxReloadOutcome::Reloaded(_)));

        assert!(
            reload_singbox_if_running(
                Ok(&config),
                &cancel,
                |_, request| match request {
                    ActionRequest::Status => bail!("systemctl unavailable"),
                    _ => panic!("must not reload after status error"),
                },
                || panic!("must not probe API after status error"),
            )
            .is_err()
        );

        let outcome = reload_singbox_if_running(
            Err(anyhow::anyhow!("missing scripts.json")),
            &cancel,
            |_, _| panic!(),
            || false,
        )
        .unwrap();
        assert!(matches!(outcome, SingboxReloadOutcome::Saved));
        assert!(
            reload_singbox_if_running(
                Err(anyhow::anyhow!("missing scripts.json")),
                &cancel,
                |_, _| panic!(),
                || true,
            )
            .is_err()
        );
    }

    #[test]
    fn reload_respects_cancellation_before_action() {
        let config = load_script_config(
            r#"{"root":".","actions":[
                {"id":"reload_core","cores":["singbox"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);
        let error = reload_singbox_if_running(
            Ok(&config),
            &cancel,
            |_, request| match request {
                ActionRequest::Status => {
                    cancel.store(true, Ordering::Release);
                    Ok(status_report(ServiceState::Active))
                }
                _ => panic!("cancelled reload must not execute action"),
            },
            || false,
        )
        .err()
        .unwrap();
        assert_eq!(
            error.downcast_ref::<CommandError>().unwrap().kind,
            CommandErrorKind::Cancelled
        );
    }
}
