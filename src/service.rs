//! Service script helpers shared between synchronous CLI commands and TUI jobs.
use crate::{
    api,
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

pub fn execute_in(
    cfg: &config::Config,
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
    config.execute(
        env,
        request,
        cancel,
        || api::resolve_core_proxy_port_in(cfg, core),
        run,
    )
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
    execute_in(&CONFIG, config, core, section, request, cancel, run)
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
            let _ = outln!("{core}: {id}");
            let result = command::run(spec, cancel);
            if let Ok(output) = &result
                && (!escalated || !output.status.success())
            {
                let _ = outln!("Command exited: {}", output.status);
            }
            result
        }
    }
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
    scripts_config: &ScriptConfig,
    out_path: &Path,
    cancel: &AtomicBool,
    execute: impl FnMut(&ScriptConfig, ActionRequest) -> Result<ActionResult>,
) -> Result<CoreReloadOutcome> {
    reload_core_if_running_in(&CONFIG, core, scripts_config, out_path, cancel, execute)
}

pub fn reload_core_if_running_in(
    cfg: &config::Config,
    core: CoreType,
    scripts_config: &ScriptConfig,
    out_path: &Path,
    cancel: &AtomicBool,
    execute: impl FnMut(&ScriptConfig, ActionRequest) -> Result<ActionResult>,
) -> Result<CoreReloadOutcome> {
    reload_core_if_running_with(
        core,
        scripts_config,
        cancel,
        execute,
        |target| api::core_api_running_in(cfg, target),
        || {
            let controller = cfg.controller(core);
            let secret = cfg.secret(core);
            api::config::reload_to(
                &controller,
                secret.as_deref(),
                cfg.http_timeout(),
                out_path.display().to_string(),
            )
        },
    )
}

fn reload_core_if_running_with(
    core: CoreType,
    config: &ScriptConfig,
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
            } else {
                check_cancel()?;
                query_service_state(core, config, &mut execute)? == ServiceState::Active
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
            let active = match query_service_state(core, config, &mut execute)? {
                ServiceState::Active => true,
                ServiceState::Inactive | ServiceState::Missing => false,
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
        let presented = scripts::forward_completed_output(display, process)?;
        if !presented.diagnostic.is_empty() {
            match presented.display {
                OutputMode::Show => {
                    crate::stdio::write_stdout(presented.diagnostic.as_bytes())?;
                }
                OutputMode::RawStdout => {
                    let mut err = std::io::stderr().lock();
                    let _ = err.write_all(presented.diagnostic.as_bytes());
                    let _ = err.flush();
                }
                OutputMode::Silent | OutputMode::ErrorOnly => (),
            }
        }
    }
    Ok(format!("{core} {id}: OK"))
}

