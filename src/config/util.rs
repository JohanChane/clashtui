use anyhow::{Context, Result, bail};

pub mod defs {
    pub const CONFIG_FILE: &str = "config.yaml";
    pub const DATA_FILE: &str = "clashtui.db";
    pub const CORE_OVERRIDE_FILE: &str = "core_override_config.yaml";
    pub const CORE_OVERRIDE_SINGBOX_FILE: &str = "core_override_config.json";
    #[cfg(feature = "customized-theme")]
    pub const THEME_FILE: &str = "theme.yaml";
    pub const PROFILE_YAMLS_DIR: &str = "profiles";
    pub const PROFILE_JSONS_DIR: &str = "profiles";
    pub const TEMPLATE_DIR: &str = "templates";
    pub const KEYMAP_FILE: &str = "keymap.yaml";
    pub const PROXY_PROVIDERS_DIR: &str = "proxy-providers";
}

/// Atomically replace `path` with `content`, resolving symlinks and preserving existing permissions.
pub fn atomic_write(path: &std::path::Path, content: &[u8]) -> Result<()> {
    use std::io::Write;

    let resolved;
    let target = if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
    {
        resolved = std::fs::canonicalize(path)
            .with_context(|| format!("Failed to resolve {}", path.display()))?;
        resolved.as_path()
    } else {
        path
    };

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create {}", parent.display()))?;
    }

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("clashtui");
    let mut created = None;
    for _ in 0..8 {
        let candidate = target.with_file_name(format!(".{file_name}.{}.tmp", fastrand::u64(..)));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to create {}", candidate.display()));
            }
        }
    }
    let (temp, mut file) = created.ok_or_else(|| {
        anyhow::anyhow!("Failed to allocate temporary file for {}", target.display())
    })?;
    let result = (|| -> Result<()> {
        if let Ok(metadata) = std::fs::metadata(target) {
            file.set_permissions(metadata.permissions())?;
        }
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, target)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.with_context(|| format!("Failed to write {}", target.display()))
}

pub(super) fn load_home_dir() -> Result<std::path::PathBuf> {
    use std::{env, path};
    let data_dir = env::current_exe()
        .context("Err loading exe_file_path")?
        .parent()
        .context("Err finding exe_dir")?
        .join("data");
    if data_dir.exists() && data_dir.is_dir() {
        // portable mode
        Ok(data_dir)
    } else {
        if cfg!(target_os = "linux") {
            env::var_os("XDG_CONFIG_HOME")
                .map(path::PathBuf::from)
                .or(env::var_os("HOME").map(|h| path::PathBuf::from(h).join(".config")))
        } else if cfg!(target_os = "windows") {
            env::var_os("APPDATA").map(path::PathBuf::from)
        } else if cfg!(target_os = "macos") {
            env::var_os("HOME").map(|h| path::PathBuf::from(h).join(".config"))
        } else {
            bail!("Not supported platform")
        }
        .map(|c| c.join("clashtui"))
        .context("failed to load home dir")
    }
}

#[cfg(target_family = "unix")]
pub fn check_startup_perms() {
    use std::io::{IsTerminal, Write};

    if !std::io::stdin().is_terminal() {
        return;
    }

    for core in crate::config::CoreType::ALL {
        let dir_str = &crate::config::CONFIG.cfg_file.section(core).core.config_dir;
        if dir_str.is_empty() {
            continue;
        }
        let dir = std::path::Path::new(dir_str);
        if !dir.exists() {
            continue;
        }
        if has_write_access(dir) {
            continue;
        }

        print!(
            "File permissions in '{}' need repair. Fix now? [Y/n] ",
            dir.display()
        );
        let _ = std::io::stdout().flush();
        let mut input = String::new();
        let _ = std::io::stdin().read_line(&mut input);

        if input.trim().to_lowercase().as_str() != "y" {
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
            eprintln!("Error: {}", e);
            use std::io::Read;
            print!("Press Enter to continue...");
            let _ = std::io::stdout().flush();
            let _ = std::io::stdin().read(&mut [0u8]);
        }
    }
}

/// Check the effective user's real access, independent of the service scope.
#[cfg(target_family = "unix")]
fn has_write_access(path: &std::path::Path) -> bool {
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
#[cfg(not(target_family = "unix"))]
pub fn check_startup_perms() {}

macro_rules! load_save {
    ($id:ident, $name:expr) => {
        impl $id {
            pub fn to_file(&self) -> Result<()> {
                let path = DATA_DIR.get().unwrap().join($name);
                let fp = std::fs::File::create(&path)
                    .with_context(|| format!("Failed to create {}", path.display()))?;
                serde_yml::to_writer(fp, &self)
                    .with_context(|| format!("Failed to write {}", path.display()))
            }
        }
        load_save!($id, $name, no_save);
    };
    ($id:ident, $name:expr, no_save) => {
        impl $id {
            pub fn from_file() -> Result<Self> {
                let path = DATA_DIR.get().unwrap().join($name);
                let fp = std::fs::File::open(&path)
                    .with_context(|| format!("Failed to open {}", path.display()))?;
                serde_yml::from_reader(fp)
                    .with_context(|| format!("Failed to parse {}", path.display()))
            }
        }
    };
    ($id:ident, $name:expr, no_save, $subdir:expr) => {
        impl $id {
            pub fn from_file() -> Result<Self> {
                let path = DATA_DIR.get().unwrap().join($subdir).join($name);
                let fp = std::fs::File::open(&path)
                    .with_context(|| format!("Failed to open {}", path.display()))?;
                serde_yml::from_reader(fp)
                    .with_context(|| format!("Failed to parse {}", path.display()))
            }
        }
    };
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    #[test]
    fn load_home_dir_macos_uses_home_dot_config() {
        // When not in portable mode, macOS uses $HOME/.config/clashtui
        let exe_dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let portable_data = exe_dir.join("data");
        if portable_data.exists() && portable_data.is_dir() {
            eprintln!("skipping: portable data dir exists at {:?}", portable_data);
            return;
        }
        let result = super::load_home_dir().unwrap();
        assert!(
            result.ends_with(".config/clashtui"),
            "expected path ending with .config/clashtui, got: {result:?}"
        );
    }
}

#[cfg(unix)]
use {
    nix::unistd::{Gid, Group},
    std::{
        os::unix::fs::{MetadataExt, PermissionsExt},
        path::{Path, PathBuf},
    },
};
#[cfg(unix)]
fn find_files_not_group_writable(dir: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();

    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                result.extend(find_files_not_group_writable(&path));
            }
            if let Ok(metadata) = entry.metadata()
                && metadata.permissions().mode() & 0o0020 == 0
            {
                result.push(path);
            }
        }
    }

    if let Ok(metadata) = std::fs::metadata(dir)
        && metadata.permissions().mode() & 0o0020 == 0
    {
        result.push(dir.to_path_buf());
    }

    result
}

