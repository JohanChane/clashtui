mod cli;
mod command;
mod config;
#[cfg(target_os = "macos")]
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

fn main() {
    #[cfg(target_os = "linux")]
    nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o002));

    let Some(cmd) = cli::from_env().handle_early_exit() else {
        return;
    };

    if let Err(e) = config::init(cmd.config_dir.clone()) {
        eprintln!("Failed to load Config\n{e}");
        return;
    }

    let verbose = cmd.verbose;

    // Handle CLI subcommands (profile, service, mode, update)
    if cmd.command.is_some() {
        if let Err(e) = cli::handle_cli(cmd) {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
        config::CONFIG.save().unwrap();
        return;
    }

    perms::check_startup_perms();

    let log_path = config::config_dir_path().join("clashtui.log");
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .expect("Failed to open log file");
    let default_level = match verbose {
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default_level))
        .target(env_logger::Target::Pipe(Box::new(log_file)))
        .init();

    if let Err(e) = tui::init() {
        eprintln!("Failed to initiate TUI due to {e:#}");
        eprintln!("Exiting");
        return;
    };

    tui::App::serve().unwrap();

    tui::restore().unwrap();

    config::CONFIG.save().unwrap();
}
