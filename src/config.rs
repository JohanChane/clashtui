//! Under the data folder:
//! * [`MihomoOverride`] `mihomo/core_override_config.yaml`
//! * `sing-box/core_override_config.json`
//! * [`ProfileManager`] `clashtui.db`
//! * `clashtui.log`
//! * [`ConfigFile`] `config.yaml`
//! * `mihomo/profiles/`, `mihomo/templates/`
//! * `sing-box/profiles/`, `sing-box/templates/`, `sing-box/proxy-providers/`

use anyhow::{Context, Result, ensure};
use core::*;
use database::*;
use fs::*;
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

mod core;
#[macro_use]
mod fs;

pub use core::{CoreSection, CoreType};
pub use fs::atomic_write;
pub mod database;
pub mod singbox;

/// Load using [`init`].
pub const CONFIG: Wrapper = Wrapper;

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
static _CONFIG: OnceLock<Config> = OnceLock::new();

/// Wrapper around [`Config`], only purpose is to deref as [`Config`].
///
/// Do not use it directly.
pub struct Wrapper;

impl std::ops::Deref for Wrapper {
    type Target = Config;

    fn deref(&self) -> &Self::Target {
        _CONFIG.get().expect("uninited")
    }
}

struct CoreEndpoint {
    controller: String,
    secret: Option<String>,
    proxy_addr: Option<String>,
}

/// Do not use directly; use [`CONFIG`] instead.
pub struct Config {
    pub cfg_file: ConfigFile,
    pub data: Mutex<ProfileManager>,
    core_type: AtomicU8,
    endpoints: [CoreEndpoint; 2],
    pub global_ua: Option<String>,
}

impl Config {
    fn load() -> Result<Self> {
        let mut cfg_file = ConfigFile::from_file()?;
        let mihomo_override = MihomoOverride::from_file()?;
        let pm = ProfileManager::from_file()?;
        let initial_core = pm.core_type.index() as u8;
        let data: Mutex<ProfileManager> = pm.into();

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

        let mihomo_endpoint = CoreEndpoint {
            controller: mihomo_override.external_controller(),
            secret: mihomo_override.secret.clone().filter(|s| !s.is_empty()),
            proxy_addr: mihomo_override.proxy_addr(),
        };

        let singbox_endpoint = {
            let override_json = load_singbox_override().ok();
            let mut secret = None;
            let controller = override_json
                .as_ref()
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
            let controller = if controller.starts_with("http") {
                controller
            } else {
                format!("http://{controller}")
            };
            let proxy_addr = override_json
                .as_ref()
                .and_then(|v| singbox::proxy_addr(&singbox::parse_inbounds(v)))
                .or_else(|| {
                    let path = &cfg_file.singbox.core.config_path;
                    (!path.is_empty())
                        .then(|| singbox::load_inbounds(Path::new(path)).ok())
                        .flatten()
                        .and_then(|inbounds| singbox::proxy_addr(&inbounds))
                });
            CoreEndpoint {
                controller,
                secret,
                proxy_addr,
            }
        };

        Ok(Self {
            cfg_file,
            data,
            core_type: AtomicU8::new(initial_core),
            endpoints: [mihomo_endpoint, singbox_endpoint],
            global_ua: mihomo_override.global_ua,
        })
    }

    pub fn core_type(&self) -> CoreType {
        CoreType::ALL[self.core_type.load(Ordering::Acquire) as usize]
    }

    #[cfg(test)]
    pub fn set_core_type_for_test(&self, core: CoreType) {
        self.data.lock().unwrap().core_type = core;
        self.core_type.store(core.index() as u8, Ordering::Release);
    }

    pub fn save(&self) -> Result<()> {
        self.data.lock().unwrap().to_file()
    }

    pub fn controller(&self, core: CoreType) -> &str {
        &self.endpoints[core.index()].controller
    }

    pub fn secret(&self, core: CoreType) -> Option<&str> {
        self.endpoints[core.index()].secret.as_deref()
    }

