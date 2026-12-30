//! Startup permission checks and interactive `sudo` repair for Unix core config directories.

#[cfg(unix)]
use {
    anyhow::Result,
    nix::unistd::{Gid, Group},
    std::{
        os::unix::fs::{MetadataExt, PermissionsExt},
        path::{Path, PathBuf},
    },
};

#[cfg(unix)]
const SUDO_BATCH_SIZE: usize = 256;

#[cfg(unix)]
fn confirm_repair(input: &str) -> bool {
    matches!(input.trim().to_ascii_lowercase().as_str(), "" | "y" | "yes")
}

#[cfg(unix)]
pub fn check_startup_perms() {
    use std::io::{IsTerminal, Write};

    if !std::io::stdin().is_terminal() {
        return;
    }

    for core in crate::config::CoreType::ALL {
        let dir = &crate::config::CONFIG.cfg_file.section(core).core.config_dir;
        if dir.as_os_str().is_empty() || !dir.exists() || has_write_access(dir) {
            continue;
        }

        {
            let mut out = std::io::stdout().lock();
            if write!(
                out,
                "File permissions in '{}' need repair. Fix now? [Y/n] ",
                dir.display()
            )
            .and_then(|()| out.flush())
            .is_err()
            {
                return;
            }
        }
        let mut input = String::new();
        match std::io::stdin().read_line(&mut input) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }

        if !confirm_repair(&input) {
            continue;
        }

        let Some(group) = get_dir_group_name(dir) else {
            continue;
        };

        if let Err(e) = (|| -> Result<()> {
            let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let _signals = crate::command::signal_scope(cancel.clone())?;
            repair_file_permissions(dir, &group, &cancel)
        })() {
            let _ = writeln!(
                std::io::stderr().lock(),
                "Error: {}",
                crate::command::format_error(&e)
            );
            let mut out = std::io::stdout().lock();
            if write!(out, "Press Enter to continue...")
                .and_then(|()| out.flush())
                .is_err()
            {
                return;
            }
            drop(out);
            let _ = std::io::stdin().read_line(&mut String::new());
        }
    }
}

#[cfg(not(unix))]
pub fn check_startup_perms() {}

/// Check the effective user's real access, independent of the service scope.
#[cfg(unix)]
fn has_write_access(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let symlink = metadata.is_symlink();
    let metadata = if symlink {
        let Ok(target) = std::fs::metadata(path) else {
            return false;
        };
        target
    } else {
        metadata
    };
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mode = libc::R_OK | libc::W_OK | if metadata.is_dir() { libc::X_OK } else { 0 };
    if unsafe { libc::faccessat(libc::AT_FDCWD, name.as_ptr(), mode, libc::AT_EACCESS) } != 0 {
        return false;
    }
    if metadata.is_dir() && !symlink {
        let Ok(entries) = std::fs::read_dir(path) else {
            return false;
        };
        entries
            .into_iter()
            .all(|entry| entry.is_ok_and(|entry| has_write_access(&entry.path())))
    } else {
        true
    }
}

#[cfg(unix)]
fn collect_non_symlink_entries(dir: &Path, out: &mut Vec<(PathBuf, std::fs::Metadata)>) {
    let Ok(dir_meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if dir_meta.file_type().is_symlink() {
        return;
    }

    if dir_meta.is_dir()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                collect_non_symlink_entries(&path, out);
            } else {
                out.push((path, meta));
            }
        }
    }

    out.push((dir.to_path_buf(), dir_meta));
}

#[cfg(unix)]
fn find_files_not_group_writable(dir: &Path) -> Vec<PathBuf> {
    let mut entries = Vec::new();
    collect_non_symlink_entries(dir, &mut entries);
    entries
        .into_iter()
        .filter(|(_, meta)| meta.permissions().mode() & 0o0020 == 0)
        .map(|(path, _)| path)
        .collect()
}

#[cfg(unix)]
fn find_files_not_in_group(dir: &Path, group_name: &str) -> Vec<PathBuf> {
    let mut entries = Vec::new();
    collect_non_symlink_entries(dir, &mut entries);
    entries
        .into_iter()
        .filter(|(_, meta)| {
            Group::from_gid(Gid::from_raw(meta.gid()))
                .ok()
                .flatten()
                .is_some_and(|group| group.name != group_name)
        })
        .map(|(path, _)| path)
        .collect()
}

