use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};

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

/// Atomically replace `path` with `content`, resolving symlinks and preserving existing permissions.
pub fn atomic_write(path: &Path, content: &[u8]) -> Result<()> {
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

pub(super) fn read_yaml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let fp =
        std::fs::File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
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
pub(super) fn resolve_relative_to(root: &Path, raw: &str) -> Result<String> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    let path = Path::new(raw);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let abs = std::path::absolute(&joined)
        .with_context(|| format!("Failed to resolve path {}", joined.display()))?;
    #[cfg(windows)]
    let abs = PathBuf::from(strip_windows_verbatim_prefix(&abs.to_string_lossy()));
    Ok(abs.display().to_string())
}

/// Resolve a binary path relative to `root` when it contains a path separator; bare command
/// names such as `"mihomo"` remain unchanged for `PATH` lookup.
pub(super) fn resolve_bin_relative_to(root: &Path, raw: &str) -> Result<String> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    let has_sep = raw.contains('/') || (cfg!(windows) && (raw.contains('\\') || raw.contains(':')));
    if has_sep {
        resolve_relative_to(root, raw)
    } else {
        Ok(raw.to_owned())
    }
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
        if cfg!(target_os = "linux") {
            env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or(env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        } else if cfg!(target_os = "windows") {
            env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))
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
        let root = std::env::temp_dir().join("clashtui-resolve-root");
        let resolved = resolve_relative_to(&root, "mihomo/config.yaml").unwrap();
        assert_eq!(PathBuf::from(resolved), root.join("mihomo/config.yaml"));

        let bin_rel = resolve_bin_relative_to(&root, "./bin/mihomo").unwrap();
        assert_eq!(PathBuf::from(bin_rel), root.join("bin/mihomo"));

        assert_eq!(resolve_bin_relative_to(&root, "mihomo").unwrap(), "mihomo");
        assert_eq!(resolve_bin_relative_to(&root, "").unwrap(), "");
    }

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
