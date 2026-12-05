//! Internal core configuration validation (`mihomo -t` / `sing-box check`).
//! Does not go through user script definitions.

use crate::{
    command,
    config::{CONFIG, CoreType, database::Profile},
};
use anyhow::{Context, Result, ensure};
use std::{ffi::OsString, io::Write, path::PathBuf, sync::atomic::AtomicBool};

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn check_rendered_config(core: CoreType, content: &str, cancel: &AtomicBool) -> Result<()> {
    check_rendered_config_with(&CONFIG, core, content, cancel)
}

pub(crate) fn check_rendered_config_with(
    config: &crate::config::Config,
    core: CoreType,
    content: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    let cfg = &config.cfg_file.section(core).core;
    let ext = core.profile_ext();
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
    let output = command::capture(
        cfg.bin_path.as_ref(),
        &args,
        Some(std::time::Duration::from_secs(30)),
        cancel,
    )?;
    ensure!(
        output.status.success(),
        "{core} configuration check failed ({}):\n{}",
        output.status,
        output.captured.diagnostic()
    );
    Ok(())
}

pub fn check_profile(profile: &Profile, cancel: &AtomicBool) -> Result<()> {
    let rendered = crate::functions::file::profile::render_profile_config(profile, false)?;
    check_rendered_config(profile.core, &rendered, cancel)
}
