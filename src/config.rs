//! Under the data folder:
//! * [`MihomoOverride`] `mihomo/core_override_config.yaml`
//! * [`singbox::SingboxOverride`] `sing-box/core_override_config.json`
//! * [`ProfileManager`] `clashtui.db`
//! * `clashtui.log`
//! * [`ConfigFile`] `config.yaml`
//! * `mihomo/profiles/`, `mihomo/templates/`
//! * `sing-box/profiles/`, `sing-box/templates/`, `sing-box/proxy-providers/`

use anyhow::{Context, Result, bail};
use core::*;
use database::*;
use fs::*;
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, RwLock},
};

mod core;
mod fs;

pub use core::{CoreSection, CoreType};
pub use fs::{TempFileGuard, atomic_write, create_unique_private_temp_file};
pub mod database;
pub mod singbox;

/// Load using [`init`].
pub const CONFIG: Wrapper = Wrapper;

static _CONFIG: OnceLock<Config> = OnceLock::new();

pub(crate) fn try_config() -> Option<&'static Config> {
    _CONFIG.get()
}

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

#[derive(Clone)]
struct CoreEndpoint {
    controller: String,
    secret: Option<String>,
    proxy_addr: Option<String>,
}

struct OverrideState {
    endpoints: [CoreEndpoint; 2],
    mihomo_ua: Option<String>,
}

/// Do not use directly; use [`CONFIG`] instead.
pub struct Config {
    root: PathBuf,
    pub cfg_file: ConfigFile,
    data: Mutex<ProfileManager>,
    session_core: CoreType,
    overrides: RwLock<OverrideState>,
}

#[derive(Debug)]
struct ConfigError(anyhow::Error);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.0.source()
    }
}

/// Tag a local config/schema load error so CLI/TUI startup can append an upgrade migration hint.
pub fn mark_config_error(err: anyhow::Error) -> anyhow::Error {
    if is_config_error(&err) {
        err
    } else {
        anyhow::Error::new(ConfigError(err))
    }
}

pub fn is_config_error(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| cause.is::<ConfigError>())
}

impl Config {
    fn load_from_root(root: PathBuf) -> Result<Self> {
        Self::load_from_root_inner(root).map_err(mark_config_error)
    }

    fn load_from_root_inner(root: PathBuf) -> Result<Self> {
        let mut cfg_file: ConfigFile = read_yaml(&root.join(defs::CONFIG_FILE))?;
        let mihomo_override_path =
            core_subdir(&root, CoreType::Mihomo).join(defs::CORE_OVERRIDE_FILE);
        let mihomo_override: MihomoOverride = if mihomo_override_path.exists() {
            read_yaml::<Option<MihomoOverride>>(&mihomo_override_path)?.unwrap_or_default()
        } else {
            MihomoOverride::default()
        };
        let pm: ProfileManager = read_yaml(&root.join(defs::DATA_FILE))?;
        let session_core = pm.core_type;
        let data: Mutex<ProfileManager> = pm.into();

        for core in CoreType::ALL {
            let paths = &mut cfg_file.section_mut(core).core;
            paths.config_path = resolve_relative_to(&root, &paths.config_path)
                .with_context(|| format!("Failed to resolve {core} config_path"))?;
            paths.config_dir = resolve_relative_to(&root, &paths.config_dir)
                .with_context(|| format!("Failed to resolve {core} config_dir"))?;
            paths.bin_path = resolve_bin_relative_to(&root, &paths.bin_path)
                .with_context(|| format!("Failed to resolve {core} bin_path"))?;
        }

        let mihomo_endpoint = CoreEndpoint {
            controller: mihomo_override.external_controller(),
            secret: mihomo_override.secret.clone().filter(|s| !s.is_empty()),
            proxy_addr: mihomo_override.proxy_addr(),
        };

        let singbox_override_path =
            core_subdir(&root, CoreType::Singbox).join(defs::CORE_OVERRIDE_SINGBOX_FILE);
        let (controller, secret, proxy_addr) =
            singbox::SingboxOverride::load(&singbox_override_path)?.into_endpoints();
        let singbox_endpoint = CoreEndpoint {
            controller,
            secret,
            proxy_addr,
        };

        Ok(Self {
            root,
            cfg_file,
            data,
            session_core,
            overrides: RwLock::new(OverrideState {
                endpoints: [mihomo_endpoint, singbox_endpoint],
                mihomo_ua: mihomo_override.global_ua,
            }),
        })
    }

