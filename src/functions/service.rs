//! Service script helpers shared between synchronous CLI commands and TUI jobs.
use crate::{
    command::{self, CommandError, CommandResult, CommandSpec, ProcessOutput, ProcessOutputMode},
    config::{self, CONFIG, CoreType},
    scripts::{self, ActionRequest, ActionResult, OutputMode, ScriptConfig, ServiceState},
};
use anyhow::{Context, Result, bail};
use std::{
    io::Write,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug)]
pub enum CoreReloadOutcome {
    /// Service is not running; config stays saved on disk without starting it.
    Saved,
    /// Running Mihomo reloaded its config over the Clash HTTP API.
    ReloadedApi,
    /// Running sing-box executed the `reload_core` script action.
    ReloadedScript(ActionResult),
}

pub fn core_api_running(core: CoreType) -> bool {
    matches!(
        crate::functions::restful::core_detect::probe(),
        Ok((running, _)) if running == core
    )
}

pub fn reload_mihomo_api(out_path: &Path) -> Result<()> {
    crate::functions::restful::config::reload(out_path.display().to_string())
        .map(|_| ())
        .map_err(|e| anyhow::anyhow!("{e}"))
}

pub fn reload_core_if_running(
    core: CoreType,
    scripts_config: Result<&ScriptConfig>,
    cancel: &AtomicBool,
    mut execute: impl FnMut(&ScriptConfig, ActionRequest) -> Result<ActionResult>,
    mut api_running: impl FnMut(CoreType) -> bool,
    mut reload_api: impl FnMut() -> Result<()>,
) -> Result<CoreReloadOutcome> {
    if cancel.load(Ordering::Acquire) {
        return Err(CommandError::cancelled().into());
    }
    let active = match &scripts_config {
        Ok(config) => {
            let ActionResult::Status(report) = execute(config, ActionRequest::Status)
                .with_context(|| {
                    format!("Config saved, but failed to check {core} service status")
                })?
            else {
                bail!("Invalid status_core result");
            };
            if let Some(diagnostic) = &report.diagnostic {
                log::warn!("{core}: status_core: {diagnostic}");
            }
            match report.state {
                ServiceState::Active => true,
                ServiceState::Inactive | ServiceState::Missing => false,
                ServiceState::Unsupported => api_running(core),
            }
        }
        Err(script_error) => {
            if !api_running(core) {
                return Ok(CoreReloadOutcome::Saved);
            }
            if core == CoreType::Singbox {
                bail!("Config saved, but cannot reload running {core}: {script_error:#}");
            }
            true
        }
    };

    if cancel.load(Ordering::Acquire) {
        return Err(CommandError::cancelled().into());
    }
    if !active {
        return Ok(CoreReloadOutcome::Saved);
    }

    match core {
        CoreType::Mihomo => {
            reload_api()
                .with_context(|| format!("Config saved, but cannot reload running {core}"))?;
            Ok(CoreReloadOutcome::ReloadedApi)
        }
        CoreType::Singbox => {
            let config = scripts_config.expect("sing-box active requires scripts_config");
            let result = execute(config, ActionRequest::Run("reload_core".into()))
                .with_context(|| format!("Config saved, but cannot reload running {core}"))?;
            Ok(CoreReloadOutcome::ReloadedScript(result))
        }
    }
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
        let output = scripts::check_process_output(display, &process)?;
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

pub fn reload_core_cli(core: CoreType, out_path: &Path) -> Result<bool> {
    let loaded = scripts::config::load(&config::config_dir_path());
    let cancel = Arc::new(AtomicBool::new(false));
    let outcome = reload_core_if_running(
        core,
        loaded
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error:#}")),
        &cancel,
        |config, request| {
            let id = request.id().to_owned();
            config.execute(core, request, &cancel, |spec| {
                run_cli_spec(core, &id, spec, &cancel)
            })
        },
        core_api_running,
        || reload_mihomo_api(out_path),
    )?;
    match outcome {
        CoreReloadOutcome::Saved => Ok(false),
        CoreReloadOutcome::ReloadedApi => Ok(true),
        CoreReloadOutcome::ReloadedScript(result) => {
            present_cli_result(core, "reload_core", result)
                .with_context(|| format!("Config saved, but {} reload_core failed", core.id()))?;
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
    fn reload_dispatches_per_core_when_active() {
        let config = load_script_config(
            r#"{"root":".","actions":[
                {"id":"reload_core","cores":["singbox"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);

        let mut called = Vec::new();
        let outcome = reload_core_if_running(
            CoreType::Singbox,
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
            |_| panic!("api probe should not run when status_core is Active"),
            || panic!("sing-box must not reload over API"),
        )
        .unwrap();
        assert!(matches!(outcome, CoreReloadOutcome::ReloadedScript(_)));
        assert_eq!(called, ["status_core", "reload_core"]);

        let mut api_reloaded = false;
        let outcome = reload_core_if_running(
            CoreType::Mihomo,
            Ok(&config),
            &cancel,
            |_, request| match request {
                ActionRequest::Status => Ok(status_report(ServiceState::Active)),
                _ => panic!("mihomo must not run reload_core script"),
            },
            |_| panic!("api probe should not run when status_core is Active"),
            || {
                api_reloaded = true;
                Ok(())
            },
        )
        .unwrap();
        assert!(matches!(outcome, CoreReloadOutcome::ReloadedApi));
        assert!(api_reloaded);
    }

    #[test]
    fn reload_skips_when_inactive_or_missing_for_both_cores() {
        let config = load_script_config(
            r#"{"root":".","actions":[
                {"id":"reload_core","cores":["singbox"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);
        for core in CoreType::ALL {
            for state in [ServiceState::Inactive, ServiceState::Missing] {
                let outcome = reload_core_if_running(
                    core,
                    Ok(&config),
                    &cancel,
                    |_, request| match request {
                        ActionRequest::Status => Ok(status_report(state)),
                        _ => panic!("must not reload when service is {state:?}"),
                    },
                    |_| panic!("must not probe API when status_core reported {state:?}"),
                    || panic!("must not reload API when service is {state:?}"),
                )
                .unwrap();
                assert!(matches!(outcome, CoreReloadOutcome::Saved));
            }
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

        let outcome = reload_core_if_running(
            CoreType::Singbox,
            Ok(&config),
            &cancel,
            |_, request| match request {
                ActionRequest::Status => Ok(status_report(ServiceState::Unsupported)),
                _ => panic!("must not reload when API is not running"),
            },
            |_| false,
            || panic!(),
        )
        .unwrap();
        assert!(matches!(outcome, CoreReloadOutcome::Saved));

        let outcome = reload_core_if_running(
            CoreType::Singbox,
            Ok(&config),
            &cancel,
            |_, request| match request {
                ActionRequest::Status => Ok(status_report(ServiceState::Unsupported)),
                ActionRequest::Run(id) if id == "reload_core" => Ok(ok_completed()),
                _ => panic!("unexpected request"),
            },
            |_| true,
            || panic!(),
        )
        .unwrap();
        assert!(matches!(outcome, CoreReloadOutcome::ReloadedScript(_)));

        assert!(
            reload_core_if_running(
                CoreType::Singbox,
                Ok(&config),
                &cancel,
                |_, request| match request {
                    ActionRequest::Status => bail!("systemctl unavailable"),
                    _ => panic!("must not reload after status error"),
                },
                |_| panic!("must not probe API after status error"),
                || panic!(),
            )
            .is_err()
        );

        for core in CoreType::ALL {
            let outcome = reload_core_if_running(
                core,
                Err(anyhow::anyhow!("missing scripts.json")),
                &cancel,
                |_, _| panic!(),
                |_| false,
                || panic!(),
            )
            .unwrap();
            assert!(matches!(outcome, CoreReloadOutcome::Saved));
        }

        // Running Mihomo can still reload over HTTP API without scripts.json; running sing-box cannot.
        let outcome = reload_core_if_running(
            CoreType::Mihomo,
            Err(anyhow::anyhow!("missing scripts.json")),
            &cancel,
            |_, _| panic!(),
            |_| true,
            || Ok(()),
        )
        .unwrap();
        assert!(matches!(outcome, CoreReloadOutcome::ReloadedApi));
        assert!(
            reload_core_if_running(
                CoreType::Singbox,
                Err(anyhow::anyhow!("missing scripts.json")),
                &cancel,
                |_, _| panic!(),
                |_| true,
                || panic!(),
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
        let error = reload_core_if_running(
            CoreType::Singbox,
            Ok(&config),
            &cancel,
            |_, request| match request {
                ActionRequest::Status => {
                    cancel.store(true, Ordering::Release);
                    Ok(status_report(ServiceState::Active))
                }
                _ => panic!("cancelled reload must not execute action"),
            },
            |_| false,
            || panic!(),
        )
        .err()
        .unwrap();
        assert_eq!(
            error.downcast_ref::<CommandError>().unwrap().kind,
            CommandErrorKind::Cancelled
        );
    }
}