pub fn execute_current(id: &str) -> Result<String> {
    let core = CONFIG.current_core();
    let config = scripts::config::load(CONFIG.root())?;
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
    let config = scripts::config::load(CONFIG.root())?;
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

#[derive(Debug, PartialEq, Eq)]
pub enum SelectionOutcome {
    Reloaded,
    Saved,
}

/// Select a profile (CLI path): validates merged config if core binary is configured, writes
/// atomically to `config_path` (offering targeted `sudo` group repair on `PermissionDenied`),
/// updates `clashtui.db`, and reloads only if the service is running.
pub fn select_profile(profile: config::database::Profile) -> Result<SelectionOutcome> {
    select_profile_with_override(profile, None)
}

pub fn select_profile_with_override(
    profile: config::database::Profile,
    no_pp_override: Option<bool>,
) -> Result<SelectionOutcome> {
    select_profile_in(&CONFIG, profile, no_pp_override)
}

pub(crate) fn select_profile_in(
    cfg: &config::Config,
    profile: config::database::Profile,
    no_pp_override: Option<bool>,
) -> Result<SelectionOutcome> {
    let cancel = AtomicBool::new(false);
    let (core, out_path) = match crate::profile::save_profile_selection_with(
        cfg,
        profile.clone(),
        false,
        no_pp_override,
        &cancel,
    ) {
        Ok(saved) => saved,
        Err(err) => {
            let config_dir = &cfg.cfg_file.section(profile.core).core.config_dir;
            let targets = crate::profile::core_write_targets_for_profile(cfg, &profile);
            crate::perms::try_repair_cli(config_dir, &targets, err)?;
            crate::profile::save_profile_selection_with(
                cfg,
                profile,
                false,
                no_pp_override,
                &cancel,
            )?
        }
    };
    let reloaded = reload_core_cli(cfg, core, &out_path)?;
    Ok(if reloaded {
        SelectionOutcome::Reloaded
    } else {
        SelectionOutcome::Saved
    })
}

pub(crate) fn reload_core_cli(
    cfg: &config::Config,
    core: CoreType,
    out_path: &Path,
) -> Result<bool> {
    let config = scripts::config::load(cfg.root())?;
    let cancel = Arc::new(AtomicBool::new(false));
    let section = cfg.cfg_file.section(core);
    let outcome = reload_core_if_running_in(
        cfg,
        core,
        &config,
        out_path,
        &cancel,
        |script_cfg, request| {
            let id = request.id().to_owned();
            execute_in(
                cfg,
                script_cfg,
                core,
                section,
                request,
                &cancel,
                |mode, spec| run_cli_spec(core, &id, mode, spec, &cancel),
            )
        },
    )?;
    match outcome {
        CoreReloadOutcome::Saved => Ok(false),
        CoreReloadOutcome::ReloadedApi => Ok(true),
        CoreReloadOutcome::ReloadedScript(result) => {
            present_cli_result(core, scripts::id::RELOAD_CORE, result)
                .with_context(|| format!("Config saved, but {core} reload_core failed"))?;
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{CapturedOutput, CommandErrorKind};
    use crate::test_support::{TempDir, exit_status};

    fn load_script_config(json: &str) -> ScriptConfig {
        let dir = TempDir::new("clashtui-srv-cfg");
        scripts::config::parse(&dir, json).unwrap()
    }

    fn stop_result(success: bool) -> ActionResult {
        ActionResult::Completed {
            display: OutputMode::Show,
            process: Ok(ProcessOutput {
                status: exit_status(if success { 0 } else { 1 }),
                captured: CapturedOutput::default(),
            }),
        }
    }

    fn ok_completed() -> ActionResult {
        ActionResult::Completed {
            display: OutputMode::Silent,
            process: Ok(ProcessOutput {
                status: exit_status(0),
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
                display: OutputMode::Show,
                process: Err(CommandError::cancelled()),
            })],
            vec![Ok(stop_result(true)), Err(anyhow::anyhow!("status failed"))],
            vec![
                Ok(stop_result(true)),
                Ok(status_report(ServiceState::Active)),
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
    fn reload_dispatches_per_core_when_active() {
        let config = load_script_config(
            r#"{"root":".","actions":[
                {"id":"reload_core","cores":["sing-box"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);

        let mut called = Vec::new();
        let outcome = reload_core_if_running_with(
            CoreType::Singbox,
            &config,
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
            &config,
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
            &config,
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
                {"id":"reload_core","cores":["sing-box"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);
        for core in CoreType::ALL {
            for state in [ServiceState::Inactive, ServiceState::Missing] {
                let mut api_probes = 0;
                let outcome = reload_core_if_running_with(
                    core,
                    &config,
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
    fn reload_propagates_status_errors() {
        let config = load_script_config(
            r#"{"root":".","actions":[
                {"id":"reload_core","cores":["sing-box"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);
        assert!(
            reload_core_if_running_with(
                CoreType::Singbox,
                &config,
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
    }

    #[test]
    fn reload_respects_cancellation_before_action() {
        let config = load_script_config(
            r#"{"root":".","actions":[
                {"id":"reload_core","cores":["sing-box"],"cmd":{"program":"tool","args":["reload"]}}
            ]}"#,
        );
        let cancel = AtomicBool::new(false);
        let error = reload_core_if_running_with(
            CoreType::Singbox,
            &config,
            &cancel,
            |_, request| match request {
                ActionRequest::Status => {
                    cancel.store(true, Ordering::Release);
                    Ok(status_report(ServiceState::Active))
                }
                _ => panic!("must not run reload_core after cancellation"),
            },
            |_| panic!(),
            || panic!(),
        )
        .unwrap_err();
        let command_error = error.downcast_ref::<CommandError>().unwrap();
        assert_eq!(command_error.kind, CommandErrorKind::Cancelled);

        // Also check pre-cancelled Mihomo path before probing API.
        let error = reload_core_if_running_with(
            CoreType::Mihomo,
            &config,
            &cancel,
            |_, _| panic!("must not run status_core when already cancelled"),
            |_| panic!("must not probe API when already cancelled"),
            || panic!(),
        )
        .unwrap_err();
        let command_error = error.downcast_ref::<CommandError>().unwrap();
        assert_eq!(command_error.kind, CommandErrorKind::Cancelled);

        // Also check cancellation during Mihomo API probe.
        let cancel2 = AtomicBool::new(false);
        let error = reload_core_if_running_with(
            CoreType::Mihomo,
            &config,
            &cancel2,
            |_, _| panic!(),
            |_| {
                cancel2.store(true, Ordering::Release);
                true
            },
            || panic!("must not reload API after cancellation"),
        )
        .unwrap_err();
        let command_error = error.downcast_ref::<CommandError>().unwrap();
        assert_eq!(command_error.kind, CommandErrorKind::Cancelled);
    }

    #[test]
    fn cli_reload_formats_script_failure_cleanly() {
        let dir = TempDir::new("clashtui-cli-reload");
        std::fs::write(
            dir.join("scripts.json"),
            r#"{"root":".","actions":[
                {"id":"status_core","cmd":{"program":"/clashtui-no-such-status","args":[]}},
                {"id":"reload_core","cmd":{"program":"/clashtui-no-such-reload","args":[]}}
            ]}"#,
        )
        .unwrap();
        let cfg = config::Config::load_for_test(dir.path().to_path_buf()).unwrap();
        let err = reload_core_cli(&cfg, CoreType::Singbox, &dir.join("out.json")).unwrap_err();
        assert!(format!("{err:#}").contains("Config saved, but failed to check sing-box"));
    }

    #[cfg(unix)]
    #[test]
    fn select_validates_merged_config_writes_atomically_and_reloads_only_when_active() {
        use crate::config::database::ProfileType;
        use std::io::{Read, Write};
        use std::os::unix::fs::PermissionsExt;

        let root = TempDir::new("clashtui-select");
        let mihomo_runtime = root.join("mihomo-runtime");
        let singbox_runtime = root.join("singbox-runtime");
        std::fs::create_dir_all(&mihomo_runtime).unwrap();
        std::fs::create_dir_all(&singbox_runtime).unwrap();

        let fake_checker = root.join("fake-core.sh");
        let status_file = root.join("service-status.txt");
        let reload_log = root.join("reload.log");
        let service_script = root.join("service.sh");

        let checker_script = r#"#!/bin/sh
set -eu
cfg=""
while [ "$#" -gt 0 ]; do
    if [ "$1" = "-c" ] || [ "$1" = "-f" ]; then
        shift
        cfg="$1"
    fi
    shift
done
if grep -q 'clashtui' "$cfg"; then
    echo "unexpected clashtui field" >&2
    exit 1
fi
if grep -q 'bad-marker' "$cfg"; then
    echo "invalid profile content" >&2
    exit 1
fi
exit 0
"#;
        std::fs::write(&fake_checker, checker_script).unwrap();
        std::fs::set_permissions(&fake_checker, std::fs::Permissions::from_mode(0o755)).unwrap();

        let fake_service = format!(
            r#"#!/bin/sh
set -eu
case "$1" in
    status) cat "{}" ;;
    reload) printf '%s\n' "singbox-reloaded" >> "{}" ;;
    *) exit 1 ;;
esac
"#,
            status_file.display(),
            reload_log.display()
        );
        std::fs::write(&service_script, fake_service).unwrap();
        std::fs::set_permissions(&service_script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mihomo_target = mihomo_runtime.join("config.yaml");
        let singbox_target = singbox_runtime.join("config.json");
        std::fs::write(&mihomo_target, "old: true\n").unwrap();
        std::fs::write(&singbox_target, r#"{"old": true}"#).unwrap();
        std::fs::set_permissions(&mihomo_target, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::fs::set_permissions(&singbox_target, std::fs::Permissions::from_mode(0o640)).unwrap();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let api_log = reload_log.clone();
        let api_status = status_file.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let active = std::fs::read_to_string(&api_status)
                    .map(|s| s.trim() == "active")
                    .unwrap_or(false);
                if req.starts_with("GET /version") {
                    let response: &[u8] = if active {
                        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 21\r\nConnection: close\r\n\r\n{\"version\":\"v1.18.0\"}"
                    } else {
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    };
                    let _ = stream.write_all(response);
                } else if req.starts_with("PUT /configs") {
                    let mut f = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&api_log)
                        .unwrap();
                    writeln!(f, "mihomo-reloaded").unwrap();
                    let _ = stream.write_all(
                        b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            }
        });

        let config_json = serde_json::json!({
            "mihomo": {
                "core": {
                    "bin_path": fake_checker,
                    "config_dir": mihomo_runtime,
                    "config_path": mihomo_target,
                },
                "core_service": { "service_name": "clashtui_mihomo" }
            },
            "sing-box": {
                "core": {
                    "bin_path": fake_checker,
                    "config_dir": singbox_runtime,
                    "config_path": singbox_target,
                },
                "core_service": { "service_name": "clashtui_singbox" }
            }
        });
        std::fs::write(root.join("config.yaml"), config_json.to_string()).unwrap();
        let scripts_json = serde_json::json!({
            "root": ".",
            "actions": [
                {"id": "status_core", "cmd": {"program": "/bin/sh", "args": ["service.sh", "status"]}},
                {"id": "reload_core", "cores": ["sing-box"], "cmd": {"program": "/bin/sh", "args": ["service.sh", "reload"], "output": "silent"}}
            ]
        });
        std::fs::write(root.join("scripts.json"), scripts_json.to_string()).unwrap();
        std::fs::create_dir_all(root.join("mihomo")).unwrap();
        std::fs::write(
            root.join("mihomo/core_override_config.yaml"),
            format!("mixed-port: 7890\nexternal-controller: '{addr}'\n"),
        )
        .unwrap();

        let cfg = config::Config::load_for_test(root.path().to_path_buf()).unwrap();
        std::fs::write(
            cfg.profiles_dir(CoreType::Mihomo).join("good.yaml"),
            "rules:\n  - MATCH,DIRECT\nclashtui:\n  meta: true\n",
        )
        .unwrap();
        std::fs::write(
            cfg.profiles_dir(CoreType::Mihomo).join("bad.yaml"),
            "rules:\n  - bad-marker\n",
        )
        .unwrap();
        std::fs::write(
            cfg.profiles_dir(CoreType::Singbox).join("good.json"),
            serde_json::json!({
                "outbounds": [{"type": "direct", "tag": "direct"}],
                "route": {"final": "direct"},
                "clashtui": {"meta": true}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            cfg.profiles_dir(CoreType::Singbox).join("bad.json"),
            serde_json::json!({
                "outbounds": [{"type": "direct", "tag": "direct"}],
                "route": {"final": "bad-marker"}
            })
            .to_string(),
        )
        .unwrap();

        for (core, target, expected_old, expected_reload) in [
            (
                CoreType::Mihomo,
                &mihomo_target,
                "old: true\n",
                "mihomo-reloaded\n",
            ),
            (
                CoreType::Singbox,
                &singbox_target,
                r#"{"old": true}"#,
                "mihomo-reloaded\nsingbox-reloaded\n",
            ),
        ] {
            let good = cfg.upsert_profile(core, "good", ProfileType::File).unwrap();
            let bad = cfg.upsert_profile(core, "bad", ProfileType::File).unwrap();

            std::fs::write(&status_file, "active\n").unwrap();
            let err = select_profile_in(&cfg, bad, None).unwrap_err();
            assert!(format!("{err:#}").contains("invalid profile content"));
            assert_eq!(std::fs::read_to_string(target).unwrap(), expected_old);
            assert_eq!(cfg.current_profile_name(core), None);

            std::fs::write(&status_file, "inactive\n").unwrap();
            let outcome = select_profile_in(&cfg, good.clone(), None).unwrap();
            assert_eq!(outcome, SelectionOutcome::Saved);
            assert_eq!(cfg.current_profile_name(core).as_deref(), Some("good"));
            let mode = std::fs::metadata(target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o640);

            std::fs::write(&status_file, "active\n").unwrap();
            let outcome = select_profile_in(&cfg, good, None).unwrap();
            assert_eq!(outcome, SelectionOutcome::Reloaded);
            assert_eq!(
                std::fs::read_to_string(&reload_log).unwrap(),
                expected_reload
            );
        }
    }
}