#[cfg(unix)]
fn get_dir_group_name(dir: &Path) -> Option<String> {
    let metadata = std::fs::metadata(dir).ok()?;
    Group::from_gid(Gid::from_raw(metadata.gid()))
        .ok()
        .flatten()
        .map(|g| g.name)
}

#[cfg(unix)]
fn repair_sudo_commands(dir: &Path, group_name: &str) -> Vec<Vec<std::ffi::OsString>> {
    // POSIX/BSD chmod and chown stop option parsing at the first operand, so `--`
    // must precede the mode or owner/group rather than appear before the path.
    let mut commands = vec![vec![
        "--".into(),
        "chmod".into(),
        "--".into(),
        "g+s".into(),
        dir.into(),
    ]];
    let not_in_group = find_files_not_in_group(dir, group_name);
    for chunk in not_in_group.chunks(SUDO_BATCH_SIZE) {
        let mut args = Vec::with_capacity(4 + chunk.len());
        args.extend([
            "--".into(),
            "chown".into(),
            "--".into(),
            format!(":{group_name}").into(),
        ]);
        args.extend(chunk.iter().map(|path| path.as_os_str().to_os_string()));
        commands.push(args);
    }
    let not_group_writable = find_files_not_group_writable(dir);
    for chunk in not_group_writable.chunks(SUDO_BATCH_SIZE) {
        let mut args = Vec::with_capacity(4 + chunk.len());
        args.extend(["--".into(), "chmod".into(), "--".into(), "g+w".into()]);
        args.extend(chunk.iter().map(|path| path.as_os_str().to_os_string()));
        commands.push(args);
    }
    commands
}

