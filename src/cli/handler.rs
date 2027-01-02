use anyhow::{Context, Result, bail, ensure};

use super::*;
use crate::config::{CONFIG, CoreType};

pub fn handle_cli(cmd: Cmds) -> Result<()> {
    let Some(command) = cmd.command else {
        return Ok(());
    };

    match command {
        ArgCommand::Profile { command } => handle_profile(command),
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        ArgCommand::Service { command } => handle_service(command),
        ArgCommand::Mode { mode } => handle_mode(mode),
        #[cfg(target_os = "macos")]
        ArgCommand::SingboxDarwinRun { .. } => unreachable!(),
    }
}

// ── Profile ──────────────────────────────────────────────────────────

fn handle_profile(command: ProfileCommand) -> Result<()> {
    match command {
        ProfileCommand::Update {
            all,
            name,
            with_proxy,
            without_proxyprovider,
            r#type: type_filter,
        } => {
            if without_proxyprovider && CONFIG.current_core() == CoreType::Singbox {
                bail!(
                    "--without-proxyprovider is only supported for mihomo (sing-box does not support proxy-providers)"
                );
            }

            let profiles: Vec<crate::config::database::Profile> = if all {
                CONFIG.profiles_for_core()
            } else if let Some(name) = &name {
                match CONFIG.profile_for_core(name) {
                    Some(pf) => vec![pf],
                    None => bail!("Profile not found: {name}"),
                }
            } else {
                unreachable!("clap ArgGroup enforces --all or --name")
            };

            let profiles: Vec<_> = if let Some(filter) = &type_filter {
                profiles
                    .into_iter()
                    .filter(|pf| filter.matches(&pf.kind))
                    .collect()
            } else {
                profiles
            };

            if profiles.is_empty() {
                if type_filter.is_some() {
                    outln!("No profiles match the given type filter.")?;
                } else if all {
                    outln!("No profiles in database.")?;
                }
                return Ok(());
            }

            let current_name = CONFIG.current_profile_name(CONFIG.current_core());
            crate::profile::validate_no_pp_target(
                current_name.as_deref(),
                &profiles,
                without_proxyprovider,
            )?;

            let mut failures: Vec<String> = Vec::new();
            for pf in profiles {
                let pf_name = pf.name.clone();
                let is_active = current_name.as_deref() == Some(pf_name.as_str());
                let no_pp_override = (without_proxyprovider && is_active).then_some(true);
                outln!("Updating profile: {pf_name}")?;
                let update_res = match crate::profile::update_profile_files(&pf, with_proxy) {
                    Ok(ok) => Ok(ok),
                    Err(err) => {
                        let config_dir = &CONFIG.cfg_file.section(pf.core).core.config_dir;
                        let targets = crate::profile::core_write_targets_for_profile(&CONFIG, &pf);
                        match crate::perms::try_repair_cli(config_dir, &targets, err) {
                            Ok(true) => crate::profile::update_profile_files(&pf, with_proxy),
                            Ok(false) => unreachable!(),
                            Err(e) => Err(e),
                        }
                    }
                };
                match update_res {
                    Ok(net_updates) => {
                        outln!("  Updated: {pf_name} ({} resources)", net_updates.len())?;
                        if net_updates.iter().any(|u| u.used_cache || !u.ok) {
                            let details =
                                crate::profile::net_resource::format_net_updates(&net_updates);
                            let _ = errln!("{details}");
                        }
                        let failed_count = net_updates.iter().filter(|u| !u.ok).count();
                        if failed_count > 0 {
                            failures.push(format!("{pf_name}: {failed_count} resource(s) failed"));
                        }
                        if is_active
                            && failed_count == 0
                            && let Err(sel_err) =
                                crate::service::select_profile_with_override(pf, no_pp_override)
                        {
                            let _ = errln!("  Apply error: {sel_err:#}");
                            failures.push(format!("{pf_name}: apply failed: {sel_err:#}"));
                        }
                    }
                    Err(e) => {
                        let _ = errln!("  Error: {e:#}");
                        failures.push(format!("{pf_name}: {e:#}"));
                    }
                }
            }
            if !failures.is_empty() {
                bail!("Profile update failed:\n{}", failures.join("\n"));
            }
            outln!("Done.")?;
            Ok(())
        }
        ProfileCommand::Select { name } => {
            if let Some(name) = name {
                let Some(pf) = CONFIG.profile_for_core(&name) else {
                    bail!("Profile not found in database: {name}");
                };
                let outcome = crate::service::select_profile(pf)?;
                match outcome {
                    crate::service::SelectionOutcome::Reloaded => {
                        outln!("Profile selected: {name}")?;
                    }
                    crate::service::SelectionOutcome::Saved => {
                        outln!("Profile selected: {name} (saved; service is not running)")?;
                    }
                }
            } else {
                match CONFIG.current_profile_for_core() {
                    Some(current) => outln!("Current Profile: {}", current.name)?,
                    None => outln!("Current Profile: None")?,
                }
            }
            Ok(())
        }
        ProfileCommand::List {
            name_only,
            r#type: type_filter,
        } => {
            let pfs = CONFIG.profiles_for_core();
            let mut pfs: Vec<_> = if let Some(filter) = &type_filter {
                pfs.into_iter()
                    .filter(|pf| filter.matches(&pf.kind))
                    .collect()
            } else {
                pfs
            };
            pfs.sort_by(|a, b| a.name.cmp(&b.name));
            if pfs.is_empty() {
                if type_filter.is_some() {
                    outln!("No profiles match the given type filter.")?;
                } else {
                    outln!("No profiles found.")?;
                }
                return Ok(());
            }
            for pf in &pfs {
                if name_only {
                    outln!("{}", pf.name)?;
                } else {
                    let source = match &pf.kind {
                        crate::config::database::ProfileType::File => "local".to_owned(),
                        crate::config::database::ProfileType::Url(_) => {
                            pf.kind.get_domain().unwrap_or_else(|| "unknown".to_owned())
                        }
                        crate::config::database::ProfileType::Template { template } => {
                            format!("template ({template})")
                        }
                    };
                    outln!("{}: {source}", pf.name)?;
                }
            }
            Ok(())
        }
    }
}

