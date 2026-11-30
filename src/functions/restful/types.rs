use serde::{Deserialize, Serialize};

/// Config loaded from clash core (mihomo or sing-box).
///
/// Fields present in both cores are always displayed if available.
/// Core-specific fields are Optional and only shown when the API returns them.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ClashConfig {
    pub mode: Mode,
    #[serde(default)]
    pub tun: Option<TunConfig>,
    // Common (both cores)
    pub log_level: Option<LogLevel>,
    pub bind_address: Option<String>,
    pub allow_lan: Option<bool>,
    pub ipv6: Option<bool>,
    // Mihomo-specific
    pub global_client_fingerprint: Option<String>,
    pub tcp_concurrent: Option<bool>,
    pub global_ua: Option<String>,
    pub dns: Option<String>,
    pub geodata_mode: Option<bool>,
    pub unified_delay: Option<bool>,
    pub geo_auto_update: Option<bool>,
    pub geo_update_interval: Option<u16>,
    pub find_process_mode: Option<String>,
    // Ports (mihomo reports active values; sing-box Clash API stubs all to 0)
    pub port: Option<u16>,
    pub socks_port: Option<u16>,
    pub redir_port: Option<u16>,
    pub tproxy_port: Option<u16>,
    pub mixed_port: Option<u16>,
    // sing-box-specific
    pub mode_list: Option<Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, strum::VariantArray)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[serde(alias = "Rule")]
    Rule,
    #[serde(alias = "Global")]
    Global,
    #[serde(alias = "Direct")]
    Direct,
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let x = match self {
            Mode::Rule => "Rule",
            Mode::Global => "Global",
            Mode::Direct => "Direct",
        };
        write!(f, "{}", x)
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, strum::VariantArray)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Silent,
    Error,
    Warning,
    Info,
    Debug,
}

impl std::fmt::Display for LogLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            LogLevel::Silent => "silent",
            LogLevel::Error => "error",
            LogLevel::Warning => "warning",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
        };
        write!(f, "{}", s)
    }
}

#[derive(Debug, Deserialize)]
pub struct TunConfig {
    pub enable: bool,
    pub stack: TunStack,
}

impl std::fmt::Display for TunConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.enable {
            write!(f, "{}", self.stack)
        } else {
            write!(f, "Off")
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, strum::VariantArray)]
pub enum TunStack {
    #[serde(alias = "Mixed")]
    Mixed,
    #[serde(alias = "gVisor")]
    Gvisor,
    #[serde(alias = "System")]
    System,
}

impl std::fmt::Display for TunStack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let val = match self {
            TunStack::Mixed => "Mixed",
            TunStack::Gvisor => "gVisor",
            TunStack::System => "System",
        };
        write!(f, "{}", val)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn singbox_config_deserialization() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/apidata/sing-box/configs.json"
        );
        let data = std::fs::read_to_string(path).unwrap();
        let cfg: ClashConfig = serde_json::from_str(&data).unwrap();
        assert!(matches!(cfg.mode, Mode::Rule));
        assert!(cfg.tun.is_none());
        assert!(matches!(cfg.log_level, Some(LogLevel::Error)));
        assert_eq!(
            (cfg.port, cfg.mixed_port, cfg.socks_port),
            (Some(0), Some(0), Some(0))
        );
        assert_eq!(
            cfg.mode_list.as_deref(),
            Some(
                &[
                    "Rule".to_string(),
                    "Proxy".to_string(),
                    "Direct".to_string()
                ][..]
            )
        );
        assert!(cfg.global_client_fingerprint.is_none());
        assert!(cfg.tcp_concurrent.is_none());
        assert!(cfg.global_ua.is_none());
    }
}