    fn db_path(&self) -> PathBuf {
        self.root.join(defs::DATA_FILE)
    }

    pub fn current_core(&self) -> CoreType {
        self.session_core
    }

    pub fn profiles(&self, core: CoreType) -> Vec<Profile> {
        self.data.lock().unwrap().all_for_core(core)
    }

    pub fn profiles_for_core(&self) -> Vec<Profile> {
        self.profiles(self.current_core())
    }

    pub fn profile(&self, core: CoreType, name: &str) -> Option<Profile> {
        self.data.lock().unwrap().get(core, name)
    }

    pub fn profile_for_core(&self, name: &str) -> Option<Profile> {
        self.profile(self.current_core(), name)
    }

    pub fn current_profile(&self, core: CoreType) -> Option<Profile> {
        self.data.lock().unwrap().get_current(core)
    }

    pub fn current_profile_for_core(&self) -> Option<Profile> {
        self.current_profile(self.current_core())
    }

    pub fn current_profile_name(&self, core: CoreType) -> Option<String> {
        self.data
            .lock()
            .unwrap()
            .cur_profile_name(core)
            .map(str::to_owned)
    }

    pub fn upsert_profile(&self, core: CoreType, name: &str, kind: ProfileType) -> Result<Profile> {
        let mut pm = self.data.lock().unwrap();
        let profile = pm.upsert(core, name, kind);
        pm.save_to(&self.db_path())?;
        Ok(profile)
    }

    pub fn remove_profile(&self, core: CoreType, name: &str) -> Result<Option<Profile>> {
        let mut pm = self.data.lock().unwrap();
        let removed = pm.remove(core, name);
        pm.save_to(&self.db_path())?;
        Ok(removed)
    }

    pub fn select_profile_in_db(&self, core: CoreType, name: &str) -> Result<()> {
        let mut pm = self.data.lock().unwrap();
        pm.set_current(core, name)?;
        pm.save_to(&self.db_path())
    }

    pub fn update_profile_flags(
        &self,
        core: CoreType,
        name: &str,
        f: impl FnOnce(&mut ProfileData),
    ) -> Result<Option<Profile>> {
        let mut pm = self.data.lock().unwrap();
        let updated = pm.update_flags(core, name, f);
        if updated.is_some() {
            pm.save_to(&self.db_path())?;
        }
        Ok(updated)
    }

    pub fn switch_next_core(&self, dst: CoreType) -> Result<()> {
        self.data
            .lock()
            .unwrap()
            .switch_next_core(dst, &self.db_path())
    }

    pub fn controller(&self, core: CoreType) -> String {
        self.overrides.read().unwrap().endpoints[core.index()]
            .controller
            .clone()
    }

    pub fn secret(&self, core: CoreType) -> Option<String> {
        self.overrides.read().unwrap().endpoints[core.index()]
            .secret
            .clone()
    }

    pub fn proxy_addr(&self, core: CoreType) -> Option<String> {
        self.overrides.read().unwrap().endpoints[core.index()]
            .proxy_addr
            .clone()
    }

    pub fn controller_for_core(&self) -> String {
        self.controller(self.current_core())
    }

    pub fn secret_for_core(&self) -> Option<String> {
        self.secret(self.current_core())
    }

    pub fn user_agent(&self, core: CoreType) -> String {
        match core {
            CoreType::Mihomo => self
                .overrides
                .read()
                .unwrap()
                .mihomo_ua
                .clone()
                .unwrap_or_else(|| "clash.meta".to_owned()),
            CoreType::Singbox => "sing-box".to_owned(),
        }
    }