    pub fn proxy_addr(&self, core: CoreType) -> Option<&str> {
        self.endpoints[core.index()].proxy_addr.as_deref()
    }

    pub fn controller_for_core(&self) -> &str {
        self.controller(self.core_type())
    }

    pub fn secret_for_core(&self) -> Option<&str> {
        self.secret(self.core_type())
    }

    pub fn proxy_addr_for_core(&self) -> Option<&str> {
        self.proxy_addr(self.core_type())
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
            fs::write(&mihomo_override, MihomoOverride::DEFAULT)
                .with_context(|| format!("Failed to write {}", mihomo_override.display()))?;
        }
        let singbox_override =
            core_subdir(path, CoreType::Singbox).join(defs::CORE_OVERRIDE_SINGBOX_FILE);
        if !singbox_override.exists() {
            fs::write(&singbox_override, DEFAULT_SINGBOX_OVERRIDE_CONFIG)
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

    fs::write(
        mihomo.join(defs::CORE_OVERRIDE_FILE),
        MihomoOverride::DEFAULT,
    )?;
    fs::write(
        singbox.join(defs::CORE_OVERRIDE_SINGBOX_FILE),
        DEFAULT_SINGBOX_OVERRIDE_CONFIG,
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
    fs::write(
        keymap_path(),
        "# Optional overrides; unlisted bindings keep their defaults.\n\
         # Example: logs: [{on: x, action: Clear, desc: Clear logs}]\n{}\n",
    )?;

    fs::create_dir(mihomo.join(defs::TEMPLATE_DIR))?;
    fs::create_dir(mihomo.join(defs::PROFILES_DIR))?;
    fs::create_dir(singbox.join(defs::TEMPLATE_DIR))?;
    fs::create_dir(singbox.join(defs::PROFILES_DIR))?;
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

pub fn config_dir_path() -> PathBuf {
    DATA_DIR.get().unwrap().clone()
}

pub fn core_data_dir(core: CoreType) -> PathBuf {
    core_subdir(DATA_DIR.get().unwrap(), core)
}

pub fn templates_dir(core: CoreType) -> PathBuf {
    core_data_dir(core).join(defs::TEMPLATE_DIR)
}

pub fn profiles_dir(core: CoreType) -> PathBuf {
    core_data_dir(core).join(defs::PROFILES_DIR)
}

pub fn singbox_proxy_providers_path() -> PathBuf {
    core_data_dir(CoreType::Singbox).join(defs::PROXY_PROVIDERS_DIR)
}

pub fn core_override_path(core: CoreType) -> PathBuf {
    match core {
        CoreType::Mihomo => core_data_dir(core).join(defs::CORE_OVERRIDE_FILE),
        CoreType::Singbox => core_data_dir(core).join(defs::CORE_OVERRIDE_SINGBOX_FILE),
    }
}

pub fn load_mihomo_override() -> anyhow::Result<serde_yml::Mapping> {
    let fp = std::fs::File::open(core_override_path(CoreType::Mihomo))?;
    serde_yml::from_reader(fp).map_err(Into::into)
}

pub fn load_singbox_override() -> anyhow::Result<serde_json::Value> {
    let fp = std::fs::File::open(core_override_path(CoreType::Singbox))?;
    serde_json::from_reader(fp).map_err(Into::into)
}

pub const DEFAULT_SINGBOX_OVERRIDE_CONFIG: &str =
    include_str!("../contrib/default_configs/sing-box/core_override_config_no_tun.json");

pub fn keymap_path() -> PathBuf {
    DATA_DIR.get().unwrap().join(defs::KEYMAP_FILE)
}

load_save!(MihomoOverride, defs::CORE_OVERRIDE_FILE, no_save, "mihomo");
load_save!(ConfigFile, defs::CONFIG_FILE);
load_save!(ProfileManager, defs::DATA_FILE, no_save);

#[cfg(test)]
mod tests {
    use super::*;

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
