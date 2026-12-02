//! Parse runtime `inbounds` from a `sing-box` JSON config file.
//!
//! `sing-box`'s Clash API `GET /configs` does not expose `inbounds` (it always returns
//! zero values for `*-port`, `allow-lan`, `ipv6`, and `null` for `tun`), so both the
//! Status tab and the `${proxy_port}` script variable read `inbounds` from `config.json`.

use anyhow::{Context, Result};
use serde_json::Value;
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

pub fn load_inbounds(path: &Path) -> Result<Vec<SingboxInbound>> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let root: Value = serde_json::from_str(&content)
        .with_context(|| format!("Failed to parse JSON in {}", path.display()))?;
    Ok(parse_inbounds(&root))
}

pub fn parse_inbounds(root: &Value) -> Vec<SingboxInbound> {
    let Some(items) = root.get("inbounds").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut inbounds = Vec::new();
    for item in items {
        let Some(inbound_type) = non_empty_str(item.get("type")) else {
            continue;
        };
        if inbound_type == "tun" {
            let stack = non_empty_str(item.get("stack")).map(ToOwned::to_owned);
            let address = tun_addresses(item)
                .into_iter()
                .next()
                .map(ToOwned::to_owned);
            inbounds.push(SingboxInbound::Tun { stack, address });
            continue;
        }
        let Some(listen_port) = item
            .get("listen_port")
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| *port != 0)
        else {
            continue;
        };
        let listen = non_empty_str(item.get("listen")).map(ToOwned::to_owned);
        inbounds.push(SingboxInbound::Listener {
            inbound_type: inbound_type.to_owned(),
            listen,
            listen_port,
        });
    }
    inbounds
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

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

pub fn string_values(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::String(_)) => non_empty_str(value).into_iter().collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| non_empty_str(Some(v)))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn tun_addresses(tun: &Value) -> Vec<&str> {
    let mut out = string_values(tun.get("address"));
    out.extend(string_values(tun.get("inet4_address")));
    out.extend(string_values(tun.get("inet6_address")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_override_configs() {
        let with_tun: Value = serde_json::from_str(include_str!(
            "../../contrib/default_configs/sing-box/core_override_config.json"
        ))
        .unwrap();
        let inbounds = parse_inbounds(&with_tun);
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

        let no_tun: Value = serde_json::from_str(include_str!(
            "../../contrib/default_configs/sing-box/core_override_config_no_tun.json"
        ))
        .unwrap();
        let inbounds = parse_inbounds(&no_tun);
        assert_eq!(
            inbounds,
            vec![SingboxInbound::Listener {
                inbound_type: "mixed".into(),
                listen: Some("127.0.0.1".into()),
                listen_port: 2080,
            }]
        );
        assert_eq!(proxy_port(&inbounds), Some(2080));
    }

    #[test]
    fn formats_tun_variants_and_ipv6_listeners() {
        let cfg = serde_json::json!({
            "inbounds": [
                { "type": "tun", "stack": "mixed", "address": "172.18.0.1/30" },
                { "type": "tun", "stack": "gvisor" },
                { "type": "tun", "inet4_address": ["172.19.0.1/30"] },
                { "type": "tun" },
                { "type": "mixed", "listen": "::", "listen_port": 7890 },
                { "type": "http", "listen": "::1", "listen_port": 8080 },
                { "type": "socks", "listen_port": 1080 },
                { "type": "http", "listen": "127.0.0.1", "listen_port": 0 },
                { "type": "http", "listen": "127.0.0.1", "listen_port": 70000 }
            ]
        });
        let lines: Vec<String> = parse_inbounds(&cfg)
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
        let mixed_local_and_lan = parse_inbounds(&serde_json::json!({
            "inbounds": [
                { "type": "socks", "listen": "127.0.0.1", "listen_port": 1080 },
                { "type": "http", "listen": "127.0.0.1", "listen_port": 8080 },
                { "type": "mixed", "listen": "192.168.1.2", "listen_port": 2081 },
                { "type": "mixed", "listen": "127.0.0.1", "listen_port": 2080 }
            ]
        }));
        assert_eq!(proxy_port(&mixed_local_and_lan), Some(2080));

        let http_only = parse_inbounds(&serde_json::json!({
            "inbounds": [
                { "type": "socks", "listen": "127.0.0.1", "listen_port": 1080 },
                { "type": "http", "listen": "::", "listen_port": 8080 }
            ]
        }));
        assert_eq!(proxy_port(&http_only), Some(8080));

        let non_http_only = parse_inbounds(&serde_json::json!({
            "inbounds": [
                { "type": "tun", "address": ["172.18.0.1/30"] },
                { "type": "socks", "listen": "127.0.0.1", "listen_port": 1080 }
            ]
        }));
        assert_eq!(proxy_port(&non_http_only), None);
    }

    #[test]
    fn load_inbounds_reads_file_and_reports_errors() {
        let dir = std::env::temp_dir().join(format!("clashtui-sb-inbounds-{}", fastrand::u32(..)));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        std::fs::write(
            &file,
            r#"{"inbounds":[{"type":"mixed","listen":"127.0.0.1","listen_port":2080}]}"#,
        )
        .unwrap();

        let inbounds = load_inbounds(&file).unwrap();
        assert_eq!(proxy_port(&inbounds), Some(2080));

        assert!(load_inbounds(&dir.join("missing.json")).is_err());
        std::fs::write(&file, "{not json").unwrap();
        assert!(load_inbounds(&file).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
