//! Internal core configuration validation (`mihomo -t` / `sing-box check`).
//! Does not go through user script definitions.

use crate::{
    command,
    config::{CONFIG, CoreType, TempFileGuard, create_unique_private_temp_file, database::Profile},
};
use anyhow::{Context, Result, ensure};
use std::{ffi::OsString, io::Write, sync::atomic::AtomicBool};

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
    let prefix = format!("clashtui-{core}-check-{}-", std::process::id());
    let suffix = format!(".{ext}");
    let (tmp_path, mut file) =
        create_unique_private_temp_file(&std::env::temp_dir(), &prefix, &suffix)
            .context("Failed to allocate temporary check file")?;
    let _cleanup = TempFileGuard::new(tmp_path.clone());
    file.write_all(content.as_bytes())
        .with_context(|| format!("Failed to write {}", tmp_path.display()))?;
    file.flush()
        .with_context(|| format!("Failed to flush {}", tmp_path.display()))?;
    drop(file);

    let args: Vec<OsString> = match core {
        CoreType::Mihomo => vec![
            "-t".into(),
            "-d".into(),
            cfg.config_dir.as_os_str().into(),
            "-f".into(),
            tmp_path.as_os_str().into(),
        ],
        CoreType::Singbox => vec![
            "check".into(),
            "-D".into(),
            cfg.config_dir.as_os_str().into(),
            "-c".into(),
            tmp_path.as_os_str().into(),
        ],
    };
    let output = command::capture(
        cfg.bin_path.as_os_str(),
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
    let rendered = crate::profile::render_profile_config(profile, false)?;
    check_rendered_config(profile.core, &rendered, cancel)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn check_temp_file_is_owner_only_and_removed_after_check() {
        let dir = crate::test_support::TempDir::new("clashtui-check-perm");
        let (path, _file) =
            create_unique_private_temp_file(&dir, "clashtui-check-", ".yaml").unwrap();
        let guard = TempFileGuard::new(path.clone());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        drop(guard);
        assert!(!path.exists());
    }
}
