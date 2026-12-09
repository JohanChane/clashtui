use serde::Deserialize;

/// Config loaded from clash core (mihomo or sing-box).
///
/// Fields present in both cores are always displayed if available.
/// Core-specific fields are Optional and only shown when the API returns them.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ClashConfig {
    pub mode: String,
    #[serde(default)]
    pub tun: Option<TunConfig>,
    // Common (both cores)
    pub log_level: Option<String>,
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

#[derive(Debug, Deserialize)]
pub struct TunConfig {
    pub enable: bool,
    #[serde(default)]
    pub stack: String,
}

impl std::fmt::Display for TunConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.enable {
            if self.stack.is_empty() {
                write!(f, "On")
            } else {
                write!(f, "{}", self.stack)
            }
        } else {
            write!(f, "Off")
        }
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
        assert_eq!(cfg.mode, "Rule");
        assert!(cfg.tun.is_none());
        assert_eq!(cfg.log_level.as_deref(), Some("error"));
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

    #[test]
    fn tun_config_accepts_mips_and_arbitrary_stack_values() {
        let disabled: ClashConfig = serde_json::from_str(
            r#"{"mode":"rule","tun":{"enable":false,"device":"","stack":"Mips"}}"#,
        )
        .unwrap();
        let tun = disabled.tun.unwrap();
        assert!(!tun.enable);
        assert_eq!(tun.stack, "Mips");
        assert_eq!(tun.to_string(), "Off");

        let enabled: ClashConfig = serde_json::from_str(
            r#"{"mode":"rule","tun":{"enable":true,"stack":"FutureStack"},"log-level":"trace"}"#,
        )
        .unwrap();
        assert_eq!(enabled.tun.unwrap().to_string(), "FutureStack");
        assert_eq!(enabled.log_level.as_deref(), Some("trace"));
    }
}