#[cfg(unix)]
fn repair_file_permissions(
    dir: &Path,
    group_name: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    use std::io::Write;
    for args in repair_sudo_commands(dir, group_name) {
        let status = crate::command::inherit(std::ffi::OsStr::new("sudo"), &args, cancel)?;
        let _ = writeln!(std::io::stdout().lock(), "Command exited: {status}");
        anyhow::ensure!(status.success(), "sudo failed: {status}");
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn test_find_files_not_group_writable_all_writable() {
        let dir = TempDir::new("clashtui-perms");
        let file = dir.join("foo.txt");
        std::fs::write(&file, "bar").unwrap();
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        perms.set_mode(0o0660);
        std::fs::set_permissions(&file, perms).unwrap();

        let result = find_files_not_group_writable(&dir);
        assert!(
            !result.contains(&file),
            "file with group-write should not be in result: {result:?}"
        );
    }

    #[test]
    fn test_find_files_not_group_writable_nested() {
        let dir = TempDir::new("clashtui-perms");

        let sub = dir.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let file1 = dir.join("a.txt");
        let file2 = sub.join("b.txt");
        std::fs::write(&file1, "a").unwrap();
        std::fs::write(&file2, "b").unwrap();

        for p in [&file1, &file2] {
            let mut perms = std::fs::metadata(p).unwrap().permissions();
            perms.set_mode(0o0644);
            std::fs::set_permissions(p, perms).unwrap();
        }

        let result = find_files_not_group_writable(&dir);
        assert!(
            result.contains(&file1),
            "file1 should be in result: {result:?}"
        );
        assert!(
            result.contains(&file2),
            "file2 should be in result: {result:?}"
        );
    }

    #[test]
    fn confirm_repair_defaults_to_yes_and_accepts_yes_variants() {
        assert!(confirm_repair(""));
        assert!(confirm_repair("\n"));
        assert!(confirm_repair("  \r\n"));
        assert!(confirm_repair("y"));
        assert!(confirm_repair("Y\n"));
        assert!(confirm_repair("yes"));
        assert!(confirm_repair("YES"));
        assert!(!confirm_repair("n"));
        assert!(!confirm_repair("no"));
        assert!(!confirm_repair("maybe"));
    }

    #[test]
    fn repair_skips_symlinks_and_batches_paths() {
        use std::os::unix::fs::symlink;

        let dir = TempDir::new("clashtui-perms");
        let outside = TempDir::new("clashtui-perms");
        let outside_file = outside.join("secret.txt");
        std::fs::write(&outside_file, "outside").unwrap();
        let mut perms = std::fs::metadata(&outside_file).unwrap().permissions();
        perms.set_mode(0o0600);
        std::fs::set_permissions(&outside_file, perms).unwrap();

        let file1 = dir.join("a.txt");
        let file2 = dir.join("b.txt");
        for p in [&file1, &file2] {
            std::fs::write(p, "data").unwrap();
            let mut p_perms = std::fs::metadata(p).unwrap().permissions();
            p_perms.set_mode(0o0644);
            std::fs::set_permissions(p, p_perms).unwrap();
        }
        let file_link = dir.join("link_file");
        let dir_link = dir.join("link_dir");
        symlink(&outside_file, &file_link).unwrap();
        symlink(&outside, &dir_link).unwrap();

        let not_writable = find_files_not_group_writable(&dir);
        assert!(not_writable.contains(&file1));
        assert!(not_writable.contains(&file2));
        assert!(!not_writable.contains(&file_link));
        assert!(!not_writable.contains(&dir_link));
        assert!(!not_writable.contains(&outside_file));

        let commands = repair_sudo_commands(&dir, "nonexistent_group_for_arg_check");
        let chown_cmds: Vec<_> = commands
            .iter()
            .filter(|args| args.get(1).is_some_and(|p| p == "chown"))
            .collect();
        let chmod_gw_cmds: Vec<_> = commands
            .iter()
            .filter(|args| {
                args.get(1).is_some_and(|p| p == "chmod") && args.get(3).is_some_and(|m| m == "g+w")
            })
            .collect();
        assert_eq!(chown_cmds.len(), 1, "expected single batched chown");
        assert_eq!(chmod_gw_cmds.len(), 1, "expected single batched chmod g+w");
        assert!(chown_cmds[0][4..].contains(&file1.as_os_str().to_os_string()));
        assert!(chown_cmds[0][4..].contains(&file2.as_os_str().to_os_string()));
        assert!(chmod_gw_cmds[0][4..].contains(&file1.as_os_str().to_os_string()));
        assert!(chmod_gw_cmds[0][4..].contains(&file2.as_os_str().to_os_string()));
    }

    #[test]
    fn repair_commands_place_option_terminator_before_mode_and_work_with_host_chmod() {
        let dir = TempDir::new("clashtui-perms");
        let file = dir.join("cache.db");
        std::fs::write(&file, "db").unwrap();
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        perms.set_mode(0o0644);
        std::fs::set_permissions(&file, perms).unwrap();

        let commands = repair_sudo_commands(&dir, "nonexistent_group_for_arg_check");
        assert_eq!(
            commands[0],
            vec![
                std::ffi::OsString::from("--"),
                "chmod".into(),
                "--".into(),
                "g+s".into(),
                dir.as_os_str().to_os_string(),
            ]
        );
        let chown_cmd = commands
            .iter()
            .find(|args| {
                args.get(1).is_some_and(|p| p == "chown")
                    && args[4..].contains(&file.as_os_str().to_os_string())
            })
            .expect("expected chown for mismatched group");
        assert_eq!(chown_cmd[0], "--");
        assert_eq!(chown_cmd[1], "chown");
        assert_eq!(chown_cmd[2], "--");
        assert_eq!(chown_cmd[3], ":nonexistent_group_for_arg_check");

        let chmod_cmd = commands
            .iter()
            .find(|args| {
                args.get(1).is_some_and(|p| p == "chmod")
                    && args.get(3).is_some_and(|m| m == "g+w")
                    && args[4..].contains(&file.as_os_str().to_os_string())
            })
            .expect("expected chmod g+w for non-group-writable file");
        assert_eq!(chmod_cmd[2], "--");
        assert_eq!(chmod_cmd[3], "g+w");

        let status = std::process::Command::new(&chmod_cmd[1])
            .args(&chmod_cmd[2..])
            .status()
            .unwrap();
        assert!(status.success(), "host chmod failed: {status}");
        assert_ne!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o0020,
            0
        );
    }
}
