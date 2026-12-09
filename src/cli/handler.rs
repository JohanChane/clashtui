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
                crate::functions::file::profile::db::get_all()
            } else if let Some(name) = &name {
                match crate::functions::file::profile::db::get(name) {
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
                    println!("No profiles match the given type filter.");
                } else if all {
                    println!("No profiles in database.");
                }
                return Ok(());
            }

            let current_name = crate::functions::file::profile::db::get_current().map(|pf| pf.name);
            if without_proxyprovider
                && !profiles
                    .iter()
                    .any(|pf| current_name.as_deref() == Some(pf.name.as_str()))
            {
                bail!(
                    "--without-proxyprovider only applies to the active profile; select it first or toggle no_pp in TUI"
                );
            }

            let mut failures: Vec<String> = Vec::new();
            for pf in profiles {
                let pf_name = pf.name.clone();
                let no_pp_override = (without_proxyprovider
                    && current_name.as_deref() == Some(pf_name.as_str()))
                .then_some(true);
                println!("Updating profile: {pf_name}");
                match crate::functions::file::profile::update_profile(
                    pf,
                    with_proxy,
                    no_pp_override,
                ) {
                    Ok(result) => {
                        let failed_resources: Vec<_> =
                            result.net_updates.iter().filter(|u| !u.ok).collect();
                        println!(
                            "  Updated: {} ({} resources)",
                            result.name,
                            result.net_updates.len()
                        );
                        if !failed_resources.is_empty() {
                            let details = crate::functions::file::net_resource::format_net_updates(
                                &result.net_updates,
                            );
                            eprintln!("{details}");
                            failures.push(format!(
                                "{pf_name}: {} resource(s) failed",
                                failed_resources.len()
                            ));
                        }
                        if let Some(Err(sel_err)) = result.selection {
                            eprintln!("  Apply error: {sel_err:#}");
                            failures.push(format!("{pf_name}: apply failed: {sel_err:#}"));
                        }
                    }
                    Err(e) => {
                        eprintln!("  Error: {e:#}");
                        failures.push(format!("{pf_name}: {e:#}"));
                    }
                }
            }
            if !failures.is_empty() {
                bail!("Profile update failed:\n{}", failures.join("\n"));
            }
            println!("Done.");
            Ok(())
        }
        ProfileCommand::Select { name } => {
            if let Some(name) = name {
                let Some(pf) = crate::functions::file::profile::db::get(&name) else {
                    bail!("Profile not found in database: {name}");
                };
                let outcome = crate::functions::file::profile::select_profile(pf)?;
                match outcome {
                    crate::functions::file::profile::SelectionOutcome::Reloaded => {
                        println!("Profile selected: {name}");
                    }
                    crate::functions::file::profile::SelectionOutcome::Saved => {
                        println!("Profile selected: {name} (saved; service is not running)");
                    }
                }
            } else {
                match crate::functions::file::profile::db::get_current() {
                    Some(current) => println!("Current Profile: {}", current.name),
                    None => println!("Current Profile: None"),
                }
            }
            Ok(())
        }
        ProfileCommand::List {
            name_only,
            r#type: type_filter,
        } => {
            let pfs = crate::functions::file::profile::db::get_all();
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
                    println!("No profiles match the given type filter.");
                } else {
                    println!("No profiles found.");
                }
                return Ok(());
            }
            for pf in &pfs {
                if name_only {
                    println!("{}", pf.name);
                } else {
                    println!(
                        "{}: {}",
                        pf.name,
                        pf.kind.get_domain().as_deref().unwrap_or("Unknown")
                    );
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
            let output =
                crate::functions::service::execute_current(crate::scripts::id::START_CORE)?;
            println!("{output}");
            Ok(())
        }
        ServiceCommand::Stop => {
            let output = crate::functions::service::execute_current(crate::scripts::id::STOP_CORE)?;
            println!("{output}");
            Ok(())
        }
        ServiceCommand::Restart { soft } => {
            if soft {
                ensure!(
                    CONFIG.current_core() == CoreType::Mihomo,
                    "Soft restart is only supported for mihomo"
                );
                crate::functions::restful::core_detect::ensure_core_matches(CoreType::Mihomo)?;
                crate::functions::restful::control::restart(None).context("Soft restart failed")?;
                println!("Core restarted (soft).");
            } else {
                let output =
                    crate::functions::service::execute_current(crate::scripts::id::RESTART_CORE)?;
                println!("{output}");
            }
            Ok(())
        }
        ServiceCommand::Reload => {
            let output =
                crate::functions::service::execute_current(crate::scripts::id::RELOAD_CORE)?;
            println!("{output}");
            Ok(())
        }
        ServiceCommand::Status => {
            let core = CONFIG.current_core();
            let report = crate::functions::service::status_current()?;
            println!("{core}: {}", report.state.as_str());
            Ok(())
        }
    }
}

// ── Mode ─────────────────────────────────────────────────────────────

fn handle_mode(mode: Option<String>) -> Result<()> {
    crate::functions::restful::core_detect::ensure_core_matches(CONFIG.current_core())?;
    match mode {
        None => {
            let config =
                crate::functions::restful::config::fetch().context("Failed to fetch config")?;
            println!("{}", config.mode);
            Ok(())
        }
        Some(mode_str) => {
            let mode_str = mode_str.trim();
            ensure!(!mode_str.is_empty(), "Mode must not be empty");
            let payload = serde_json::json!({"mode": mode_str}).to_string();
            crate::functions::restful::config::patch(payload).context("Failed to set mode")?;
            println!("Mode set to: {mode_str}");
            Ok(())
        }
    }
}
