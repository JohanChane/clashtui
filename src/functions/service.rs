//! Service script helpers shared between synchronous CLI commands and TUI jobs.
use crate::{
    command::{self, CommandError, CommandResult, CommandSpec, ProcessOutput},
    config::{self, CONFIG, CoreType},
    scripts::{
        self, ActionRequest, ActionResult, ExecPhase, OutputMode, ScriptConfig, ScriptEnv,
        ServiceState, StatusReport,
    },
};
use anyhow::{Context, Result, bail, ensure};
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
    execute_script_in(
        config,
        core,
        CONFIG.cfg_file.section(core),
        request,
        cancel,
        run,
    )
}

pub fn execute_script_in(
    config: &ScriptConfig,
    core: CoreType,
    section: &crate::config::CoreSection,
    request: ActionRequest,
    cancel: &AtomicBool,
    run: impl FnMut(ExecPhase, CommandSpec) -> CommandResult<ProcessOutput>,
) -> Result<ActionResult> {
    let env = ScriptEnv {
        core,
        section,
        stdin_is_terminal: std::io::stdin().is_terminal(),
    };
    config.execute(env, request, cancel, || resolve_core_proxy_port(core), run)
}

/// Run a script command with uniform CLI/TUI interactive banners and exit status notices.
pub fn run_with_banners(
    core: CoreType,
    id: &str,
    phase: ExecPhase,
    spec: CommandSpec,
    cancel: &AtomicBool,
) -> CommandResult<ProcessOutput> {
    match phase {
        ExecPhase::Background => command::run(spec, cancel),
        ExecPhase::Interactive { escalated } => {
            println!("{}: {id}", core.id());
            let _ = std::io::stdout().flush();
            let result = command::run(spec, cancel);
            if let Ok(output) = &result
                && (!escalated || !output.status.success())
            {
                println!("Command exited: {}", output.status);
                let _ = std::io::stdout().flush();
            }
            result
        }
    }
}

/// Resolve the active or configured HTTP proxy address (`http://host:port`) for `core`.
///
/// Prefers live `/configs` (`mixed-port`, then `port`) when `core`'s API is running and
/// confirmed to serve `core`; otherwise falls back to sing-box runtime `inbounds` or
/// `cfg.proxy_addr(core)`.
pub fn resolve_proxy_addr(cfg: &config::Config, core: CoreType) -> Result<String> {
    resolve_proxy_endpoint_for(cfg, core).map(|(addr, _)| addr)
}

/// Resolve the active or configured HTTP proxy port for `core`.
pub fn resolve_core_proxy_port(core: CoreType) -> Result<u16> {
    resolve_proxy_endpoint_for(&CONFIG, core).map(|(_, port)| port)
}

fn resolve_proxy_endpoint_for(cfg: &config::Config, core: CoreType) -> Result<(String, u16)> {
    let paths = &cfg.cfg_file.section(core).core;
    let singbox_config = (core == CoreType::Singbox && !paths.config_path.is_empty())
        .then(|| resolve_config_path(cfg.root(), &paths.config_path));
    resolve_proxy_endpoint_with(
        core,
        || {
            let matches = matches!(
                crate::functions::restful::core_detect::probe_from(
                    cfg.controller(core),
                    cfg.secret(core),
                    cfg.http_timeout(),
                ),
                Ok((running, _)) if running == core
            );
            if !matches {
                return None;
            }
            crate::functions::restful::config::fetch_from(cfg.controller(core), cfg.secret(core))
                .ok()
        },
        singbox_config.as_deref(),
        cfg.proxy_addr(core),
    )
}

fn resolve_proxy_endpoint_with(
    core: CoreType,
    fetch_live_config: impl FnOnce() -> Option<serde_json::Value>,
    singbox_config_path: Option<&Path>,
    configured_proxy_addr: Option<&str>,
) -> Result<(String, u16)> {
    if let Some(response) = fetch_live_config()
        && let Ok(port) = select_proxy_port(
            valid_port(response.get("mixed-port")),
            valid_port(response.get("port")),
        )
    {
        return Ok((format!("http://127.0.0.1:{port}"), port));
    }

    if core == CoreType::Singbox
        && let Some(path) = singbox_config_path.filter(|p| !p.as_os_str().is_empty())
        && let Ok(inbounds) = crate::config::singbox::load_inbounds(path)
        && let Some(addr) = crate::config::singbox::proxy_addr(&inbounds)
        && let Some(port) = crate::config::singbox::proxy_port(&inbounds)
    {
        return Ok((addr, port));
    }

    if let Some(addr) = configured_proxy_addr
        && let Some(port) = parse_addr_port(addr)
    {
        return Ok((addr.to_owned(), port));
    }

    bail!("No proxy port configured or running for {core}")
}

