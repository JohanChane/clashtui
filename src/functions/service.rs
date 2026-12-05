//! Service script helpers shared between synchronous CLI commands and TUI jobs.
use crate::{
    command::{self, CommandError, CommandResult, CommandSpec, ProcessOutput},
    config::{self, CONFIG, CoreType},
    scripts::{
        self, ActionRequest, ActionResult, ExecPhase, OutputMode, ScriptConfig, ScriptEnv,
        ServiceState,
    },
};
use anyhow::{Context, Result, bail};
use std::{
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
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

pub fn execute_script(
    config: &ScriptConfig,
    core: CoreType,
    request: ActionRequest,
    cancel: &AtomicBool,
    run: impl FnMut(ExecPhase, CommandSpec) -> CommandResult<ProcessOutput>,
) -> Result<ActionResult> {
    let env = ScriptEnv {
        core,
        section: CONFIG.cfg_file.section(core),
        stdin_is_terminal: std::io::stdin().is_terminal(),
    };
    config.execute(env, request, cancel, || resolve_core_proxy_port(core), run)
}

pub fn resolve_core_proxy_port(core: CoreType) -> Result<u16> {
    let controller = CONFIG.controller(core);
    let secret = CONFIG.secret(core);
    let response = crate::functions::restful::config::fetch_from(controller, secret)
        .context("Cannot query target core proxy port")?;
    let paths = &CONFIG.cfg_file.section(core).core;
    let singbox_config = (core == CoreType::Singbox && !paths.config_path.is_empty())
        .then(|| resolve_config_path(config::root(), &paths.config_path));
    resolve_proxy_port_from_response(core, &response, singbox_config.as_deref())
}

fn resolve_config_path(config_root: &Path, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        config_root.join(path)
    }
}

fn valid_port(value: Option<&serde_json::Value>) -> Option<u16> {
    value?.as_u64()?.try_into().ok().filter(|port| *port != 0)
}

fn select_proxy_port(mixed_port: Option<u16>, port: Option<u16>) -> Result<u16> {
    mixed_port
        .filter(|v| *v != 0)
        .or(port.filter(|v| *v != 0))
        .context("Target core has no valid mixed-port or port")
}

fn resolve_proxy_port_from_response(
    core: CoreType,
    response: &serde_json::Value,
    singbox_config_path: Option<&Path>,
) -> Result<u16> {
    if let Ok(port) = select_proxy_port(
        valid_port(response.get("mixed-port")),
        valid_port(response.get("port")),
    ) {
        return Ok(port);
    }
    if core == CoreType::Singbox {
        let path = singbox_config_path
            .filter(|p| !p.as_os_str().is_empty())
            .context(
                "Target sing-box core has no valid mixed-port or port, and core_config_path is empty",
            )?;
        let inbounds = crate::config::singbox::load_inbounds(path)
            .with_context(|| format!("Failed to read sing-box inbounds from {}", path.display()))?;
        return crate::config::singbox::proxy_port(&inbounds)
            .context("Target sing-box config has no valid mixed or http inbound listen_port");
    }
    bail!("Target core has no valid mixed-port or port")
}

pub fn core_api_running(core: CoreType) -> bool {
    matches!(
        crate::functions::restful::core_detect::probe_core(core),
        Ok((running, _)) if running == core
    )
}

pub fn reload_mihomo_api(out_path: &Path) -> Result<()> {
    crate::functions::restful::config::reload(out_path.display().to_string())
        .map(|_| ())
        .map_err(|e| anyhow::anyhow!("{e}"))
}

fn query_service_state(
    core: CoreType,
    config: &ScriptConfig,
    mut execute: impl FnMut(&ScriptConfig, ActionRequest) -> Result<ActionResult>,
) -> Result<ServiceState> {
    let report = execute(config, ActionRequest::Status)
        .with_context(|| format!("Config saved, but failed to check {core} service status"))?
        .into_status()?;
    report.log_diagnostic(core);
    Ok(report.state)
}

