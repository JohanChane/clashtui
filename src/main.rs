mod cli;
mod command;
mod config;
#[cfg(any(target_os = "macos", test))]
mod darwin_dns;
mod functions;
mod perms;
mod scripts;
mod tui;

mod derive_alias {
    derive_aliases::define! {
        Action = ::core::hash::Hash, ::core::cmp::PartialEq, ::core::cmp::Eq,
            ::serde::Serialize, ::serde::Deserialize,
            ::core::marker::Copy, ::core::clone::Clone;
    }
}

fn init_logger(cli_mode: bool, verbose: u8) -> anyhow::Result<()> {
    if cli_mode {
        let default_level = match verbose {
            0 => "off",
            1 => "info",
            2 => "debug",
            _ => "trace",
        };
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default_level))
            .target(env_logger::Target::Stderr)
            .init();
    } else {
        let log_path = config::config_dir_path().join("clashtui.log");
        let log_file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| anyhow::anyhow!("Failed to open log file {}: {e}", log_path.display()))?;
        let default_level = match verbose {
            0 => "warn",
            1 => "info",
            2 => "debug",
            _ => "trace",
        };
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default_level))
            .target(env_logger::Target::Pipe(Box::new(log_file)))
            .init();
    }
    Ok(())
}

fn main() {
    #[cfg(unix)]
    nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o002));

    let cmd = match cli::from_env().handle_early_exit() {
        Ok(Some(cmd)) => cmd,
        Ok(None) => return,
        Err(e) => {
            eprintln!("Error: {}", command::format_error(&e));
            std::process::exit(1);
        }
    };

    if let Err(e) = config::init(cmd.config_dir.clone()) {
        eprintln!(
            "Error: Failed to load config: {}",
            command::format_error(&e)
        );
        std::process::exit(1);
    }

    if let Err(e) = init_logger(cmd.command.is_some(), cmd.verbose) {
        eprintln!("Error: {}", command::format_error(&e));
        std::process::exit(1);
    }

    // Handle CLI subcommands (profile, service, mode)
    if cmd.command.is_some() {
        if let Err(e) = cli::handle_cli(cmd) {
            eprintln!("Error: {}", command::format_error(&e));
            std::process::exit(1);
        }
        return;
    }

    perms::check_startup_perms();

    if let Err(e) = tui::init() {
        eprintln!(
            "Error: Failed to initialize TUI: {}",
            command::format_error(&e)
        );
        std::process::exit(1);
    }

    let serve_res = tui::App::serve();
    let restore_res = tui::restore();

    if let Err(e) = serve_res {
        eprintln!("Error: {}", command::format_error(&e));
        std::process::exit(1);
    }
    if let Err(e) = restore_res {
        eprintln!(
            "Error: Failed to restore terminal: {}",
            command::format_error(&e)
        );
        std::process::exit(1);
    }
}