    pub fn http_timeout(&self) -> u64 {
        self.cfg_file.timeout.unwrap_or(DEFAULT_HTTP_TIMEOUT)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn theme_path(&self) -> PathBuf {
        self.root.join(defs::THEME_FILE)
    }

    pub fn keymap_path(&self) -> PathBuf {
        self.root.join(defs::KEYMAP_FILE)
    }

    pub fn core_data_dir(&self, core: CoreType) -> PathBuf {
        core_subdir(&self.root, core)
    }

    pub fn templates_dir(&self, core: CoreType) -> PathBuf {
        self.core_data_dir(core).join(defs::TEMPLATE_DIR)
    }

    pub fn profiles_dir(&self, core: CoreType) -> PathBuf {
        self.core_data_dir(core).join(defs::PROFILES_DIR)
    }

    pub fn singbox_proxy_providers_path(&self) -> PathBuf {
        self.core_data_dir(CoreType::Singbox)
            .join(defs::PROXY_PROVIDERS_DIR)
    }

    pub fn core_override_path(&self, core: CoreType) -> PathBuf {
        match core {
            CoreType::Mihomo => self.core_data_dir(core).join(defs::CORE_OVERRIDE_FILE),
            CoreType::Singbox => self
                .core_data_dir(core)
                .join(defs::CORE_OVERRIDE_SINGBOX_FILE),
        }
    }

    pub fn load_mihomo_override(&self) -> Result<serde_yml::Mapping> {
        let path = self.core_override_path(CoreType::Mihomo);
        let mapping = read_yaml::<Option<serde_yml::Mapping>>(&path)?.unwrap_or_default();
        let typed: MihomoOverride =
            serde_yml::from_value(serde_yml::Value::Mapping(mapping.clone()))
                .with_context(|| format!("Failed to parse {}", path.display()))?;
        let mut state = self.overrides.write().unwrap();
        state.endpoints[CoreType::Mihomo.index()] = CoreEndpoint {
            controller: typed.external_controller(),
            secret: typed.secret.clone().filter(|s| !s.is_empty()),
            proxy_addr: typed.proxy_addr(),
        };
        state.mihomo_ua = typed.global_ua;
        Ok(mapping)
    }

    pub fn load_singbox_override(&self) -> Result<serde_json::Value> {
        let path = self.core_override_path(CoreType::Singbox);
        if !path.exists() {
            return Ok(serde_json::Value::Object(serde_json::Map::new()));
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        if text.trim().is_empty() {
            let mut state = self.overrides.write().unwrap();
            let (controller, secret, proxy_addr) =
                singbox::SingboxOverride::default().into_endpoints();
            state.endpoints[CoreType::Singbox.index()] = CoreEndpoint {
                controller,
                secret,
                proxy_addr,
            };
            return Ok(serde_json::Value::Object(serde_json::Map::new()));
        }
        let value: serde_json::Value = serde_json::from_str(&text)
            .with_context(|| format!("Failed to parse {}", path.display()))?;
        if !value.is_object() {
            bail!(
                "Failed to parse {}: override config must be a JSON object",
                path.display()
            );
        }
        let typed: singbox::SingboxOverride = serde_json::from_value(value.clone())
            .with_context(|| format!("Failed to parse {}", path.display()))?;
        let (controller, secret, proxy_addr) = typed.into_endpoints();
        self.overrides.write().unwrap().endpoints[CoreType::Singbox.index()] = CoreEndpoint {
            controller,
            secret,
            proxy_addr,
        };
        Ok(value)
    }

    #[cfg(test)]
    pub(crate) fn load_for_test(root: PathBuf) -> Result<Self> {
        let root = normalize_dir(&root)?;
        ensure_initialized(&root)?;
        Self::load_from_root(root)
    }
}

pub const DEFAULT_HTTP_TIMEOUT: u64 = 5;

pub fn init(base_path: Option<PathBuf>) -> Result<()> {
    let raw_dir = match base_path {
        Some(path) => path,
        None => load_home_dir()?,
    };
    let config_root = normalize_dir(&raw_dir)?;
    ensure_initialized(&config_root)?;

    let cfg = Config::load_from_root(config_root)?;
    if _CONFIG.set(cfg).is_err() {
        unreachable!("init twice")
    }

    Ok(())
}

/// Single-pass idempotent initialization of config directory layout and default files.
fn ensure_initialized(root: &Path) -> Result<()> {
    const DEFAULT_TEMPLATE_PPG: &str =
        include_str!("../contrib/default_configs/template_proxy_providers.yaml");
    const DEFAULT_KEYMAP: &str = "# Optional overrides; unlisted bindings keep their defaults.\n\
         # Example: logs: [{on: x, action: Clear, desc: Clear logs}]\n{}\n";

    let mihomo = core_subdir(root, CoreType::Mihomo);
    let singbox = core_subdir(root, CoreType::Singbox);

    for dir in [
        mihomo.join(defs::TEMPLATE_DIR),
        mihomo.join(defs::PROFILES_DIR),
        singbox.join(defs::TEMPLATE_DIR),
        singbox.join(defs::PROFILES_DIR),
        singbox.join(defs::PROXY_PROVIDERS_DIR),
    ] {
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create directory {}", dir.display()))?;
    }

    let config_path = root.join(defs::CONFIG_FILE);
    if !config_path.exists() {
        write_yaml_atomic(&config_path, &ConfigFile::default())?;
    }
    let db_path = root.join(defs::DATA_FILE);
    if !db_path.exists() {
        write_yaml_atomic(&db_path, &ProfileManager::default())?;
    }

    let default_files: [(PathBuf, &[u8]); 5] = [
        (
            mihomo.join(defs::CORE_OVERRIDE_FILE),
            MihomoOverride::DEFAULT.as_bytes(),
        ),
        (
            singbox.join(defs::CORE_OVERRIDE_SINGBOX_FILE),
            singbox::SingboxOverride::DEFAULT.as_bytes(),
        ),
        (
            mihomo.join(defs::TEMPLATE_PPG_FILE),
            DEFAULT_TEMPLATE_PPG.as_bytes(),
        ),
        (
            singbox.join(defs::TEMPLATE_PPG_FILE),
            DEFAULT_TEMPLATE_PPG.as_bytes(),
        ),
        (root.join(defs::KEYMAP_FILE), DEFAULT_KEYMAP.as_bytes()),
    ];
    for (path, content) in default_files {
        if !path.exists() {
            atomic_write(&path, content)?;
        }
    }

    Ok(())
}

fn core_subdir(base: &Path, core_type: CoreType) -> PathBuf {
    base.join(core_type.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_is_idempotent_and_resolves_relative_paths_and_endpoints() {
        let dir = crate::test_support::TempDir::new("clashtui-cfg-load");
        let root = normalize_dir(&dir).unwrap();
        // Pre-create one subdirectory to simulate a partial setup.
        std::fs::create_dir_all(root.join("mihomo/profiles")).unwrap();

        ensure_initialized(&root).unwrap();
        ensure_initialized(&root).unwrap();

        // Empty Mihomo override must not block loading; sing-box 0.0.0.0 normalizes to 127.0.0.1.
        std::fs::write(root.join("mihomo/core_override_config.yaml"), "").unwrap();
        std::fs::write(
            root.join("sing-box/core_override_config.json"),
            r#"{"experimental":{"clash_api":{"external_controller":"0.0.0.0:9095","secret":"s3cr3t"}},"inbounds":[{"type":"mixed","listen":"127.0.0.1","listen_port":2080}]}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("config.yaml"),
            "mihomo:\n  core:\n    bin_path: ./bin/mihomo\n    config_dir: runtime/mihomo\n    config_path: runtime/mihomo/config.yaml\nsing-box:\n  core:\n    bin_path: sing-box\n    config_dir: runtime/sing-box\n    config_path: runtime/sing-box/config.json\n",
        )
        .unwrap();

        let cfg = Config::load_from_root(root.clone()).unwrap();
        assert_eq!(cfg.controller(CoreType::Mihomo), "http://127.0.0.1:9090");
        assert_eq!(cfg.controller(CoreType::Singbox), "http://127.0.0.1:9095");
        assert_eq!(cfg.secret(CoreType::Singbox).as_deref(), Some("s3cr3t"));
        assert_eq!(
            cfg.proxy_addr(CoreType::Singbox).as_deref(),
            Some("http://127.0.0.1:2080")
        );
        assert_eq!(cfg.user_agent(CoreType::Mihomo), "clash.meta");
        assert_eq!(cfg.user_agent(CoreType::Singbox), "sing-box");

        // Editing override files at runtime refreshes cached endpoints on reload.
        std::fs::write(
            root.join("mihomo/core_override_config.yaml"),
            "external-controller: 127.0.0.1:9099\nsecret: new-sec\nglobal-ua: custom-ua\n",
        )
        .unwrap();
        cfg.load_mihomo_override().unwrap();
        assert_eq!(cfg.controller(CoreType::Mihomo), "http://127.0.0.1:9099");
        assert_eq!(cfg.secret(CoreType::Mihomo).as_deref(), Some("new-sec"));
        assert_eq!(cfg.user_agent(CoreType::Mihomo), "custom-ua");
        assert_eq!(cfg.cfg_file.mihomo.core.bin_path, root.join("bin/mihomo"));
        assert_eq!(
            cfg.cfg_file.mihomo.core.config_dir,
            root.join("runtime/mihomo")
        );
        assert_eq!(
            cfg.cfg_file.mihomo.core.config_path,
            root.join("runtime/mihomo/config.yaml")
        );
        assert_eq!(
            cfg.cfg_file.singbox.core.bin_path,
            PathBuf::from("sing-box")
        );
    }
}
