use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
};

pub mod defs {
    pub const CONFIG_FILE: &str = "config.yaml";
    pub const DATA_FILE: &str = "clashtui.db";
    pub const CORE_OVERRIDE_FILE: &str = "core_override_config.yaml";
    pub const CORE_OVERRIDE_SINGBOX_FILE: &str = "core_override_config.json";
    pub const TEMPLATE_PPG_FILE: &str = "template_proxy_providers.yaml";
    pub const THEME_FILE: &str = "theme.yaml";
    pub const PROFILES_DIR: &str = "profiles";
    pub const TEMPLATE_DIR: &str = "templates";
    pub const KEYMAP_FILE: &str = "keymap.yaml";
    pub const PROXY_PROVIDERS_DIR: &str = "proxy-providers";
}

pub struct TempFileGuard(Option<PathBuf>);

impl TempFileGuard {
    pub fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    pub fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Create a new uniquely-named temporary file inside `dir` using `create_new(true)`.
fn create_unique_temp_file(dir: &Path, prefix: &str, suffix: &str) -> Result<(PathBuf, File)> {
    create_unique_temp_file_with_mode(dir, prefix, suffix, None)
}

/// Create a new uniquely-named temporary file inside `dir` restricted to owner-only (`0600`) on Unix.
pub fn create_unique_private_temp_file(
    dir: &Path,
    prefix: &str,
    suffix: &str,
) -> Result<(PathBuf, File)> {
    create_unique_temp_file_with_mode(dir, prefix, suffix, Some(0o600))
}

fn create_unique_temp_file_with_mode(
    dir: &Path,
    prefix: &str,
    suffix: &str,
    #[allow(unused_variables)] unix_mode: Option<u32>,
) -> Result<(PathBuf, File)> {
    for _ in 0..8 {
        let candidate = dir.join(format!("{prefix}{}{suffix}", fastrand::u64(..)));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        if let Some(mode) = unix_mode {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        match opts.open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to create {}", candidate.display()));
            }
        }
    }
    bail!("Failed to allocate temporary file in {}", dir.display())
}

/// Resolve symlink chains without requiring the final target file to exist yet.
fn resolve_write_target(path: &Path) -> Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..32 {
        let is_link =
            std::fs::symlink_metadata(&current).is_ok_and(|meta| meta.file_type().is_symlink());
        if !is_link {
            return Ok(current);
        }
        let target = std::fs::read_link(&current)
            .with_context(|| format!("Failed to read symlink {}", current.display()))?;
        current = if target.is_absolute() {
            target
        } else {
            let base = current.parent().unwrap_or_else(|| Path::new("."));
            std::path::absolute(base.join(target))
                .with_context(|| format!("Failed to resolve symlink {}", current.display()))?
        };
    }
    bail!("Too many levels of symbolic links at {}", path.display())
}

/// Atomically replace `path` with `content`, resolving symlinks and preserving existing permissions.
pub fn atomic_write(path: &Path, content: &[u8]) -> Result<()> {
    use std::io::Write;

    let resolved = resolve_write_target(path)?;
    let target = resolved.as_path();

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create {}", parent.display()))?;
    }

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("clashtui");
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let (temp, mut file) = create_unique_temp_file(parent, &format!(".{file_name}."), ".tmp")
        .with_context(|| format!("Failed to allocate temporary file for {}", target.display()))?;
    let mut cleanup = TempFileGuard::new(temp.clone());
    (|| -> Result<()> {
        if let Ok(metadata) = std::fs::metadata(target) {
            #[cfg(unix)]
            let perms = {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = metadata.permissions();
                // Inside SGID (`g+s`) shared core directories, never strip group read/write
                // when replacing a `0644` file previously written by the core daemon.
                let parent_sgid =
                    std::fs::metadata(parent).is_ok_and(|m| m.permissions().mode() & 0o2000 != 0);
                if parent_sgid {
                    perms.set_mode(perms.mode() | 0o060);
                }
                perms
            };
            #[cfg(not(unix))]
            let perms = metadata.permissions();
            file.set_permissions(perms)?;
        }
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, target)?;
        cleanup.disarm();
        Ok(())
    })()
    .with_context(|| format!("Failed to write {}", target.display()))
}

pub(super) fn read_yaml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let fp = File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
    serde_yml::from_reader(fp).with_context(|| format!("Failed to parse {}", path.display()))
}

pub(super) fn write_yaml_atomic<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    if path.is_dir() {
        bail!("Refusing to overwrite directory {}", path.display());
    }
    let text = serde_yml::to_string(value)
        .with_context(|| format!("Failed to serialize {}", path.display()))?;
    atomic_write(path, text.as_bytes())
}

/// Strip Windows verbatim path prefixes (`\\?\UNC\` and `\\?\`) while preserving native separators.
#[cfg(any(windows, test))]
pub(super) fn strip_windows_verbatim_prefix(raw: &str) -> String {
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.to_owned()
    }
}