fn parse_addr_port(addr: &str) -> Option<u16> {
    addr.rsplit_once(':')?
        .1
        .parse::<u16>()
        .ok()
        .filter(|&port| port != 0)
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

pub fn core_api_running(core: CoreType) -> bool {
    matches!(
        crate::functions::restful::core_detect::probe_core(core),
        Ok((running, _)) if running == core
    )
}

pub fn reload_mihomo_api(out_path: &Path) -> Result<()> {
    crate::functions::restful::config::reload(out_path.display().to_string()).map(|_| ())
}

/// Stop `src`, confirm via `status_core` that it is `Inactive` or `Missing`, and persist switch.
pub fn switch_core(
    src: CoreType,
    cancel: &AtomicBool,
    mut execute: impl FnMut(ActionRequest) -> Result<ActionResult>,
    persist: impl FnOnce() -> Result<()>,
) -> Result<()> {
    // Always stop: status protocols may report transitional states as inactive.
    let stopped = execute(ActionRequest::Run(scripts::id::STOP_CORE.into()))
        .context("Failed to stop source core")?;
    let ActionResult::Completed { display, process } = stopped else {
        bail!("Invalid stop_core result");
    };
    scripts::check_process_output(display, process).context("Failed to stop source core")?;
    let report = execute(ActionRequest::Status)
        .context("Failed to verify source core stopped")?
        .into_status()?;
    report.log_diagnostic(src);
    ensure!(
        matches!(report.state, ServiceState::Inactive | ServiceState::Missing),
        "Source core is not confirmed stopped: {}",
        report.state.as_str()
    );
    if cancel.load(Ordering::Acquire) {
        return Err(CommandError::cancelled().into());
    }
    persist().context("Failed to save destination core")
}

/// Switch cores when `scripts.json` is unavailable: only succeeds when the source core API is not
/// running, so users can still switch away from a broken scripts configuration.
pub fn switch_core_without_scripts(
    src: CoreType,
    script_error: &str,
    cancel: &AtomicBool,
    api_running: impl FnOnce(CoreType) -> bool,
    persist: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(CommandError::cancelled().into());
    }
    ensure!(
        !api_running(src),
        "Cannot stop running {src} service because scripts.json failed to load: {script_error}"
    );
    if cancel.load(Ordering::Acquire) {
        return Err(CommandError::cancelled().into());
    }
    persist().context("Failed to save destination core")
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
    scripts_config: std::result::Result<&ScriptConfig, &str>,
    out_path: &Path,
    cancel: &AtomicBool,
    execute: impl FnMut(&ScriptConfig, ActionRequest) -> Result<ActionResult>,
) -> Result<CoreReloadOutcome> {
    reload_core_if_running_with(
        core,
        scripts_config,
        cancel,
        execute,
        core_api_running,
        || reload_mihomo_api(out_path),
    )
}

