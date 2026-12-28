use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CoreType {
    #[default]
    Mihomo,
    #[serde(rename = "sing-box")]
    Singbox,
}

impl CoreType {
    pub const ALL: [Self; 2] = [Self::Mihomo, Self::Singbox];

    /// Unified configuration, script, subdirectory, and display identifier (`mihomo` / `sing-box`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mihomo => "mihomo",
            Self::Singbox => "sing-box",
        }
    }

    pub const fn default_service_name(self) -> &'static str {
        match self {
            Self::Mihomo => "clashtui_mihomo",
            Self::Singbox => "clashtui_singbox",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Mihomo => 0,
            Self::Singbox => 1,
        }
    }

    pub const fn profile_ext(self) -> &'static str {
        match self {
            Self::Mihomo => "yaml",
            Self::Singbox => "json",
        }
    }
}

impl std::fmt::Display for CoreType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct CoreConfig {
    pub config_dir: PathBuf,
    pub bin_path: PathBuf,
    pub config_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct CoreServiceConfig {
    pub service_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct CoreSection {
    #[serde(default)]
    pub core: CoreConfig,
    #[serde(default)]
    pub core_service: CoreServiceConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConfigFile {
    pub mihomo: CoreSection,
    #[serde(rename = "sing-box")]
    pub singbox: CoreSection,
    pub timeout: Option<u64>,
}

impl ConfigFile {
    pub fn section(&self, core: CoreType) -> &CoreSection {
        match core {
            CoreType::Mihomo => &self.mihomo,
            CoreType::Singbox => &self.singbox,
        }
    }

    pub fn section_mut(&mut self, core: CoreType) -> &mut CoreSection {
        match core {
            CoreType::Mihomo => &mut self.mihomo,
            CoreType::Singbox => &mut self.singbox,
        }
    }
}

impl Default for ConfigFile {
    fn default() -> Self {
        #[cfg(windows)]
        let (base, ext) = {
            let local_appdata = std::env::var("LOCALAPPDATA")
                .unwrap_or_else(|_| {
                    let home = std::env::var("USERPROFILE").unwrap_or_default();
                    format!("{home}/AppData/Local")
                })
                .replace('\\', "/");
            (format!("{local_appdata}/clashtui"), ".exe")
        };
        #[cfg(not(windows))]
        let (base, ext) = ("/opt/clashtui".to_owned(), "");

        let build = |core: CoreType, cfg_ext: &str| {
            let dir = core.as_str();
            CoreSection {
                core: CoreConfig {
                    config_dir: PathBuf::from(format!("{base}/{dir}/config")),
                    bin_path: PathBuf::from(format!("{base}/{dir}/{dir}{ext}")),
                    config_path: PathBuf::from(format!("{base}/{dir}/config/config.{cfg_ext}")),
                },
                core_service: CoreServiceConfig {
                    service_name: core.default_service_name().to_owned(),
                },
            }
        };

        Self {
            mihomo: build(CoreType::Mihomo, "yaml"),
            singbox: build(CoreType::Singbox, "json"),
            timeout: None,
        }
    }
}

pub const DEFAULT_CONTROLLER: &str = "127.0.0.1:9090";

/// Normalize a Clash API controller address for client connections:
/// ensures an HTTP(S) scheme and maps wildcard listen hosts (`0.0.0.0`, `[::]`, `:port`)
/// to loopback (`127.0.0.1` / `[::1]`).
pub fn normalize_controller_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return format!("http://{DEFAULT_CONTROLLER}");
    }
    let (scheme, rest) = if let Some(rest) = trimmed.strip_prefix("http://") {
        ("http://", rest)
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        ("https://", rest)
    } else {
        ("http://", trimmed)
    };
    let normalized = if let Some(after) = rest.strip_prefix("0.0.0.0")
        && (after.is_empty() || after.starts_with(':') || after.starts_with('/'))
    {
        format!("127.0.0.1{after}")
    } else if let Some(after) = rest.strip_prefix("[::]")
        && (after.is_empty() || after.starts_with(':') || after.starts_with('/'))
    {
        format!("[::1]{after}")
    } else if rest.starts_with(':') && !rest.starts_with("::") {
        format!("127.0.0.1{rest}")
    } else {
        rest.to_owned()
    };
    format!("{scheme}{normalized}")
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct MihomoOverride {
    external_controller: Option<String>,
    mixed_port: Option<u32>,
    port: Option<u32>,
    socks_port: Option<u32>,
    pub secret: Option<String>,
    pub global_ua: Option<String>,
}

impl MihomoOverride {
    const LOCALHOST: &str = "127.0.0.1";
    pub const DEFAULT: &str =
        include_str!("../../contrib/default_configs/mihomo/core_override_config_no_tun.yaml");

    pub fn external_controller(&self) -> String {
        normalize_controller_url(
            self.external_controller
                .as_deref()
                .unwrap_or(DEFAULT_CONTROLLER),
        )
    }

    pub fn proxy_addr(&self) -> Option<String> {
        let mixed = self.mixed_port.filter(|&p| p != 0);
        let http = self.port.filter(|&p| p != 0);
        let socks = self.socks_port.filter(|&p| p != 0);
        match mixed.or(http) {
            Some(p) => Some(format!("http://{}:{p}", Self::LOCALHOST)),
            None => socks.map(|p| format!("socks5://{}:{p}", Self::LOCALHOST)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_controller_url_handles_wildcards_schemes_and_defaults() {
        assert_eq!(normalize_controller_url(""), "http://127.0.0.1:9090");
        assert_eq!(
            normalize_controller_url("127.0.0.1:9090"),
            "http://127.0.0.1:9090"
        );
        assert_eq!(
            normalize_controller_url("http://127.0.0.1:9090/"),
            "http://127.0.0.1:9090"
        );
        assert_eq!(
            normalize_controller_url("0.0.0.0:9090"),
            "http://127.0.0.1:9090"
        );
        assert_eq!(
            normalize_controller_url("https://0.0.0.0:9443"),
            "https://127.0.0.1:9443"
        );
        assert_eq!(normalize_controller_url("[::]:9090"), "http://[::1]:9090");
        assert_eq!(
            normalize_controller_url("http://[::]:9090"),
            "http://[::1]:9090"
        );
        assert_eq!(normalize_controller_url(":9090"), "http://127.0.0.1:9090");
        assert_eq!(
            normalize_controller_url("http://:9090"),
            "http://127.0.0.1:9090"
        );
        assert_eq!(
            normalize_controller_url("192.168.1.5:9090"),
            "http://192.168.1.5:9090"
        );
    }

    #[test]
    fn mihomo_override_missing_controller_falls_back_to_default() {
        let empty: MihomoOverride = serde_yml::from_str("{}").unwrap();
        assert_eq!(empty.external_controller(), "http://127.0.0.1:9090");
        assert_eq!(empty.proxy_addr(), None);

        let null: Option<MihomoOverride> = serde_yml::from_str("").unwrap();
        assert_eq!(
            null.unwrap_or_default().external_controller(),
            "http://127.0.0.1:9090"
        );
    }

    #[test]
    fn config_file_roundtrip_and_defaults() {
        let yaml = r#"mihomo:
  core:
    config_dir: /opt/clashtui/mihomo/config
    bin_path: /opt/clashtui/mihomo/mihomo
    config_path: /opt/clashtui/mihomo/config/config.yaml
  core_service:
    service_name: clashtui_mihomo
sing-box:
  core:
    bin_path: /opt/clashtui/sing-box/sing-box
    config_dir: /opt/clashtui/sing-box/config
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: 5
"#;
        let cfg: ConfigFile = serde_yml::from_str(yaml).unwrap();
        assert_eq!(
            cfg.section(CoreType::Mihomo).core.config_dir,
            PathBuf::from("/opt/clashtui/mihomo/config")
        );
        assert_eq!(
            cfg.section(CoreType::Singbox).core_service.service_name,
            "clashtui_singbox"
        );
        assert_eq!(cfg.timeout, Some(5));

        let roundtrip: ConfigFile =
            serde_yml::from_str(&serde_yml::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(roundtrip, cfg);

        let empty: ConfigFile = serde_yml::from_str("mihomo: {}\nsing-box: {}\n").unwrap();
        assert_eq!(empty.mihomo, CoreSection::default());
        assert_eq!(empty.singbox, CoreSection::default());
        assert_eq!(empty.timeout, None);

        // Legacy/unknown fields must fail fast instead of silently resetting sections to defaults.
        for legacy in [
            "singbox:\n  core_service:\n    service_name: custom\n",
            "mihomo:\n  core_service:\n    service_name: clashtui_mihomo\n    is_user: true\n",
            "extra:\n  edit_cmd: nvim\n",
            "mihomo:\n  core:\n    unknown_path: /tmp\n",
        ] {
            assert!(
                serde_yml::from_str::<ConfigFile>(legacy).is_err(),
                "expected legacy/unknown config.yaml to fail: {legacy}"
            );
        }
    }
}
