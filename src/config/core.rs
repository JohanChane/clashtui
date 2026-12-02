use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CoreType {
    #[serde(rename = "mihomo")]
    #[default]
    Mihomo,
    #[serde(rename = "singbox")]
    Singbox,
}

impl CoreType {
    pub const ALL: [Self; 2] = [Self::Mihomo, Self::Singbox];

    /// Stable configuration and script identifier (`mihomo` / `singbox`).
    pub const fn id(self) -> &'static str {
        match self {
            Self::Mihomo => "mihomo",
            Self::Singbox => "singbox",
        }
    }

    /// Subdirectory and display name (`mihomo` / `sing-box`).
    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Mihomo => "mihomo",
            Self::Singbox => "sing-box",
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
        f.write_str(self.dir_name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct CoreConfig {
    pub config_dir: String,
    pub bin_path: String,
    pub config_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct CoreServiceConfig {
    pub service_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct CoreSection {
    #[serde(default)]
    pub core: CoreConfig,
    #[serde(default)]
    pub core_service: CoreServiceConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct ConfigFile {
    pub mihomo: CoreSection,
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
            let dir = core.dir_name();
            CoreSection {
                core: CoreConfig {
                    config_dir: format!("{base}/{dir}/config"),
                    bin_path: format!("{base}/{dir}/{dir}{ext}"),
                    config_path: format!("{base}/{dir}/config/config.{cfg_ext}"),
                },
                core_service: CoreServiceConfig {
                    service_name: format!("clashtui_{}", core.id()),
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct MihomoOverride {
    external_controller: String,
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
        let str = self
            .external_controller
            .strip_prefix("http://")
            .unwrap_or(&self.external_controller);
        if let Some(after) = str.strip_prefix("0.0.0.0") {
            format!("http://{}{}", Self::LOCALHOST, after)
        } else {
            format!("http://{str}")
        }
    }

    pub fn proxy_addr(&self) -> Option<String> {
        match self.mixed_port.or(self.port) {
            Some(p) => Some(format!("http://{}:{p}", Self::LOCALHOST)),
            None => self
                .socks_port
                .map(|p| format!("socks5://{}:{p}", Self::LOCALHOST)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_file_roundtrip_and_defaults() {
        let yaml = r#"mihomo:
  core:
    config_dir: /opt/clashtui/mihomo/config
    bin_path: /opt/clashtui/mihomo/mihomo
    config_path: /opt/clashtui/mihomo/config/config.yaml
  core_service:
    service_name: clashtui_mihomo
singbox:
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
            "/opt/clashtui/mihomo/config"
        );
        assert_eq!(
            cfg.section(CoreType::Singbox).core_service.service_name,
            "clashtui_singbox"
        );
        assert_eq!(cfg.timeout, Some(5));

        let roundtrip: ConfigFile =
            serde_yml::from_str(&serde_yml::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(roundtrip, cfg);

        let empty: ConfigFile = serde_yml::from_str("mihomo: {}\nsingbox: {}\n").unwrap();
        assert_eq!(empty.mihomo, CoreSection::default());
        assert_eq!(empty.singbox, CoreSection::default());
        assert_eq!(empty.timeout, None);
    }
}
