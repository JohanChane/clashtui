//! under the data folder:
//! * [`BasicInfo`] mihomo/core_override_config.yaml
//! * [`ProfileManager`] clashtui.db
//! * [`log`] clashtui.log
//! * [`ConfigFile`] config.yaml
//! * `Folder` mihomo/profiles/
//! * `Folder` mihomo/templates/
//! * `Folder` sing-box/profiles/
//! * `Folder` sing-box/templates/
//! * `Folder` sing-box/proxy-providers/

use anyhow::{Context, Result, ensure};
use core::*;
use database::*;
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    sync::{Mutex, OnceLock},
};
use util::*;

mod core;
#[macro_use]
mod util;

pub use core::CoreType;
pub use util::{atomic_write, check_startup_perms};
pub mod database;
pub mod singbox;

/// Load using [init]
pub const CONFIG: Wrapper = Wrapper;

static CORE_MISMATCH: AtomicBool = AtomicBool::new(false);

/// API-layer guard. CoreMonitor is the only writer: true while status is Mismatch.
pub fn set_core_mismatch(mismatch: bool) {
    CORE_MISMATCH.store(mismatch, Ordering::Release);
}

/// True when the running core does not match the configured core type.
/// Tabs should skip displaying API data when this returns true.
pub fn is_core_mismatch() -> bool {
    CORE_MISMATCH.load(Ordering::Acquire)
}

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
static _CONFIG: OnceLock<Config> = OnceLock::new();

/// Wrapper around [Config], only purpose is to deref as [Config].
///
/// Do Not use it directly
pub struct Wrapper;

impl std::ops::Deref for Wrapper {
    type Target = Config;

    fn deref(&self) -> &Self::Target {
        _CONFIG.get().expect("uninited")
    }
}

/// Do Not use it directly, use [CONFIG] instead
pub struct Config {
    pub cfg_file: ConfigFile,
    pub data: Mutex<ProfileManager>,
    pub external_controller: String,
    pub proxy_addr: String,
    pub secret: Option<String>,
    pub global_ua: Option<String>,
    pub singbox_external_controller: String,
    pub singbox_secret: Option<String>,
}

impl Config {
    fn load() -> Result<Self> {
        let mut cfg_file = ConfigFile::from_file()?;
        let basic_info = BasicInfo::from_file()?;
        let data: Mutex<ProfileManager> = ProfileManager::from_file()?.into();

        for core in CoreType::ALL {
            let paths = &mut cfg_file.section_mut(core).core;
            if !paths.config_path.is_empty() {
                paths.config_path = std::path::absolute(PathBuf::from(&paths.config_path))
                    .with_context(|| format!("Failed to resolve {core} config_path"))?
                    .display()
                    .to_string();
            }
            if !paths.config_dir.is_empty() {
                paths.config_dir = std::path::absolute(PathBuf::from(&paths.config_dir))
                    .with_context(|| format!("Failed to resolve {core} config_dir"))?
                    .display()
                    .to_string();
            }
        }

        let (singbox_controller, singbox_secret) = {
            let mut secret = None;
            let controller = load_basic_singbox()
                .ok()
                .and_then(|v| {
                    let clash_api = v.get("experimental")?.get("clash_api")?;
                    let controller = clash_api.get("external_controller")?.as_str()?.to_owned();
                    secret = clash_api
                        .get("secret")
                        .and_then(|s| s.as_str())
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                    Some(
                        controller
                            .strip_prefix("http://")
                            .map_or(controller.clone(), ToOwned::to_owned),
                    )
                })
                .unwrap_or_else(|| "127.0.0.1:9090".to_owned());
            let url = if controller.starts_with("http") {
                controller
            } else {
                format!("http://{controller}")
            };
            (url, secret)
        };
        Ok(Self {
            cfg_file,
            data,
            external_controller: basic_info.get_external_controller(),
            proxy_addr: basic_info
                .get_proxy_addr()
                .context("Failed to determine proxy port")?,
            secret: basic_info.secret.filter(|s| !s.is_empty()),
            global_ua: basic_info.global_ua,
            singbox_external_controller: singbox_controller,
            singbox_secret,
        })
    }

