use anyhow::Result;

use super::*;

pub fn handle_cli(cmd: Cmds) -> Result<()> {
    let Some(command) = cmd.command else {
        return Ok(());
    };

    match command {
        ArgCommand::Profile { command } => handle_profile(command),
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        ArgCommand::Service { command } => handle_service(command),
        ArgCommand::Mode { mode } => handle_mode(mode),
        ArgCommand::Update { ci, target } => super::update::handle_update(ci, target),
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
            let profiles: Vec<crate::config::database::Profile> = if all {
                crate::functions::file::profile::db::get_all()
            } else if let Some(name) = &name {
                match crate::functions::file::profile::db::get(name) {
                    Some(pf) => vec![pf],
                    None => {
                        eprintln!("Profile not found: {name}");
                        std::process::exit(1);
                    }
                }
            } else {
                eprintln!("No profile selected! Use --all or --name <NAME>.");
                return Ok(());
            };

            let profiles: Vec<_> = if let Some(filter) = &type_filter {
                profiles
                    .into_iter()
                    .filter(|pf| filter.matches(&pf.dtype))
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

            let rt = tokio::runtime::Runtime::new()?;
            for pf in &profiles {
                println!("Updating profile: {}", pf.name);
                if without_proxyprovider {
                    let mut pm = crate::config::CONFIG.data.lock().unwrap();
                    pm.set_no_pp(&pf.name, true);
                    pm.to_file()?;
                }
                let pf = pf.clone();
                match rt.block_on(crate::functions::file::profile::update_profile(
                    pf, with_proxy,
                )) {
                    Ok(result) => {
                        println!(
                            "  Updated: {} ({} resources)",
                            result.name,
                            result.net_updates.len()
                        );
                        if let Some(Err(sel_err)) = result.selection {
                            eprintln!("  Apply error: {sel_err:#}");
                        }
                    }
                    Err(e) => {
                        eprintln!("  Error: {e}");
                    }
                }
            }
            println!("Done.");
            Ok(())
        }
        ProfileCommand::Select { name } => {
            if let Some(name) = name {
                let Some(pf) = crate::functions::file::profile::db::get(&name) else {
                    eprintln!("Profile not found in database: {name}");
                    std::process::exit(1);
                };
                let rt = tokio::runtime::Runtime::new()?;
                let outcome = rt.block_on(crate::functions::file::profile::select_profile(pf))?;
                match outcome {
                    crate::functions::file::profile::SelectionOutcome::Reloaded => {
                        println!("Profile selected: {name}");
                    }
                    crate::functions::file::profile::SelectionOutcome::Saved => {
                        println!("Profile selected: {name} (saved; service is not running)");
                    }
                }
            } else {
                let current = crate::functions::file::profile::db::get_current();
                println!("Current Profile: {}", current.name);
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
                    .filter(|pf| filter.matches(&pf.dtype))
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
                        pf.dtype.get_domain().as_deref().unwrap_or("Unknown")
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
        ServiceCommand::Restart { soft } => {
            if soft {
                crate::functions::restful::control::restart(None)
                    .map_err(|e| anyhow::anyhow!("Soft restart failed: {e}"))?;
                println!("Core restarted (soft).");
            } else {
                let output =
                    crate::functions::service::execute_current(crate::scripts::id::RESTART_CORE)?;
                println!("{output}");
            }
            Ok(())
        }
        ServiceCommand::Stop => {
            let output = crate::functions::service::execute_current(crate::scripts::id::STOP_CORE)?;
            println!("{output}");
            Ok(())
        }
    }
}

// ── Mode ─────────────────────────────────────────────────────────────

fn handle_mode(mode: Option<ModeCommand>) -> Result<()> {
    match mode {
        None => {
            let config = crate::functions::restful::config::fetch()
                .map_err(|e| anyhow::anyhow!("Failed to fetch config: {e}"))?;
            println!("{}", config.mode);
            Ok(())
        }
        Some(mode_cmd) => {
            let mode_str = match mode_cmd {
                ModeCommand::Rule => "Rule",
                ModeCommand::Direct => "Direct",
                ModeCommand::Global => "Global",
            };
            let payload = serde_json::json!({"mode": mode_str}).to_string();
            crate::functions::restful::config::patch(payload)
                .map_err(|e| anyhow::anyhow!("Failed to set mode: {e}"))?;
            println!("Mode set to: {mode_str}");
            Ok(())
        }
    }
}