fn reload_core_if_running_with(
    core: CoreType,
    scripts_config: std::result::Result<&ScriptConfig, &str>,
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
                    bail!("Config saved, but cannot reload running {core}: {script_error}");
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
    run_with_banners(core, id, phase, spec, cancel)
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

pub fn status_current() -> Result<StatusReport> {
    let core = CONFIG.current_core();
    let config = scripts::config::load(config::root())?;
    let cancel = Arc::new(AtomicBool::new(false));
    let report = execute_script(
        &config,
        core,
        ActionRequest::Status,
        &cancel,
        |mode, spec| run_cli_spec(core, scripts::id::STATUS_CORE, mode, spec, &cancel),
    )?
    .into_status()?;
    report.log_diagnostic(core);
    Ok(report)
}

pub(crate) fn reload_core_cli(
    cfg: &config::Config,
    core: CoreType,
    out_path: &Path,
) -> Result<bool> {
    let loaded = scripts::config::load(cfg.root()).map_err(|error| format!("{error:#}"));
    let cancel = Arc::new(AtomicBool::new(false));
    let outcome = reload_core_if_running_with(
        core,
        loaded.as_ref().map_err(String::as_str),
        &cancel,
        |script_cfg, request| {
            let id = request.id().to_owned();
            let env = ScriptEnv {
                core,
                section: cfg.cfg_file.section(core),
                stdin_is_terminal: std::io::stdin().is_terminal(),
            };
            script_cfg.execute(
                env,
                request,
                &cancel,
                || resolve_proxy_endpoint_for(cfg, core).map(|(_, port)| port),
                |mode, spec| run_cli_spec(core, &id, mode, spec, &cancel),
            )
        },
        |target| {
            matches!(
                crate::functions::restful::core_detect::probe_from(
                    cfg.controller(target),
                    cfg.secret(target),
                    cfg.http_timeout(),
                ),
                Ok((running, _)) if running == target
            )
        },
        || {
            crate::functions::restful::config::reload_to(
                cfg.controller(core),
                cfg.secret(core),
                cfg.http_timeout(),
                out_path.display().to_string(),
            )
            .map(|_| ())
        },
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

    fn stop_result(success: bool) -> ActionResult {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;
        ActionResult::Completed {
            display: OutputMode::Popup,
            process: Ok(ProcessOutput {
                status: std::process::ExitStatus::from_raw(if success { 0 } else { 256 }),
                captured: CapturedOutput::default(),
            }),
        }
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
    fn resolve_proxy_endpoint_prefers_live_then_inbounds_then_configured_addr() {
        let dir = std::env::temp_dir().join(format!("clashtui-var-port-{}", fastrand::u32(..)));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("config.json");
        std::fs::write(
            &cfg,
            r#"{"inbounds":[{"type":"tun","address":["172.18.0.1/30"]},{"type":"mixed","listen":"127.0.0.1","listen_port":2080}]}"#,
        )
        .unwrap();

        // Live API with port wins over config/inbounds
        let live_port = Some(serde_json::json!({"port": 7891, "mixed-port": 7890}));
        assert_eq!(
            resolve_proxy_endpoint_with(
                CoreType::Singbox,
                || live_port.clone(),
                Some(&cfg),
                Some("http://127.0.0.1:9999"),
            )
            .unwrap(),
            ("http://127.0.0.1:7890".to_owned(), 7890)
        );

        // Zero live API ports fall back to sing-box inbounds
        let zero_api = Some(serde_json::json!({"port": 0, "mixed-port": 0}));
        assert_eq!(
            resolve_proxy_endpoint_with(
                CoreType::Singbox,
                || zero_api.clone(),
                Some(&cfg),
                Some("http://127.0.0.1:9999"),
            )
            .unwrap(),
            ("http://127.0.0.1:2080".to_owned(), 2080)
        );

        // Offline mihomo falls back to CONFIG.proxy_addr
        assert_eq!(
            resolve_proxy_endpoint_with(
                CoreType::Mihomo,
                || None,
                None,
                Some("http://127.0.0.1:7890"),
            )
            .unwrap(),
            ("http://127.0.0.1:7890".to_owned(), 7890)
        );

        // Offline mihomo with no configured port fails
        assert!(resolve_proxy_endpoint_with(CoreType::Mihomo, || None, None, None).is_err());

        // HTTP inbound fallback for sing-box
        std::fs::write(
            &cfg,
            r#"{"inbounds":[{"type":"http","listen":"127.0.0.1","listen_port":8080}]}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_proxy_endpoint_with(CoreType::Singbox, || zero_api.clone(), Some(&cfg), None)
                .unwrap(),
            ("http://127.0.0.1:8080".to_owned(), 8080)
        );

        // Socks-only inbound without configured fallback fails
        std::fs::write(
            &cfg,
            r#"{"inbounds":[{"type":"socks","listen":"127.0.0.1","listen_port":1080}]}"#,
        )
        .unwrap();
        assert!(
            resolve_proxy_endpoint_with(CoreType::Singbox, || zero_api.clone(), Some(&cfg), None)
                .is_err()
        );
        assert!(
            resolve_proxy_endpoint_with(CoreType::Singbox, || zero_api.clone(), None, None)
                .is_err()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn switch_core_stops_then_verifies_then_persists() {
        for state in [ServiceState::Inactive, ServiceState::Missing] {
            let calls = std::cell::RefCell::new(Vec::new());
            switch_core(
                CoreType::Mihomo,
                &AtomicBool::new(false),
                |request| {
                    calls.borrow_mut().push(request.id().to_owned());
                    Ok(match request {
                        ActionRequest::Run(id) if id == "stop_core" => stop_result(true),
                        ActionRequest::Status => status_report(state),
                        _ => panic!("unexpected request"),
                    })
                },
                || {
                    calls.borrow_mut().push("persist".into());
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(*calls.borrow(), ["stop_core", "status_core", "persist"]);
        }
    }

    #[test]
    fn switch_core_failures_and_cancellation_never_persist() {
        let scenarios = [
            vec![Err(anyhow::anyhow!("stop unavailable"))],
            vec![Ok(stop_result(false))],
            vec![Ok(ActionResult::Completed {
                display: OutputMode::Popup,
                process: Err(CommandError::cancelled()),
            })],
            vec![Ok(stop_result(true)), Err(anyhow::anyhow!("status failed"))],
            vec![
                Ok(stop_result(true)),
                Ok(status_report(ServiceState::Active)),
            ],
            vec![
                Ok(stop_result(true)),
                Ok(status_report(ServiceState::Unsupported)),
            ],
        ];
        for results in scenarios {
            let mut results = results.into_iter();
            assert!(
                switch_core(
                    CoreType::Mihomo,
                    &AtomicBool::new(false),
                    |_| results.next().unwrap(),
                    || panic!("must not persist")
                )
                .is_err()
            );
            assert!(results.next().is_none());
        }
        let cancel = AtomicBool::new(false);
        assert!(
            switch_core(
                CoreType::Mihomo,
                &cancel,
                |request| {
                    Ok(if matches!(request, ActionRequest::Status) {
                        cancel.store(true, Ordering::Release);
                        status_report(ServiceState::Inactive)
                    } else {
                        stop_result(true)
                    })
                },
                || panic!("must not persist after cancellation")
            )
            .is_err()
        );
    }

    #[test]
    fn switch_core_reports_persistence_failure() {
        let error = switch_core(
            CoreType::Mihomo,
            &AtomicBool::new(false),
            |request| {
                Ok(if matches!(request, ActionRequest::Status) {
                    status_report(ServiceState::Inactive)
                } else {
                    stop_result(true)
                })
            },
            || bail!("disk full"),
        )
        .unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "Failed to save destination core: disk full"
        );
    }

    #[test]
    fn switch_core_without_scripts_persists_only_when_source_api_is_offline() {
        let cancel = AtomicBool::new(false);
        let err = switch_core_without_scripts(
            CoreType::Mihomo,
            "invalid json",
            &cancel,
            |_| true,
            || panic!("must not persist while source API is running"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("invalid json"));

        let mut persisted = false;
        switch_core_without_scripts(
            CoreType::Mihomo,
            "invalid json",
            &cancel,
            |_| false,
            || {
                persisted = true;
                Ok(())
            },
        )
        .unwrap();
        assert!(persisted);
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
        let outcome = reload_core_if_running_with(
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
        let outcome = reload_core_if_running_with(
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
        let error = reload_core_if_running_with(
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
                let outcome = reload_core_if_running_with(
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
        let outcome = reload_core_if_running_with(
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

        let outcome = reload_core_if_running_with(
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

        let outcome = reload_core_if_running_with(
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
            reload_core_if_running_with(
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
            let outcome = reload_core_if_running_with(
                core,
                Err("missing scripts.json"),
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
        let outcome = reload_core_if_running_with(
            CoreType::Mihomo,
            Err("missing scripts.json"),
            &cancel,
            |_, _| panic!(),
            |_| true,
            || Ok(()),
        )
        .unwrap();
        assert!(matches!(outcome, CoreReloadOutcome::ReloadedApi));
        assert!(
            reload_core_if_running_with(
                CoreType::Singbox,
                Err("missing scripts.json"),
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
        let error = reload_core_if_running_with(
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
        let error = reload_core_if_running_with(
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
