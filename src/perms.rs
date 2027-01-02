//! On-demand targeted Unix group permission diagnostics and `sudo` repair for core config writes.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use crate::command::{CommandResult, CommandSpec, Input, ProcessOutput, ProcessOutputMode};

#[cfg(unix)]
const SUDO_BATCH_SIZE: usize = 256;

pub fn is_permission_denied(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|ioe| ioe.kind() == std::io::ErrorKind::PermissionDenied)
    })
}

#[derive(Debug, PartialEq, Eq)]
pub struct RepairPlan {
    pub config_dir: PathBuf,
    pub group_name: String,
    pub commands: Vec<Vec<OsString>>,
}

#[cfg(unix)]
fn confirm_repair(input: &str) -> bool {
    matches!(input.trim().to_ascii_lowercase().as_str(), "" | "y" | "yes")
}

#[cfg(unix)]
fn group_label(gid: u32) -> String {
    use nix::unistd::{Gid, Group};
    Group::from_gid(Gid::from_raw(gid))
        .ok()
        .flatten()
        .map_or_else(|| gid.to_string(), |g| g.name)
}

#[cfg(any(target_vendor = "apple", all(test, unix)))]
fn parse_id_g_output(output: &str, gid: u32) -> bool {
    output
        .split_whitespace()
        .filter_map(|tok| tok.parse::<u32>().ok())
        .any(|g| g == gid)
}

#[cfg(unix)]
fn current_user_in_gid(gid: u32) -> bool {
    use nix::unistd::{getegid, geteuid};
    if geteuid().is_root() || getegid().as_raw() == gid {
        return true;
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        nix::unistd::getgroups().is_ok_and(|groups| groups.iter().any(|g| g.as_raw() == gid))
    }
    #[cfg(target_vendor = "apple")]
    {
        std::process::Command::new("/usr/bin/id")
            .arg("-G")
            .output()
            .ok()
            .filter(|out| out.status.success())
            .is_some_and(|out| parse_id_g_output(&String::from_utf8_lossy(&out.stdout), gid))
    }
}

#[cfg(unix)]
pub fn plan_targeted_repair(
    config_dir: &Path,
    targets: &[PathBuf],
) -> anyhow::Result<Option<RepairPlan>> {
    build_targeted_repair_plan(config_dir, targets, current_user_in_gid)
}

#[cfg(not(unix))]
pub fn plan_targeted_repair(
    _config_dir: &Path,
    _targets: &[PathBuf],
) -> anyhow::Result<Option<RepairPlan>> {
    Ok(None)
}

#[cfg(unix)]
fn build_targeted_repair_plan(
    config_dir: &Path,
    targets: &[PathBuf],
    in_gid: impl FnOnce(u32) -> bool,
) -> anyhow::Result<Option<RepairPlan>> {
    use std::collections::BTreeSet;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    if config_dir.as_os_str().is_empty() || !config_dir.exists() {
        return Ok(None);
    }
    let Ok(dir_meta) = std::fs::symlink_metadata(config_dir) else {
        return Ok(None);
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Ok(None);
    }

    let dir_gid = dir_meta.gid();
    let group_name = group_label(dir_gid);
    if !in_gid(dir_gid) {
        anyhow::bail!(
            "Permission denied in '{}': current user is not in group '{}' (re-login if recently added, or check directory group ownership)",
            config_dir.display(),
            group_name
        );
    }

    let mut dirs = BTreeSet::new();
    let mut files = BTreeSet::new();
    dirs.insert(config_dir.to_path_buf());

    for target in targets {
        if !target.starts_with(config_dir) {
            continue;
        }
        if let Ok(meta) = std::fs::symlink_metadata(target) {
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                dirs.insert(target.clone());
            } else if meta.is_file() {
                files.insert(target.clone());
            }
        }
        let mut cursor = target.parent();
        while let Some(anc) = cursor {
            if !anc.starts_with(config_dir) {
                break;
            }
            if let Ok(meta) = std::fs::symlink_metadata(anc) {
                if meta.file_type().is_symlink() {
                    break;
                }
                if meta.is_dir() {
                    dirs.insert(anc.to_path_buf());
                }
            }
            if anc == config_dir {
                break;
            }
            cursor = anc.parent();
        }
    }

    let mut chown_paths = Vec::new();
    let mut chmod_dirs = Vec::new();
    let mut chmod_files = Vec::new();

    for dir in dirs {
        let Ok(meta) = std::fs::symlink_metadata(&dir) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        if meta.gid() != dir_gid {
            chown_paths.push(dir.clone());
        }
        if meta.permissions().mode() & 0o2070 != 0o2070 {
            chmod_dirs.push(dir);
        }
    }

    for file in files {
        let Ok(meta) = std::fs::symlink_metadata(&file) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if meta.gid() != dir_gid {
            chown_paths.push(file.clone());
        }
        if meta.permissions().mode() & 0o0060 != 0o0060 {
            chmod_files.push(file);
        }
    }

    // POSIX/BSD chmod and chown stop option parsing at the first operand, so `--`
    // must precede the mode or owner/group rather than appear before the path.
    let mut commands = Vec::new();
    append_batched_commands(
        &mut commands,
        "chown",
        &format!(":{group_name}"),
        &chown_paths,
    );
    append_batched_commands(&mut commands, "chmod", "g+rwXs", &chmod_dirs);
    append_batched_commands(&mut commands, "chmod", "g+rw", &chmod_files);

    if commands.is_empty() {
        Ok(None)
    } else {
        Ok(Some(RepairPlan {
            config_dir: config_dir.to_path_buf(),
            group_name,
            commands,
        }))
    }
}