    pub fn core_type(&self) -> CoreType {
        self.data.lock().unwrap().core_type
    }

    pub fn save(&self) -> Result<()> {
        self.data.lock().unwrap().to_file()
    }

    pub fn controller(&self, core: CoreType) -> &str {
        match core {
            CoreType::Mihomo => &self.external_controller,
            CoreType::Singbox => &self.singbox_external_controller,
        }
    }

    pub fn secret(&self, core: CoreType) -> Option<&str> {
        match core {
            CoreType::Mihomo => self.secret.as_deref(),
            CoreType::Singbox => self.singbox_secret.as_deref(),
        }
    }

    pub fn controller_for_core(&self) -> &str {
        self.controller(self.core_type())
    }

    pub fn secret_for_core(&self) -> Option<&str> {
        self.secret(self.core_type())
    }
}

pub fn init(base_path: Option<PathBuf>) -> Result<()> {
    let config_root = {
        let path = match base_path {
            Some(path) => path,
            None => load_home_dir()?,
        };
        if !path.exists() {
            std::fs::create_dir_all(&path).with_context(|| {
                format!("Failed to create config directory: {}", path.display())
            })?;
        }
        ensure!(path.is_dir(), "{} is not a dir", path.display());

        let path = path
            .canonicalize()
            .with_context(|| format!("Failed to canonicalize path: {}", path.display()))?;
        std::path::absolute(&path)
            .with_context(|| format!("{} is not an absolute path", path.display()))?
    };

    let is_first_run = !config_root.join(defs::CONFIG_FILE).exists();

    for core in CoreType::ALL {
        std::fs::create_dir_all(core_subdir(&config_root, core))
            .with_context(|| format!("Failed to create {core} data directory"))?;
    }

    if DATA_DIR.set(config_root).is_err() {
        unreachable!("init twice")
    }

    if is_first_run {
        init_config()?;
    }

    // Fill in files that may be missing from partial setups.
    {
        use std::fs;
        let path = DATA_DIR.get().unwrap();

        let mihomo_override = core_subdir(path, CoreType::Mihomo).join(defs::CORE_OVERRIDE_FILE);
        if !mihomo_override.exists() {
            fs::write(&mihomo_override, BasicInfo::DEFAULT)
                .with_context(|| format!("Failed to write {}", mihomo_override.display()))?;
        }
        let singbox_override =
            core_subdir(path, CoreType::Singbox).join(defs::CORE_OVERRIDE_SINGBOX_FILE);
        if !singbox_override.exists() {
            fs::write(&singbox_override, DEFAULT_SINGBOX_BASIC_CONFIG)
                .with_context(|| format!("Failed to write {}", singbox_override.display()))?;
        }
        let db = path.join(defs::DATA_FILE);
        if !db.exists() {
            ProfileManager::default().to_file()?;
        }
    }

    if _CONFIG.set(Config::load()?).is_err() {
        unreachable!("init twice")
    }

    Ok(())
}

pub fn init_config() -> Result<()> {
    use std::fs;

    let path = DATA_DIR.get().expect("DATA_DIR initialized");
    let mihomo = core_subdir(path, CoreType::Mihomo);
    let singbox = core_subdir(path, CoreType::Singbox);

    fs::create_dir_all(&mihomo)?;
    fs::create_dir_all(&singbox)?;

    fs::write(mihomo.join(defs::CORE_OVERRIDE_FILE), BasicInfo::DEFAULT)?;
    fs::write(
        singbox.join(defs::CORE_OVERRIDE_SINGBOX_FILE),
        DEFAULT_SINGBOX_BASIC_CONFIG,
    )?;
    const DEFAULT_TEMPLATE_PPG: &str =
        include_str!("../contrib/default_configs/template_proxy_providers.yaml");
    fs::write(
        mihomo.join("template_proxy_providers.yaml"),
        DEFAULT_TEMPLATE_PPG,
    )?;
    fs::write(
        singbox.join("template_proxy_providers.yaml"),
        DEFAULT_TEMPLATE_PPG,
    )?;
    ConfigFile::default().to_file()?;
    ProfileManager::default().to_file()?;
    crate::tui::keymap_init()?;

    fs::create_dir(mihomo.join(defs::TEMPLATE_DIR))?;
    fs::create_dir(mihomo.join(defs::PROFILE_YAMLS_DIR))?;
    fs::create_dir(singbox.join(defs::TEMPLATE_DIR))?;
    fs::create_dir(singbox.join(defs::PROFILE_JSONS_DIR))?;
    fs::create_dir(singbox.join(defs::PROXY_PROVIDERS_DIR))?;

    Ok(())
}

