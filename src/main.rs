#[macro_use]
mod stdio;

mod api;
mod cli;
mod command;
mod config;
mod core_check;
#[cfg(any(target_os = "macos", test))]
mod darwin_dns;
mod http;
mod perms;
mod profile;
mod scripts;
mod service;
#[cfg(test)]
mod test_support;
mod tui;

pub(crate) fn utc_now_parts() -> (u32, u8, u8, u8, u8, u8) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    utc_parts_from_epoch(secs)
}

fn utc_parts_from_epoch(secs: u64) -> (u32, u8, u8, u8, u8, u8) {
    const fn is_leap(y: u32) -> bool {
        (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400)
    }

    let mut remaining_days = secs / 86_400;
    let time_of_day = secs % 86_400;
    let hh = (time_of_day / 3600) as u8;
    let mm = ((time_of_day % 3600) / 60) as u8;
    let ss = (time_of_day % 60) as u8;

    let mut y: u32 = 1970;
    loop {
        let days_in_year = if is_leap(y) { 366 } else { 365 };
        if remaining_days < days_in_year {
            break;
        }
        remaining_days -= days_in_year;
        y += 1;
    }
    let dims: [u64; 12] = if is_leap(y) {
        [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    } else {
        [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    };
    let mut mo: u8 = 1;
    for dim in dims {
        if remaining_days < dim {
            break;
        }
        remaining_days -= dim;
        mo += 1;
    }
    let dd = (remaining_days + 1) as u8;
    (y, mo, dd, hh, mm, ss)
}

pub(crate) fn utc_timestamp_iso8601() -> String {
    let (y, mo, dd, hh, mm, ss) = utc_now_parts();
    format!("{y:04}-{mo:02}-{dd:02}T{hh:02}:{mm:02}:{ss:02}Z")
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
        let log_path = config::CONFIG.root().join("clashtui.log");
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
            .format(|buf, record| {
                use std::io::Write;
                writeln!(
                    buf,
                    "[{} {:5} {}] {}",
                    utc_timestamp_iso8601(),
                    record.level(),
                    record.target(),
                    record.args()
                )
            })
            .target(env_logger::Target::Pipe(Box::new(log_file)))
            .init();
    }
    Ok(())
}

fn run() -> anyhow::Result<()> {
    use anyhow::Context as _;

    #[cfg(unix)]
    nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o002));

    let Some(cmd) = cli::from_env().handle_early_exit()? else {
        return Ok(());
    };

    config::init(cmd.config_dir.clone()).context("Failed to load config")?;
    init_logger(cmd.command.is_some(), cmd.verbose)?;

    // Handle CLI subcommands (profile, service, mode)
    if cmd.command.is_some() {
        return cli::handle_cli(cmd);
    }

    perms::check_startup_perms();

    tui::run().inspect_err(|e| {
        log::error!("TUI exited with error: {}", command::format_error(e));
    })
}

const RELEASES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");

fn format_exit_error(error: &anyhow::Error) -> String {
    let detail = command::format_error(error);
    if config::is_config_error(error) {
        format!(
            "Error: {detail}\n\n\
             Hint: If this occurred after upgrading ClashTui, your local config files or clashtui.db may need updating for breaking changes.\n  \
             See release notes at: {RELEASES_URL}"
        )
    } else {
        format!("Error: {detail}")
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) if stdio::is_broken_pipe(&e) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            let _ = errln!("{}", format_exit_error(&e));
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RELEASES_URL, format_exit_error, utc_parts_from_epoch};

    #[test]
    fn utc_parts_formats_epoch_and_leap_day() {
        assert_eq!(utc_parts_from_epoch(0), (1970, 1, 1, 0, 0, 0));
        // 2024-02-29T23:59:59Z
        assert_eq!(
            utc_parts_from_epoch(1_709_251_199),
            (2024, 2, 29, 23, 59, 59)
        );
    }

    #[test]
    fn config_load_errors_append_breaking_change_releases_hint() {
        let dir = crate::test_support::TempDir::new("clashtui-legacy-cfg-hint");
        std::fs::write(dir.path().join("config.yaml"), "singbox:\n  core: {}\n").unwrap();
        std::fs::write(dir.path().join("clashtui.db"), "core_type: singbox\n").unwrap();

        let err = crate::config::Config::load_for_test(dir.path().to_path_buf())
            .err()
            .expect("legacy config must fail")
            .context("Failed to load config");
        let rendered = format_exit_error(&err);
        assert!(
            rendered.starts_with("Error: Failed to load config: Failed to parse "),
            "unexpected error header: {rendered}"
        );
        assert!(rendered.contains("breaking changes"), "{rendered}");
        assert!(rendered.contains(RELEASES_URL), "{rendered}");

        let script_err =
            crate::scripts::config::load(dir.path()).expect_err("missing scripts.json must fail");
        let rendered_script = format_exit_error(&script_err);
        assert!(rendered_script.contains(RELEASES_URL), "{rendered_script}");
    }

    #[test]
    fn runtime_errors_do_not_append_config_migration_hint() {
        let err = anyhow::anyhow!("Core API request failed").context("connection refused");
        let rendered = format_exit_error(&err);
        assert_eq!(
            rendered,
            "Error: connection refused: Core API request failed"
        );
        assert!(!rendered.contains("Hint:"));
    }
}
