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

fn write_stderr_line(line: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

fn main() {
    #[cfg(unix)]
    nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o002));

    let cmd = match cli::from_env().handle_early_exit() {
        Ok(Some(cmd)) => cmd,
        Ok(None) => return,
        Err(e) => {
            write_stderr_line(&format!("Error: {}", command::format_error(&e)));
            std::process::exit(1);
        }
    };

    if let Err(e) = config::init(cmd.config_dir.clone()) {
        write_stderr_line(&format!(
            "Error: Failed to load config: {}",
            command::format_error(&e)
        ));
        std::process::exit(1);
    }

    if let Err(e) = init_logger(cmd.command.is_some(), cmd.verbose) {
        write_stderr_line(&format!("Error: {}", command::format_error(&e)));
        std::process::exit(1);
    }

    // Handle CLI subcommands (profile, service, mode)
    if cmd.command.is_some() {
        if let Err(e) = cli::handle_cli(cmd) {
            write_stderr_line(&format!("Error: {}", command::format_error(&e)));
            std::process::exit(1);
        }
        return;
    }

    perms::check_startup_perms();

    if let Err(e) = tui::run() {
        let msg = command::format_error(&e);
        log::error!("TUI exited with error: {msg}");
        write_stderr_line(&format!("Error: {msg}"));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::utc_parts_from_epoch;

    #[test]
    fn utc_parts_formats_epoch_and_leap_day() {
        assert_eq!(utc_parts_from_epoch(0), (1970, 1, 1, 0, 0, 0));
        // 2024-02-29T23:59:59Z
        assert_eq!(
            utc_parts_from_epoch(1_709_251_199),
            (2024, 2, 29, 23, 59, 59)
        );
    }
}