fn core_subdir(base: &Path, core_type: CoreType) -> PathBuf {
    base.join(core_type.dir_name())
}

#[cfg(feature = "customized-theme")]
pub fn theme_path() -> PathBuf {
    DATA_DIR.get().unwrap().join(defs::THEME_FILE)
}
fn mihomo_dir() -> PathBuf {
    core_data_dir(CoreType::Mihomo)
}
fn singbox_dir() -> PathBuf {
    core_data_dir(CoreType::Singbox)
}
pub fn config_dir_path() -> PathBuf {
    DATA_DIR.get().unwrap().clone()
}
pub fn core_data_dir(core_type: CoreType) -> PathBuf {
    core_subdir(DATA_DIR.get().unwrap(), core_type)
}
pub fn template_path() -> PathBuf {
    mihomo_dir().join(defs::TEMPLATE_DIR)
}
pub fn singbox_template_path() -> PathBuf {
    singbox_dir().join(defs::TEMPLATE_DIR)
}
pub fn profile_yamls_path() -> PathBuf {
    mihomo_dir().join(defs::PROFILE_YAMLS_DIR)
}
pub fn profile_jsons_path() -> PathBuf {
    singbox_dir().join(defs::PROFILE_JSONS_DIR)
}
pub fn singbox_proxy_providers_path() -> PathBuf {
    singbox_dir().join(defs::PROXY_PROVIDERS_DIR)
}
pub fn singbox_core_override_path() -> PathBuf {
    singbox_dir().join(defs::CORE_OVERRIDE_SINGBOX_FILE)
}
pub fn load_basic() -> anyhow::Result<serde_yml::Mapping> {
    let fp = std::fs::File::open(mihomo_dir().join(defs::CORE_OVERRIDE_FILE))?;
    serde_yml::from_reader(fp).map_err(Into::into)
}
pub fn load_basic_singbox() -> anyhow::Result<serde_json::Value> {
    let fp = std::fs::File::open(singbox_dir().join(defs::CORE_OVERRIDE_SINGBOX_FILE))?;
    serde_json::from_reader(fp).map_err(Into::into)
}
pub const DEFAULT_SINGBOX_BASIC_CONFIG: &str =
    include_str!("../contrib/default_configs/sing-box/core_override_config_no_tun.json");

pub fn keymap_path() -> PathBuf {
    DATA_DIR.get().unwrap().join(defs::KEYMAP_FILE)
}

load_save!(BasicInfo, defs::CORE_OVERRIDE_FILE, no_save, "mihomo");
load_save!(ConfigFile, defs::CONFIG_FILE);
load_save!(ProfileManager, defs::DATA_FILE, no_save);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_mismatch_flag_toggle() {
        assert!(!is_core_mismatch());
        set_core_mismatch(true);
        assert!(is_core_mismatch());
        set_core_mismatch(false);
        assert!(!is_core_mismatch());
    }

    #[test]
    fn core_subdir_uses_expected_directory_names() {
        let base = Path::new("/tmp/clashtui");
        assert_eq!(
            core_subdir(base, CoreType::Mihomo),
            PathBuf::from("/tmp/clashtui/mihomo")
        );
        assert_eq!(
            core_subdir(base, CoreType::Singbox),
            PathBuf::from("/tmp/clashtui/sing-box")
        );
    }
}