#[cfg(unix)]
fn append_batched_commands(
    out: &mut Vec<Vec<OsString>>,
    tool: &str,
    spec: &str,
    paths: &[PathBuf],
) {
    for chunk in paths.chunks(SUDO_BATCH_SIZE) {
        let mut args = Vec::with_capacity(4 + chunk.len());
        args.extend(["--".into(), tool.into(), "--".into(), spec.into()]);
        args.extend(chunk.iter().map(|p| p.as_os_str().to_os_string()));
        out.push(args);
    }
}

pub fn execute_repair_plan(plan: &RepairPlan, cancel: &AtomicBool) -> CommandResult<ProcessOutput> {
    let mut last_output = None;
    for args in &plan.commands {
        let spec = CommandSpec::new("sudo", args.iter().cloned())
            .stdin(Input::Inherit)
            .output(ProcessOutputMode::Inherit);
        let output = crate::command::run(spec, cancel)?;
        if !output.status.success() {
            let _ = outln!("Command exited: {}", output.status);
            return Ok(output);
        }
        last_output = Some(output);
    }
    Ok(last_output.expect("RepairPlan always contains at least one command"))
}

/// On CLI `PermissionDenied`, diagnose group membership or interactively prompt once for `sudo`
/// repair of the exact blocked paths. Returns `Ok(true)` when repair succeeded and caller should retry.
pub fn try_repair_cli(
    config_dir: &Path,
    targets: &[PathBuf],
    err: anyhow::Error,
) -> anyhow::Result<bool> {
    if !is_permission_denied(&err) {
        return Err(err);
    }
    let Some(plan) = plan_targeted_repair(config_dir, targets)? else {
        return Err(err);
    };
    #[cfg(unix)]
    {
        use std::io::IsTerminal;
        if !std::io::stdin().is_terminal() {
            return Err(err);
        }
        if out!(
            "File permissions in '{}' blocked writing. Repair group permissions with sudo now? [Y/n] ",
            plan.config_dir.display()
        )
        .is_err()
        {
            return Err(err);
        }
        let mut input = String::new();
        match std::io::stdin().read_line(&mut input) {
            Ok(0) | Err(_) => return Err(err),
            Ok(_) => {}
        }
        if !confirm_repair(&input) {
            return Err(err);
        }
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let _signals = crate::command::signal_scope(cancel.clone())?;
        let output = execute_repair_plan(&plan, &cancel)?;
        anyhow::ensure!(output.status.success(), "sudo failed: {}", output.status);
        Ok(true)
    }
    #[cfg(not(unix))]
    {
        let _ = plan;
        Err(err)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn confirm_repair_defaults_to_yes_and_accepts_yes_variants() {
        for yes in ["", "\n", "  \r\n", "y", "Y\n", "yes", "YES"] {
            assert!(confirm_repair(yes), "expected true for {yes:?}");
        }
        for no in ["n", "no", "maybe"] {
            assert!(!confirm_repair(no), "expected false for {no:?}");
        }
    }

    #[test]
    fn targeted_plan_rejects_when_user_not_in_dir_group() {
        let dir = TempDir::new("clashtui-perms-group");
        let target = dir.join("config.yaml");
        let err = build_targeted_repair_plan(&dir, &[target], |_| false).unwrap_err();
        assert!(
            err.to_string().contains("current user is not in group"),
            "{err}"
        );
    }

    #[test]
    fn targeted_plan_repairs_only_ancestor_dirs_and_targets_ignoring_unrelated_files_and_symlinks()
    {
        let dir = TempDir::new("clashtui-perms-target");
        let outside = TempDir::new("clashtui-perms-outside");
        let outside_file = outside.join("secret.txt");
        std::fs::write(&outside_file, "secret").unwrap();
        std::fs::set_permissions(&outside_file, std::fs::Permissions::from_mode(0o600)).unwrap();

        // Unrelated 0600 cache.db inside config_dir must NEVER be touched.
        let cache_db = dir.join("cache.db");
        std::fs::write(&cache_db, "bolt").unwrap();
        std::fs::set_permissions(&cache_db, std::fs::Permissions::from_mode(0o600)).unwrap();

        let proxies_dir = dir.join("proxies");
        std::fs::create_dir(&proxies_dir).unwrap();
        std::fs::set_permissions(&proxies_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        let pvd = proxies_dir.join("p1.yaml");
        std::fs::write(&pvd, "proxies: []\n").unwrap();
        std::fs::set_permissions(&pvd, std::fs::Permissions::from_mode(0o644)).unwrap();

        let link = dir.join("link.yaml");
        symlink(&outside_file, &link).unwrap();

        let plan = build_targeted_repair_plan(&dir, &[pvd.clone(), link.clone()], |_| true)
            .unwrap()
            .expect("expected repair plan");

        let dir_cmd = plan
            .commands
            .iter()
            .find(|c| {
                c.get(1).is_some_and(|t| t == "chmod") && c.get(3).is_some_and(|m| m == "g+rwXs")
            })
            .expect("expected dir chmod g+rwXs");
        assert_eq!(dir_cmd[0], "--");
        assert_eq!(dir_cmd[2], "--");
        assert!(dir_cmd[4..].contains(&dir.as_os_str().to_os_string()));
        assert!(dir_cmd[4..].contains(&proxies_dir.as_os_str().to_os_string()));

        let file_cmd = plan
            .commands
            .iter()
            .find(|c| {
                c.get(1).is_some_and(|t| t == "chmod") && c.get(3).is_some_and(|m| m == "g+rw")
            })
            .expect("expected file chmod g+rw");
        assert_eq!(file_cmd[4..], [pvd.as_os_str().to_os_string()]);
        assert!(!file_cmd[4..].contains(&cache_db.as_os_str().to_os_string()));
        assert!(!file_cmd[4..].contains(&link.as_os_str().to_os_string()));

        // Execute the generated host chmod commands to verify BSD/GNU compatibility.
        for cmd in &plan.commands {
            if cmd[1] == "chmod" {
                let status = std::process::Command::new(&cmd[1])
                    .args(&cmd[2..])
                    .status()
                    .unwrap();
                assert!(status.success());
            }
        }
        assert_eq!(
            std::fs::metadata(&proxies_dir)
                .unwrap()
                .permissions()
                .mode()
                & 0o2070,
            0o2070
        );
        assert_eq!(
            std::fs::metadata(&pvd).unwrap().permissions().mode() & 0o0060,
            0o0060
        );
        // cache.db stayed 0600 untouched!
        assert_eq!(
            std::fs::metadata(&cache_db).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn parse_id_g_matches_exact_numeric_gids() {
        assert!(parse_id_g_output("20 12 61 79 80 81\n", 80));
        assert!(!parse_id_g_output("20 12 61 79 800\n", 80));
        assert!(!parse_id_g_output("", 80));
    }
}