pub(super) fn normalize_dir(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        std::fs::create_dir_all(path)
            .with_context(|| format!("Failed to create config directory: {}", path.display()))?;
    }
    ensure!(path.is_dir(), "{} is not a dir", path.display());

    let canonical = path
        .canonicalize()
        .with_context(|| format!("Failed to canonicalize path: {}", path.display()))?;

    #[cfg(windows)]
    let canonical = PathBuf::from(strip_windows_verbatim_prefix(&canonical.to_string_lossy()));

    std::path::absolute(&canonical)
        .with_context(|| format!("{} is not an absolute path", canonical.display()))
}

/// Resolve a config path relative to `root` instead of the process working directory.
pub(super) fn resolve_relative_to(root: &Path, raw: &Path) -> Result<PathBuf> {
    if raw.as_os_str().is_empty() {
        return Ok(PathBuf::new());
    }
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        root.join(raw)
    };
    let abs = std::path::absolute(&joined)
        .with_context(|| format!("Failed to resolve path {}", joined.display()))?;
    #[cfg(windows)]
    let abs = PathBuf::from(strip_windows_verbatim_prefix(&abs.to_string_lossy()));
    Ok(abs)
}

/// Resolve a binary path relative to `root` when it contains a path separator; bare command
/// names such as `"mihomo"` remain unchanged for `PATH` lookup.
pub(super) fn resolve_bin_relative_to(root: &Path, raw: &Path) -> Result<PathBuf> {
    if raw.as_os_str().is_empty() {
        return Ok(PathBuf::new());
    }
    let s = raw.to_string_lossy();
    let has_sep = s.contains('/') || (cfg!(windows) && (s.contains('\\') || s.contains(':')));
    if has_sep {
        resolve_relative_to(root, raw)
    } else {
        Ok(raw.to_path_buf())
    }
}

fn resolve_unix_config_home(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    xdg.filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            home.filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
}

pub(super) fn load_home_dir() -> Result<PathBuf> {
    use std::env;
    let data_dir = env::current_exe()
        .context("Err loading exe_file_path")?
        .parent()
        .context("Err finding exe_dir")?
        .join("data");
    if data_dir.exists() && data_dir.is_dir() {
        // portable mode
        Ok(data_dir)
    } else {
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            resolve_unix_config_home(
                env::var_os("XDG_CONFIG_HOME").as_deref(),
                env::var_os("HOME").as_deref(),
            )
        } else if cfg!(target_os = "windows") {
            env::var_os("APPDATA").map(PathBuf::from)
        } else {
            bail!("Not supported platform")
        }
        .map(|c| c.join("clashtui"))
        .context("failed to load home dir")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_windows_verbatim_prefix_preserves_native_separators() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\C:\Users\Alice\AppData\Roaming\clashtui"),
            r"C:\Users\Alice\AppData\Roaming\clashtui"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\UNC\server\share\clashtui"),
            r"\\server\share\clashtui"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"C:\Users\Alice\clashtui"),
            r"C:\Users\Alice\clashtui"
        );
    }

    #[test]
    fn relative_paths_resolve_against_config_root_not_cwd() {
        let root = crate::test_support::TempDir::new("clashtui-resolve-root");
        let resolved = resolve_relative_to(&root, Path::new("mihomo/config.yaml")).unwrap();
        assert_eq!(resolved, root.join("mihomo/config.yaml"));

        let bin_rel = resolve_bin_relative_to(&root, Path::new("./bin/mihomo")).unwrap();
        assert_eq!(bin_rel, root.join("bin/mihomo"));

        assert_eq!(
            resolve_bin_relative_to(&root, Path::new("mihomo")).unwrap(),
            PathBuf::from("mihomo")
        );
        assert_eq!(
            resolve_bin_relative_to(&root, Path::new("")).unwrap(),
            PathBuf::new()
        );
    }

    #[test]
    fn unix_config_home_prefers_xdg_config_home_and_falls_back_to_home_dot_config() {
        assert_eq!(
            resolve_unix_config_home(Some(OsStr::new("/custom/xdg")), Some(OsStr::new("/home/u"))),
            Some(PathBuf::from("/custom/xdg"))
        );
        assert_eq!(
            resolve_unix_config_home(Some(OsStr::new("")), Some(OsStr::new("/Users/u"))),
            Some(PathBuf::from("/Users/u/.config"))
        );
        assert_eq!(
            resolve_unix_config_home(None, Some(OsStr::new("/Users/u"))),
            Some(PathBuf::from("/Users/u/.config"))
        );
        assert_eq!(resolve_unix_config_home(None, None), None);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_resolves_dangling_symlinks_and_preserves_sgid_group_write() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let root = crate::test_support::TempDir::new("clashtui-atomic-link");
        let target = root.join("real/config.yaml");
        let link = root.join("config-link.yaml");
        symlink("real/config.yaml", &link).unwrap();

        // Dangling target is created on first write through the symlink.
        atomic_write(&link, b"first: 1\n").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "first: 1\n");
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );

        // Inside an SGID shared directory, replacing a 0644 file preserves g+rw (0664).
        let shared = root.join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o2775)).unwrap();
        let daemon_file = shared.join("provider.yaml");
        std::fs::write(&daemon_file, b"old\n").unwrap();
        std::fs::set_permissions(&daemon_file, std::fs::Permissions::from_mode(0o644)).unwrap();

        atomic_write(&daemon_file, b"new\n").unwrap();
        let mode = std::fs::metadata(&daemon_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o664);
    }
}