pub fn reload_core_if_running(
    core: CoreType,
    scripts_config: Result<&ScriptConfig>,
    cancel: &AtomicBool,
    mut execute: impl FnMut(&ScriptConfig, ActionRequest) -> Result<ActionResult>,
    mut api_running: impl FnMut(CoreType) -> bool,
    mut reload_api: impl FnMut() -> Result<()>,
) -> Result<CoreReloadOutcome> {
    let check_cancel = || -> Result<()> {
        if cancel.load(Ordering::Acquire) {
            Err(CommandError::cancelled().into())
        } else {
            Ok(())
        }
    };
    check_cancel()?;

    match core {
        CoreType::Mihomo => {
            let active = if api_running(core) {
                true
            } else if let Ok(config) = scripts_config {
                check_cancel()?;
                query_service_state(core, config, &mut execute)? == ServiceState::Active
            } else {
                false
            };
            check_cancel()?;
            if !active {
                return Ok(CoreReloadOutcome::Saved);
            }
            reload_api()
                .with_context(|| format!("Config saved, but cannot reload running {core}"))?;
            Ok(CoreReloadOutcome::ReloadedApi)
        }
        CoreType::Singbox => {
            let config = match scripts_config {
                Ok(config) => config,
                Err(script_error) => {
                    if !api_running(core) {
                        return Ok(CoreReloadOutcome::Saved);
                    }
                    bail!("Config saved, but cannot reload running {core}: {script_error:#}");
                }
            };
            let active = match query_service_state(core, config, &mut execute)? {
                ServiceState::Active => true,
                ServiceState::Inactive | ServiceState::Missing => false,
                ServiceState::Unsupported => api_running(core),
            };
            check_cancel()?;
            if !active {
                return Ok(CoreReloadOutcome::Saved);
            }
            let result = execute(config, ActionRequest::Run(scripts::id::RELOAD_CORE.into()))
                .with_context(|| format!("Config saved, but cannot reload running {core}"))?;
            Ok(CoreReloadOutcome::ReloadedScript(result))
        }
    }
}

fn run_cli_spec(
    core: CoreType,
    id: &str,
    phase: ExecPhase,
    spec: CommandSpec,
    cancel: &Arc<AtomicBool>,
) -> CommandResult<ProcessOutput> {
    let _signals = command::signal_scope(cancel.clone()).map_err(command::CommandError::io)?;
    let interactive = matches!(phase, ExecPhase::Interactive { .. });
    if interactive {
        println!("{}: {id}", core.id());
        let _ = std::io::stdout().flush();
    }
    let result = command::run(spec, cancel);
    if interactive && let Ok(output) = &result {
        println!("Command exited: {}", output.status);
    }
    result
}