// ── Service ──────────────────────────────────────────────────────────

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn handle_service(command: ServiceCommand) -> Result<()> {
    match command {
        ServiceCommand::Start => {
            let output = crate::service::execute_current(crate::scripts::id::START_CORE)?;
            outln!("{output}")?;
            Ok(())
        }
        ServiceCommand::Stop => {
            let output = crate::service::execute_current(crate::scripts::id::STOP_CORE)?;
            outln!("{output}")?;
            Ok(())
        }
        ServiceCommand::Restart { soft } => {
            if soft {
                ensure!(
                    CONFIG.current_core() == CoreType::Mihomo,
                    "Soft restart is only supported for mihomo"
                );
                crate::api::core_detect::ensure_core_matches(CoreType::Mihomo)?;
                crate::api::control::restart().context("Soft restart failed")?;
                outln!("Core restarted (soft).")?;
            } else {
                let output = crate::service::execute_current(crate::scripts::id::RESTART_CORE)?;
                outln!("{output}")?;
            }
            Ok(())
        }
        ServiceCommand::Reload => {
            let output = crate::service::execute_current(crate::scripts::id::RELOAD_CORE)?;
            outln!("{output}")?;
            Ok(())
        }
        ServiceCommand::Status => {
            let core = CONFIG.current_core();
            let report = crate::service::status_current()?;
            outln!("{core}: {}", report.state.as_str())?;
            Ok(())
        }
    }
}

// ── Mode ─────────────────────────────────────────────────────────────

fn handle_mode(mode: Option<String>) -> Result<()> {
    crate::api::core_detect::ensure_core_matches(CONFIG.current_core())?;
    match mode {
        None => {
            let config = crate::api::config::fetch().context("Failed to fetch config")?;
            outln!("{}", config.mode)?;
            Ok(())
        }
        Some(mode_str) => {
            let mode_str = mode_str.trim();
            ensure!(!mode_str.is_empty(), "Mode must not be empty");
            let payload = serde_json::json!({"mode": mode_str}).to_string();
            crate::api::config::patch(payload).context("Failed to set mode")?;
            outln!("Mode set to: {mode_str}")?;
            Ok(())
        }
    }
}
