//! Parse runtime `inbounds` and override endpoints from a `sing-box` JSON config file.
//!
//! `sing-box`'s Clash API `GET /configs` does not expose `inbounds` (it always returns
//! zero values for `*-port`, `allow-lan`, `ipv6`, and `null` for `tun`), so both the
//! Status tab and the `${proxy_port}` script variable read `inbounds` from `config.json`.

use super::core::{DEFAULT_CONTROLLER, normalize_controller_url};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::fmt;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SingboxInbound {
    Tun {
        stack: Option<String>,
        address: Option<String>,
    },
    Listener {
        inbound_type: String,
        listen: Option<String>,
        listen_port: u16,
    },
}

impl fmt::Display for SingboxInbound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tun {
                stack: Some(stack),
                address: Some(addr),
            } => write!(f, "tun:{stack} ({addr})"),
            Self::Tun {
                stack: Some(stack),
                address: None,
            } => write!(f, "tun:{stack}"),
            Self::Tun {
                stack: None,
                address: Some(addr),
            } => write!(f, "tun:on ({addr})"),
            Self::Tun {
                stack: None,
                address: None,
            } => write!(f, "tun:on"),
            Self::Listener {
                inbound_type,
                listen: Some(listen),
                listen_port,
            } => {
                if listen.contains(':') && !listen.starts_with('[') {
                    write!(f, "{inbound_type}:[{listen}]:{listen_port}")
                } else {
                    write!(f, "{inbound_type}:{listen}:{listen_port}")
                }
            }
            Self::Listener {
                inbound_type,
                listen: None,
                listen_port,
            } => write!(f, "{inbound_type}:{listen_port}"),
        }
    }
}

#[derive(Default, Deserialize)]
struct InboundsOnly {
    #[serde(default)]
    inbounds: Option<Vec<RawInbound>>,
}

#[derive(Default, Deserialize)]
struct RawClashApi {
    #[serde(default)]
    external_controller: LenientString,
    #[serde(default)]
    secret: LenientString,
}

#[derive(Default, Deserialize)]
struct RawExperimental {
    #[serde(default)]
    clash_api: Option<RawClashApi>,
}

/// Lightweight typed projection of `sing-box/core_override_config.json`, symmetric with
/// `MihomoOverride` (empty files are treated as empty overrides).
#[derive(Default, Deserialize)]
pub struct SingboxOverride {
    #[serde(default)]
    experimental: Option<RawExperimental>,
    #[serde(default)]
    inbounds: Option<Vec<RawInbound>>,
}