fn present_cli_result(core: CoreType, id: &str, result: ActionResult) -> Result<String> {
    if let ActionResult::Completed { display, process } = result {
        let output = scripts::check_process_output(display, process)?;
        match display {
            OutputMode::Silent | OutputMode::ErrorOnly => (),
            OutputMode::Popup => {
                print!("{}", output.captured.diagnostic());
                std::io::stdout().flush()?;
            }
            OutputMode::RawStdout => {
                if !output.captured.stdout.is_empty() {
                    std::io::stdout().write_all(&output.captured.stdout)?;
                    std::io::stdout().flush()?;
                }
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
    let core = CONFIG.current_core();
    let config = scripts::config::load(config::root())?;
    let cancel = Arc::new(AtomicBool::new(false));
    let result = execute_script(
        &config,
        core,
        ActionRequest::Run(id.into()),
        &cancel,
        |mode, spec| run_cli_spec(core, id, mode, spec, &cancel),
    )?;
    present_cli_result(core, id, result)
}

pub fn reload_core_cli(core: CoreType, out_path: &Path) -> Result<bool> {
    let loaded = scripts::config::load(config::root());
    let cancel = Arc::new(AtomicBool::new(false));
    let outcome = reload_core_if_running(
        core,
        loaded
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error:#}")),
        &cancel,
        |config, request| {
            let id = request.id().to_owned();
            execute_script(config, core, request, &cancel, |mode, spec| {
                run_cli_spec(core, &id, mode, spec, &cancel)
            })
        },
        core_api_running,
        || reload_mihomo_api(out_path),
    )?;
    match outcome {
        CoreReloadOutcome::Saved => Ok(false),
        CoreReloadOutcome::ReloadedApi => Ok(true),
        CoreReloadOutcome::ReloadedScript(result) => {
            present_cli_result(core, scripts::id::RELOAD_CORE, result)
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
    fn port_fallback_and_validation() {
        assert_eq!(select_proxy_port(Some(0), Some(7890)).unwrap(), 7890);
        assert_eq!(select_proxy_port(Some(7891), Some(7890)).unwrap(), 7891);
        assert!(select_proxy_port(None, Some(0)).is_err());
        for value in [
            serde_json::json!(-1),
            serde_json::json!(65536),
            serde_json::json!("bad"),
        ] {
            assert!(valid_port(Some(&value)).is_none());
        }
    }

    #[test]
    fn singbox_proxy_port_falls_back_to_config_inbounds() {
        let dir = std::env::temp_dir().join(format!("clashtui-var-port-{}", fastrand::u32(..)));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("config.json");
        std::fs::write(
            &cfg,
            r#"{"inbounds":[{"type":"tun","address":["172.18.0.1/30"]},{"type":"mixed","listen":"127.0.0.1","listen_port":2080}]}"#,
        )
        .unwrap();

        let zero_api = serde_json::json!({"port": 0, "mixed-port": 0});
        assert_eq!(
            resolve_proxy_port_from_response(CoreType::Singbox, &zero_api, Some(&cfg)).unwrap(),
            2080
        );
        assert!(resolve_proxy_port_from_response(CoreType::Mihomo, &zero_api, Some(&cfg)).is_err());

        let api_with_port = serde_json::json!({"port": 0, "mixed-port": 7890});
        assert_eq!(
            resolve_proxy_port_from_response(CoreType::Singbox, &api_with_port, Some(&cfg))
                .unwrap(),
            7890
        );

        std::fs::write(
            &cfg,
            r#"{"inbounds":[{"type":"http","listen":"127.0.0.1","listen_port":8080}]}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_proxy_port_from_response(CoreType::Singbox, &zero_api, Some(&cfg)).unwrap(),
            8080
        );

        std::fs::write(
            &cfg,
            r#"{"inbounds":[{"type":"socks","listen":"127.0.0.1","listen_port":1080}]}"#,
        )
        .unwrap();
        assert!(
            resolve_proxy_port_from_response(CoreType::Singbox, &zero_api, Some(&cfg)).is_err()
        );
        assert!(resolve_proxy_port_from_response(CoreType::Singbox, &zero_api, None).is_err());

        let _ = std::fs::remove_dir_all(&dir);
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
                    ActionRequest::Run(id) if id == scripts::id::RELOAD_CORE => ok_completed(),
                    _ => panic!("unexpected request"),
                })
            },
            |_| panic!("api probe should not run when status_core is Active"),
            || panic!("sing-box must not reload over API"),
        )
        .unwrap();
        assert!(matches!(outcome, CoreReloadOutcome::ReloadedScript(_)));
        assert_eq!(called, [scripts::id::STATUS_CORE, scripts::id::RELOAD_CORE]);

        let mut api_reloaded = false;
        let outcome = reload_core_if_running(
            CoreType::Mihomo,
            Ok(&config),
            &cancel,
            |_, _| panic!("mihomo online fast path must not run status_core"),
            |core| {
                assert_eq!(core, CoreType::Mihomo);
                true
            },
            || {
                api_reloaded = true;
                Ok(())
            },
        )
        .unwrap();
        assert!(matches!(outcome, CoreReloadOutcome::ReloadedApi));
        assert!(api_reloaded);

        // When Mihomo API probe fails (offline or mismatched core) but service is active,
        // fall back to status_core and still report reload_api failure.
        let mut status_checked = false;
        let error = reload_core_if_running(
            CoreType::Mihomo,
            Ok(&config),
            &cancel,
            |_, request| match request {
                ActionRequest::Status => {
                    status_checked = true;
                    Ok(status_report(ServiceState::Active))
                }
                _ => panic!("mihomo must not run reload_core script"),
            },
            |_| false,
            || bail!("connection refused"),
        )
        .unwrap_err();
        assert!(status_checked);
        assert_eq!(
            format!("{error:#}"),
            "Config saved, but cannot reload running mihomo: connection refused"
        );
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
                let mut api_probes = 0;
                let outcome = reload_core_if_running(
                    core,
                    Ok(&config),
                    &cancel,
                    |_, request| match request {
                        ActionRequest::Status => Ok(status_report(state)),
                        _ => panic!("must not reload when service is {state:?}"),
                    },
                    |probed| {
                        assert_eq!(
                            probed,
                            CoreType::Mihomo,
                            "must not probe API for sing-box when status_core reported {state:?}"
                        );
                        api_probes += 1;
                        false
                    },
                    || panic!("must not reload API when service is {state:?}"),
                )
                .unwrap();
                assert!(matches!(outcome, CoreReloadOutcome::Saved));
                assert_eq!(api_probes, usize::from(core == CoreType::Mihomo));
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

        let mut mihomo_probes = 0;
        let outcome = reload_core_if_running(
            CoreType::Mihomo,
            Ok(&config),
            &cancel,
            |_, request| match request {
                ActionRequest::Status => Ok(status_report(ServiceState::Unsupported)),
                _ => panic!("must not reload when API is not running"),
            },
            |_| {
                mihomo_probes += 1;
                false
            },
            || panic!(),
        )
        .unwrap();
        assert!(matches!(outcome, CoreReloadOutcome::Saved));
        assert_eq!(mihomo_probes, 1);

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
                ActionRequest::Run(id) if id == scripts::id::RELOAD_CORE => Ok(ok_completed()),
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
            let mut probes = 0;
            let outcome = reload_core_if_running(
                core,
                Err(anyhow::anyhow!("missing scripts.json")),
                &cancel,
                |_, _| panic!(),
                |_| {
                    probes += 1;
                    false
                },
                || panic!(),
            )
            .unwrap();
            assert!(matches!(outcome, CoreReloadOutcome::Saved));
            assert_eq!(probes, 1);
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

        let cancel = AtomicBool::new(false);
        let error = reload_core_if_running(
            CoreType::Mihomo,
            Ok(&config),
            &cancel,
            |_, _| panic!("cancelled reload must not execute status_core"),
            |_| {
                cancel.store(true, Ordering::Release);
                true
            },
            || panic!("cancelled reload must not reload API"),
        )
        .err()
        .unwrap();
        assert_eq!(
            error.downcast_ref::<CommandError>().unwrap().kind,
            CommandErrorKind::Cancelled
        );
    }

    #[test]
    fn present_cli_result_handles_error_only_success_and_failure() {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;
        let status = |code: i32| {
            #[cfg(unix)]
            let raw = code << 8;
            #[cfg(windows)]
            let raw = code as u32;
            std::process::ExitStatus::from_raw(raw)
        };

        let ok = ActionResult::Completed {
            display: OutputMode::ErrorOnly,
            process: Ok(ProcessOutput {
                status: status(0),
                captured: CapturedOutput {
                    stdout: b"ok output".to_vec(),
                    stderr: b"ok warning".to_vec(),
                    ..Default::default()
                },
            }),
        };
        assert_eq!(
            present_cli_result(CoreType::Singbox, scripts::id::RELOAD_CORE, ok).unwrap(),
            "singbox reload_core: OK"
        );

        for display in [OutputMode::ErrorOnly, OutputMode::Silent] {
            let failed = ActionResult::Completed {
                display,
                process: Ok(ProcessOutput {
                    status: status(1),
                    captured: CapturedOutput {
                        stdout: b"out\x1b[31m".to_vec(),
                        stderr: b"service failed".to_vec(),
                        ..Default::default()
                    },
                }),
            };
            let text = present_cli_result(CoreType::Singbox, scripts::id::RESTART_CORE, failed)
                .unwrap_err()
                .to_string();
            assert!(!text.contains('\x1b'));
            assert_eq!(
                text.contains("service failed"),
                display != OutputMode::Silent
            );
            assert_eq!(text.contains("out"), display != OutputMode::Silent);
        }
    }
}
