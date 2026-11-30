//! Internal core configuration checks. These do not use script actions.
use crate::{
    command,
    config::{CONFIG, CoreType},
};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn check_rendered_config(core: CoreType, content: &str, cancel: &AtomicBool) -> Result<()> {
    let cfg = &CONFIG.cfg_file.section(core).core;
    let ext = match core {
        CoreType::Mihomo => "yaml",
        CoreType::Singbox => "json",
    };
    let mut tmp_path = None;
    for _ in 0..8 {
        let candidate = std::env::temp_dir().join(format!(
            "clashtui-{}-check-{}-{}.{ext}",
            core.id(),
            std::process::id(),
            fastrand::u64(..)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                file.write_all(content.as_bytes())
                    .with_context(|| format!("Failed to write {}", candidate.display()))?;
                file.flush()
                    .with_context(|| format!("Failed to flush {}", candidate.display()))?;
                tmp_path = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to create {}", candidate.display()));
            }
        }
    }
    let tmp_path =
        tmp_path.ok_or_else(|| anyhow::anyhow!("Failed to allocate temporary check file"))?;
    let _cleanup = TempFileGuard(tmp_path.clone());

    let args: Vec<OsString> = match core {
        CoreType::Mihomo => vec![
            "-t".into(),
            "-d".into(),
            cfg.config_dir.clone().into(),
            "-f".into(),
            tmp_path.as_os_str().into(),
        ],
        CoreType::Singbox => vec![
            "check".into(),
            "-D".into(),
            cfg.config_dir.clone().into(),
            "-c".into(),
            tmp_path.as_os_str().into(),
        ],
    };
    let output = command::capture(cfg.bin_path.as_ref(), &args, cancel)?;
    ensure!(
        output.status.success(),
        "{core} configuration check failed ({}):\n{}",
        output.status,
        output.captured.diagnostic()
    );
    Ok(())
}

pub fn test_config(
    profile_path: Option<&Path>,
    enable_geodata_mode: bool,
    cancel: &AtomicBool,
) -> Result<String> {
    let cfg = &CONFIG.cfg_file.mihomo.core;
    let mut args: Vec<OsString> = vec![
        "-t".into(),
        "-d".into(),
        cfg.config_dir.clone().into(),
        "-f".into(),
        profile_path
            .unwrap_or_else(|| Path::new(&cfg.config_path))
            .into(),
    ];
    if enable_geodata_mode {
        args.push("-m".into());
    }
    let output = command::capture(cfg.bin_path.as_ref(), &args, cancel)?;
    Ok(format!(
        "{}\n{}",
        if output.status.success() {
            "OK".into()
        } else {
            format!("Error({})", output.status)
        },
        output.captured.diagnostic()
    ))
}

pub fn check_config(core: CoreType, profile_path: &Path, cancel: &AtomicBool) -> Result<()> {
    let rendered = match core {
        CoreType::Mihomo => crate::functions::file::profile::render_mihomo_config(profile_path)?,
        CoreType::Singbox => crate::functions::file::profile::render_singbox_config(profile_path)?,
    };
    check_rendered_config(core, &rendered, cancel)
}