impl SingboxOverride {
    pub const DEFAULT: &str =
        include_str!("../../contrib/default_configs/sing-box/core_override_config_no_tun.json");

    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        serde_json::from_str(&text).with_context(|| format!("Failed to parse {}", path.display()))
    }

    pub fn into_endpoints(self) -> (String, Option<String>, Option<String>) {
        let mut raw_controller = None;
        let mut secret = None;
        if let Some(clash_api) = self.experimental.and_then(|e| e.clash_api) {
            raw_controller = clash_api.external_controller.into_non_empty();
            secret = clash_api.secret.into_non_empty();
        }
        let controller =
            normalize_controller_url(raw_controller.as_deref().unwrap_or(DEFAULT_CONTROLLER));
        let inbounds: Vec<SingboxInbound> = self
            .inbounds
            .unwrap_or_default()
            .into_iter()
            .filter_map(RawInbound::into_inbound)
            .collect();
        let proxy = proxy_addr(&inbounds);
        (controller, secret, proxy)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LenientString {
    Str(String),
    Other(serde::de::IgnoredAny),
}

impl Default for LenientString {
    fn default() -> Self {
        Self::Other(serde::de::IgnoredAny)
    }
}

impl LenientString {
    fn into_non_empty(self) -> Option<String> {
        match self {
            Self::Str(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.len() == s.len() {
                    Some(s)
                } else {
                    Some(trimmed.to_owned())
                }
            }
            Self::Other(_) => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LenientU64 {
    Num(u64),
    Other(serde::de::IgnoredAny),
}

impl Default for LenientU64 {
    fn default() -> Self {
        Self::Other(serde::de::IgnoredAny)
    }
}

impl LenientU64 {
    fn into_nonzero_port(self) -> Option<u16> {
        match self {
            Self::Num(port) => u16::try_from(port).ok().filter(|&p| p != 0),
            Self::Other(_) => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StringOrVec {
    Single(String),
    Multiple(Vec<LenientString>),
    Other(serde::de::IgnoredAny),
}

impl Default for StringOrVec {
    fn default() -> Self {
        Self::Other(serde::de::IgnoredAny)
    }
}

impl StringOrVec {
    fn into_vec(self) -> Vec<String> {
        match self {
            Self::Single(s) => LenientString::Str(s).into_non_empty().into_iter().collect(),
            Self::Multiple(items) => items
                .into_iter()
                .filter_map(LenientString::into_non_empty)
                .collect(),
            Self::Other(_) => Vec::new(),
        }
    }

    fn into_first_non_empty(self) -> Option<String> {
        self.into_vec().into_iter().next()
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Deserialize)]
#[serde(untagged)]
enum LenientBool {
    Bool(bool),
    Other(serde::de::IgnoredAny),
}

#[cfg(any(target_os = "macos", test))]
impl Default for LenientBool {
    fn default() -> Self {
        Self::Other(serde::de::IgnoredAny)
    }
}

#[derive(Default, Deserialize)]
struct RawInbound {
    #[serde(rename = "type", default)]
    inbound_type: LenientString,
    #[serde(default)]
    listen: LenientString,
    #[serde(default)]
    listen_port: LenientU64,
    #[serde(default)]
    stack: LenientString,
    #[serde(default)]
    address: StringOrVec,
    #[cfg(any(target_os = "macos", test))]
    #[serde(default)]
    auto_route: LenientBool,
    #[cfg(any(target_os = "macos", test))]
    #[serde(default)]
    dns_mode: LenientString,
    #[cfg(any(target_os = "macos", test))]
    #[serde(default)]
    dns_address: StringOrVec,
}

impl RawInbound {
    fn into_inbound(self) -> Option<SingboxInbound> {
        let inbound_type = self.inbound_type.into_non_empty()?;
        if inbound_type == "tun" {
            let stack = self.stack.into_non_empty();
            let address = self.address.into_first_non_empty();
            return Some(SingboxInbound::Tun { stack, address });
        }
        let listen_port = self.listen_port.into_nonzero_port()?;
        let listen = self.listen.into_non_empty();
        Some(SingboxInbound::Listener {
            inbound_type,
            listen,
            listen_port,
        })
    }
}

pub fn load_inbounds(path: &Path) -> Result<Vec<SingboxInbound>> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    parse_inbounds_slice(&bytes)
        .with_context(|| format!("Failed to parse JSON in {}", path.display()))
}

#[cfg(test)]
fn parse_inbounds_str(input: &str) -> serde_json::Result<Vec<SingboxInbound>> {
    parse_inbounds_slice(input.as_bytes())
}

fn parse_inbounds_slice(bytes: &[u8]) -> serde_json::Result<Vec<SingboxInbound>> {
    let parsed: InboundsOnly = serde_json::from_slice(bytes)?;
    Ok(parsed
        .inbounds
        .unwrap_or_default()
        .into_iter()
        .filter_map(RawInbound::into_inbound)
        .collect())
}

/// Select the HTTP-compatible proxy port (`mixed` preferred over `http`), preferring
/// loopback or wildcard listeners when multiple inbounds of the same type exist.
pub fn proxy_port(inbounds: &[SingboxInbound]) -> Option<u16> {
    find_port(inbounds, "mixed", true)
        .or_else(|| find_port(inbounds, "mixed", false))
        .or_else(|| find_port(inbounds, "http", true))
        .or_else(|| find_port(inbounds, "http", false))
}

/// Build a local proxy URL (`http://` for mixed/http, `socks5://` for socks).
pub fn proxy_addr(inbounds: &[SingboxInbound]) -> Option<String> {
    if let Some(port) = proxy_port(inbounds) {
        return Some(format!("http://127.0.0.1:{port}"));
    }
    find_port(inbounds, "socks", true)
        .or_else(|| find_port(inbounds, "socks", false))
        .map(|port| format!("socks5://127.0.0.1:{port}"))
}

fn find_port(inbounds: &[SingboxInbound], target_type: &str, local_only: bool) -> Option<u16> {
    inbounds.iter().find_map(|inbound| match inbound {
        SingboxInbound::Listener {
            inbound_type,
            listen,
            listen_port,
        } if inbound_type == target_type && (!local_only || is_local_listen(listen.as_deref())) => {
            Some(*listen_port)
        }
        _ => None,
    })
}

fn is_local_listen(listen: Option<&str>) -> bool {
    let Some(addr) = listen else {
        return true;
    };
    let normalized = addr
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(addr);
    matches!(normalized, "127.0.0.1" | "0.0.0.0" | "::" | "::1")
        || normalized.eq_ignore_ascii_case("localhost")
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq, Eq)]
pub struct RawTunDnsConfig {
    pub auto_route: bool,
    pub dns_mode_disabled: bool,
    pub addresses: Vec<String>,
    pub dns_addresses: Vec<String>,
    pub has_upstream_dns: bool,
}

#[cfg(any(target_os = "macos", test))]
pub fn parse_tun_dns_config_slice(bytes: &[u8]) -> serde_json::Result<Option<RawTunDnsConfig>> {
    #[derive(Default, Deserialize)]
    struct RawDnsServer {
        #[serde(rename = "type", default)]
        kind: LenientString,
    }
    #[derive(Default, Deserialize)]
    struct RawDns {
        #[serde(default)]
        servers: Option<Vec<RawDnsServer>>,
    }
    #[derive(Default, Deserialize)]
    struct RawRoot {
        #[serde(default)]
        inbounds: Option<Vec<RawInbound>>,
        #[serde(default)]
        dns: Option<RawDns>,
    }

    let root: RawRoot = serde_json::from_slice(bytes)?;
    let Some(tun) = root
        .inbounds
        .unwrap_or_default()
        .into_iter()
        .find(|ib| matches!(&ib.inbound_type, LenientString::Str(s) if s.trim() == "tun"))
    else {
        return Ok(None);
    };

    let has_upstream_dns = root
        .dns
        .and_then(|d| d.servers)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|s| s.kind.into_non_empty())
        .any(|kind| {
            !matches!(
                kind.as_str(),
                "local" | "fakeip" | "hosts" | "predefined" | "block"
            )
        });

    Ok(Some(RawTunDnsConfig {
        auto_route: matches!(tun.auto_route, LenientBool::Bool(true)),
        dns_mode_disabled: tun.dns_mode.into_non_empty().as_deref() == Some("disabled"),
        addresses: tun.address.into_vec(),
        dns_addresses: tun.dns_address.into_vec(),
        has_upstream_dns,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_override_configs_and_empty_override_files() {
        let inbounds = parse_inbounds_str(include_str!(
            "../../contrib/default_configs/sing-box/core_override_config.json"
        ))
        .unwrap();
        assert_eq!(
            inbounds,
            vec![
                SingboxInbound::Tun {
                    stack: None,
                    address: Some("172.18.0.1/30".into()),
                },
                SingboxInbound::Listener {
                    inbound_type: "mixed".into(),
                    listen: Some("127.0.0.1".into()),
                    listen_port: 2080,
                },
            ]
        );
        let lines: Vec<String> = inbounds.iter().map(ToString::to_string).collect();
        assert_eq!(
            lines,
            vec!["tun:on (172.18.0.1/30)", "mixed:127.0.0.1:2080"]
        );
        assert_eq!(proxy_port(&inbounds), Some(2080));

        let inbounds = parse_inbounds_str(SingboxOverride::DEFAULT).unwrap();
        assert_eq!(
            inbounds,
            vec![SingboxInbound::Listener {
                inbound_type: "mixed".into(),
                listen: Some("127.0.0.1".into()),
                listen_port: 2080,
            }]
        );
        assert_eq!(proxy_port(&inbounds), Some(2080));

        let dir = crate::test_support::TempDir::new("clashtui-sb-override");
        let empty = dir.join("empty.json");
        std::fs::write(&empty, "   \n").unwrap();
        let (controller, secret, proxy) = SingboxOverride::load(&empty).unwrap().into_endpoints();
        assert_eq!(controller, "http://127.0.0.1:9090");
        assert_eq!(secret, None);
        assert_eq!(proxy, None);
    }

    #[test]
    fn formats_tun_variants_and_ipv6_listeners() {
        let cfg = serde_json::json!({
            "inbounds": [
                { "type": "tun", "stack": "mixed", "address": "172.18.0.1/30" },
                { "type": "tun", "stack": "gvisor" },
                { "type": "tun", "address": ["172.19.0.1/30"] },
                { "type": "tun" },
                { "type": "mixed", "listen": "::", "listen_port": 7890 },
                { "type": "http", "listen": "::1", "listen_port": 8080 },
                { "type": "socks", "listen_port": 1080 },
                { "type": "http", "listen": "127.0.0.1", "listen_port": 0 },
                { "type": "http", "listen": "127.0.0.1", "listen_port": 70000 }
            ]
        });
        let text = serde_json::to_string(&cfg).unwrap();
        let lines: Vec<String> = parse_inbounds_str(&text)
            .unwrap()
            .into_iter()
            .map(|item| item.to_string())
            .collect();
        assert_eq!(
            lines,
            vec![
                "tun:mixed (172.18.0.1/30)",
                "tun:gvisor",
                "tun:on (172.19.0.1/30)",
                "tun:on",
                "mixed:[::]:7890",
                "http:[::1]:8080",
                "socks:1080",
            ]
        );
    }

    #[test]
    fn proxy_port_prefers_local_mixed_then_http() {
        let mixed_local_and_lan = parse_inbounds_str(
            &serde_json::json!({
                "inbounds": [
                    { "type": "socks", "listen": "127.0.0.1", "listen_port": 1080 },
                    { "type": "http", "listen": "127.0.0.1", "listen_port": 8080 },
                    { "type": "mixed", "listen": "192.168.1.2", "listen_port": 2081 },
                    { "type": "mixed", "listen": "127.0.0.1", "listen_port": 2080 }
                ]
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(proxy_port(&mixed_local_and_lan), Some(2080));

        let http_only = parse_inbounds_str(
            &serde_json::json!({
                "inbounds": [
                    { "type": "socks", "listen": "127.0.0.1", "listen_port": 1080 },
                    { "type": "http", "listen": "::", "listen_port": 8080 }
                ]
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(proxy_port(&http_only), Some(8080));

        let non_http_only = parse_inbounds_str(
            &serde_json::json!({
                "inbounds": [
                    { "type": "tun", "address": ["172.18.0.1/30"] },
                    { "type": "socks", "listen": "127.0.0.1", "listen_port": 1080 }
                ]
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(proxy_port(&non_http_only), None);
        assert_eq!(
            proxy_addr(&non_http_only),
            Some("socks5://127.0.0.1:1080".into())
        );
    }

    #[test]
    fn load_inbounds_reads_file_and_reports_errors() {
        let dir = crate::test_support::TempDir::new("clashtui-sb-inbounds");
        let file = dir.join("config.json");
        std::fs::write(
            &file,
            r#"{"outbounds":[{"type":"direct","tag":"direct"}],"inbounds":[{"type":"mixed","listen":"127.0.0.1","listen_port":2080}],"route":{"rules":[{"outbound":"direct"}]}}"#,
        )
        .unwrap();

        let inbounds = load_inbounds(&file).unwrap();
        assert_eq!(proxy_port(&inbounds), Some(2080));
        assert!(
            parse_inbounds_str(r#"{"inbounds":null}"#)
                .unwrap()
                .is_empty()
        );
        assert!(parse_inbounds_str(r#"{}"#).unwrap().is_empty());

        assert!(load_inbounds(&dir.join("missing.json")).is_err());
        std::fs::write(&file, "{not json").unwrap();
        assert!(load_inbounds(&file).is_err());
    }
}