#[cfg(unix)]
fn find_files_not_in_group(dir: &Path, group_name: &str) -> Vec<PathBuf> {
    let mut result = Vec::new();

    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                result.extend(find_files_not_in_group(&path, group_name));
            }
            if let Ok(metadata) = entry.metadata()
                && let Some(group) = Group::from_gid(Gid::from_raw(metadata.gid()))
                    .ok()
                    .flatten()
                && group.name != group_name
            {
                result.push(path);
            }
        }
    }

    if let Ok(metadata) = std::fs::metadata(dir)
        && let Some(group) = Group::from_gid(Gid::from_raw(metadata.gid()))
            .ok()
            .flatten()
        && group.name != group_name
    {
        result.push(dir.to_path_buf());
    }

    result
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
    for path in find_files_not_in_group(dir, group_name) {
        commands.push(vec![
            "--".into(),
            "chown".into(),
            "--".into(),
            format!(":{group_name}").into(),
            path.into(),
        ]);
    }
    for path in find_files_not_group_writable(dir) {
        commands.push(vec![
            "--".into(),
            "chmod".into(),
            "--".into(),
            "g+w".into(),
            path.into(),
        ]);
    }
    commands
}

#[cfg(unix)]
fn repair_file_permissions(
    dir: &Path,
    group_name: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    for args in repair_sudo_commands(dir, group_name) {
        let status = crate::command::inherit(std::ffi::OsStr::new("sudo"), &args, cancel)?;
        println!("Command exited: {status}");
        anyhow::ensure!(status.success(), "sudo failed: {status}");
    }
    Ok(())
}
#[cfg(all(test, unix))]
mod permission_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn make_temp_dir() -> (PathBuf, impl Drop) {
        let path = std::env::temp_dir().join(format!(
            "clashtui_test_{}_{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir(&path).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        (path.clone(), Cleanup(path))
    }

    #[test]
    fn test_find_files_not_group_writable_all_writable() {
        let (dir, _cleanup) = make_temp_dir();
        let file = dir.join("foo.txt");
        std::fs::write(&file, "bar").unwrap();
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        perms.set_mode(0o0660);
        std::fs::set_permissions(&file, perms).unwrap();

        let result = find_files_not_group_writable(&dir);
        // The file with group-write should NOT be in the result
        assert!(
            !result.contains(&file),
            "file with group-write should not be in result: {result:?}"
        );
    }

    #[test]
    fn test_find_files_not_group_writable_nested() {
        let (dir, _cleanup) = make_temp_dir();

        let sub = dir.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let file1 = dir.join("a.txt");
        let file2 = sub.join("b.txt");
        std::fs::write(&file1, "a").unwrap();
        std::fs::write(&file2, "b").unwrap();

        // Only set permissions on files (not dirs) to avoid PermissionDenied on macOS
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
    fn repair_commands_place_option_terminator_before_mode_and_work_with_host_chmod() {
        let (dir, _cleanup) = make_temp_dir();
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
        let chown_file = commands
            .iter()
            .find(|args| {
                args.get(1).is_some_and(|p| p == "chown")
                    && args.last() == Some(&file.as_os_str().to_os_string())
            })
            .expect("expected chown for mismatched group");
        assert_eq!(
            chown_file,
            &vec![
                std::ffi::OsString::from("--"),
                "chown".into(),
                "--".into(),
                ":nonexistent_group_for_arg_check".into(),
                file.as_os_str().to_os_string(),
            ]
        );
        let chmod_file = commands
            .iter()
            .find(|args| {
                args.get(1).is_some_and(|p| p == "chmod")
                    && args.last() == Some(&file.as_os_str().to_os_string())
            })
            .expect("expected chmod g+w for non-group-writable file");
        assert_eq!(chmod_file[2], "--");
        assert_eq!(chmod_file[3], "g+w");

        let status = std::process::Command::new(&chmod_file[1])
            .args(&chmod_file[2..])
            .status()
            .unwrap();
        assert!(status.success(), "host chmod failed: {status}");
        assert_ne!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o0020,
            0
        );
    }
}
