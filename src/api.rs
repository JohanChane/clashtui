use crate::config::{CONFIG, Config, CoreType};
use anyhow::{Context, Result, bail};
use minreq::Method;
use std::path::Path;

pub mod core_detect;
pub mod proxies;
pub mod types;
mod utils;

use utils::*;

const DEFAULT_PAYLOAD: &str = r#"{"path": "", "payload": ""}"#;

mod headers {
    pub const AUTHORIZATION: &str = "authorization";
}

pub mod control {
    use super::*;

    /// Restart clash core via HTTP POST `/restart`.
    pub fn restart() -> Result<()> {
        request(Method::Post, "/restart", Some(DEFAULT_PAYLOAD.to_owned()))?;
        Ok(())
    }
}

pub mod cache {
    use super::*;

    /// Flush fake-IP cache (`POST /cache/fakeip/flush`).
    pub fn flush_fakeip() -> Result<()> {
        request(Method::Post, "/cache/fakeip/flush", None)?;
        Ok(())
    }

    /// Flush DNS cache (`POST /cache/dns/flush`).
    pub fn flush_dns() -> Result<()> {
        request(Method::Post, "/cache/dns/flush", None)?;
        Ok(())
    }
}

pub mod geo {
    use super::*;

    /// Update GEO databases (`POST /configs/geo`).
    pub fn upgrade_geo() -> Result<()> {
        request(Method::Post, "/configs/geo", None)?;
        Ok(())
    }
}

pub mod config {
    use super::*;

    pub fn fetch_from(controller: &str, secret: Option<&str>) -> Result<serde_json::Value> {
        let response = request_to(
            Method::Get,
            controller,
            secret,
            "/configs",
            None,
            CONFIG.http_timeout(),
        )?;
        response.json().context("Failed to parse GET /configs JSON")
    }

    pub fn fetch() -> Result<types::ClashConfig> {
        request(Method::Get, "/configs", None)?
            .json()
            .context("Failed to parse GET /configs JSON")
    }

    pub(crate) fn reload_to<S: AsRef<str>>(
        controller: &str,
        secret: Option<&str>,
        timeout_secs: u64,
        path: S,
    ) -> Result<()> {
        request_to(
            Method::Put,
            controller,
            secret,
            "/configs?force=true",
            Some(
                serde_json::json!({
                    "path": path.as_ref(),
                    "payload": ""
                })
                .to_string(),
            ),
            timeout_secs,
        )?;
        Ok(())
    }

    pub fn patch(payload: String) -> Result<()> {
        request(Method::Patch, "/configs", Some(payload))?;
        Ok(())
    }
}

pub fn core_api_running_in(cfg: &Config, core: CoreType) -> bool {
    let controller = cfg.controller(core);
    let secret = cfg.secret(core);
    matches!(
        core_detect::probe_from(&controller, secret.as_deref(), cfg.http_timeout()),
        Ok((running, _)) if running == core
    )
}

/// Resolve the active or configured HTTP proxy address (`http://host:port`) for `core`.
///
/// Prefers live `/configs` (`mixed-port`, then `port`) when `core`'s API is running and
/// confirmed to serve `core`; otherwise falls back to sing-box runtime `inbounds` or
/// `cfg.proxy_addr(core)`.
pub fn resolve_proxy_addr(cfg: &Config, core: CoreType) -> Result<String> {
    resolve_proxy_endpoint_for(cfg, core).map(|(addr, _)| addr)
}

/// Resolve the active or configured HTTP proxy port for `core`.
pub fn resolve_core_proxy_port_in(cfg: &Config, core: CoreType) -> Result<u16> {
    resolve_proxy_endpoint_for(cfg, core).map(|(_, port)| port)
}

fn resolve_proxy_endpoint_for(cfg: &Config, core: CoreType) -> Result<(String, u16)> {
    let path = &cfg.cfg_file.section(core).core.config_path;
    let singbox_config =
        (core == CoreType::Singbox && !path.as_os_str().is_empty()).then_some(path.as_path());
    let controller = cfg.controller(core);
    let secret = cfg.secret(core);
    let proxy_addr = cfg.proxy_addr(core);
    resolve_proxy_endpoint_with(
        core,
        || {
            if !core_api_running_in(cfg, core) {
                return None;
            }
            config::fetch_from(&controller, secret.as_deref()).ok()
        },
        singbox_config,
        proxy_addr.as_deref(),
    )
}

fn resolve_proxy_endpoint_with(
    core: CoreType,
    fetch_live_config: impl FnOnce() -> Option<serde_json::Value>,
    singbox_config_path: Option<&Path>,
    configured_proxy_addr: Option<&str>,
) -> Result<(String, u16)> {
    if let Some(response) = fetch_live_config()
        && let Ok(port) = select_proxy_port(
            valid_port(response.get("mixed-port")),
            valid_port(response.get("port")),
        )
    {
        return Ok((format!("http://127.0.0.1:{port}"), port));
    }

    if core == CoreType::Singbox
        && let Some(path) = singbox_config_path.filter(|p| !p.as_os_str().is_empty())
        && let Ok(inbounds) = crate::config::singbox::load_inbounds(path)
        && let Some(addr) = crate::config::singbox::proxy_addr(&inbounds)
        && let Some(port) = crate::config::singbox::proxy_port(&inbounds)
    {
        return Ok((addr, port));
    }

    if let Some(addr) = configured_proxy_addr
        && let Some(port) = parse_addr_port(addr)
    {
        return Ok((addr.to_owned(), port));
    }

    bail!("No proxy port configured or running for {core}")
}

fn parse_addr_port(addr: &str) -> Option<u16> {
    addr.rsplit_once(':')?
        .1
        .parse::<u16>()
        .ok()
        .filter(|&port| port != 0)
}

fn valid_port(value: Option<&serde_json::Value>) -> Option<u16> {
    value?.as_u64()?.try_into().ok().filter(|port| *port != 0)
}

fn select_proxy_port(mixed_port: Option<u16>, port: Option<u16>) -> Result<u16> {
    mixed_port
        .filter(|v| *v != 0)
        .or(port.filter(|v| *v != 0))
        .context("Target core has no valid mixed-port or port")
}

pub mod connection {
    use super::*;

    use serde::Deserialize;

    #[cfg_attr(test, derive(Debug))]
    #[derive(Deserialize, Default)]
    #[serde(rename_all = "camelCase", default)]
    pub struct ConnInfo {
        pub download_total: u64,
        pub upload_total: u64,
        pub connections: Option<Vec<Conn>>,
    }

    #[cfg_attr(test, derive(Debug, Clone))]
    #[derive(Deserialize)]
    pub struct Conn {
        pub id: String,
        pub metadata: ConnMetaData,
        pub upload: u64,
        pub download: u64,
        pub chains: Vec<String>,
        #[serde(default)]
        pub rule: Option<String>,
    }

    #[cfg_attr(test, derive(Debug, Clone))]
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ConnMetaData {
        pub host: String,
        #[serde(default)]
        pub remote_destination: String,
        #[serde(default)]
        pub destination_port: String,
        #[serde(default, rename = "destinationIP")]
        pub destination_ip: Option<String>,
    }

    /// Fetch active connections (`GET /connections`).
    pub fn get_connections() -> Result<ConnInfo> {
        request(Method::Get, "/connections", None)?
            .json()
            .context("Failed to parse GET /connections JSON")
    }

    /// Terminate all active connections (`DELETE /connections`).
    pub fn terminate_all_connections() -> Result<()> {
        request(Method::Delete, "/connections", None)?;
        Ok(())
    }

    /// Terminate a single connection (`DELETE /connections/{id}`).
    pub fn terminate_connection(id: &str) -> Result<()> {
        request(Method::Delete, &format!("/connections/{id}"), None)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::connection::*;
    use super::*;
    use crate::test_support::TempDir;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn port_fallback_and_validation() {
        assert_eq!(select_proxy_port(Some(0), Some(7890)).unwrap(), 7890);
        assert_eq!(select_proxy_port(Some(7891), Some(7890)).unwrap(), 7891);
        assert!(select_proxy_port(None, Some(0)).is_err());
        for value in [
            serde_json::json!(-1),
            serde_json::json!(65536),
            serde_json::json!("bad"),
        ] {
            assert!(valid_port(Some(&value)).is_none());
        }
    }

    #[test]
    fn resolve_proxy_endpoint_prefers_live_then_inbounds_then_configured_addr() {
        let dir = TempDir::new("clashtui-var-port");
        let cfg = dir.join("config.json");
        std::fs::write(
            &cfg,
            r#"{"inbounds":[{"type":"tun","address":["172.18.0.1/30"]},{"type":"mixed","listen":"127.0.0.1","listen_port":2080}]}"#,
        )
        .unwrap();

        let live_port = Some(serde_json::json!({"port": 7891, "mixed-port": 7890}));
        assert_eq!(
            resolve_proxy_endpoint_with(
                CoreType::Singbox,
                || live_port.clone(),
                Some(&cfg),
                Some("http://127.0.0.1:9999"),
            )
            .unwrap(),
            ("http://127.0.0.1:7890".to_owned(), 7890)
        );

        let zero_api = Some(serde_json::json!({"port": 0, "mixed-port": 0}));
        assert_eq!(
            resolve_proxy_endpoint_with(
                CoreType::Singbox,
                || zero_api.clone(),
                Some(&cfg),
                Some("http://127.0.0.1:9999"),
            )
            .unwrap(),
            ("http://127.0.0.1:2080".to_owned(), 2080)
        );

        assert_eq!(
            resolve_proxy_endpoint_with(
                CoreType::Mihomo,
                || None,
                None,
                Some("http://127.0.0.1:7890"),
            )
            .unwrap(),
            ("http://127.0.0.1:7890".to_owned(), 7890)
        );
        assert!(resolve_proxy_endpoint_with(CoreType::Mihomo, || None, None, None).is_err());

        std::fs::write(
            &cfg,
            r#"{"inbounds":[{"type":"http","listen":"127.0.0.1","listen_port":8080}]}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_proxy_endpoint_with(CoreType::Singbox, || zero_api.clone(), Some(&cfg), None)
                .unwrap(),
            ("http://127.0.0.1:8080".to_owned(), 8080)
        );

        std::fs::write(
            &cfg,
            r#"{"inbounds":[{"type":"socks","listen":"127.0.0.1","listen_port":1080}]}"#,
        )
        .unwrap();
        assert!(
            resolve_proxy_endpoint_with(CoreType::Singbox, || zero_api.clone(), Some(&cfg), None)
                .is_err()
        );
        assert!(
            resolve_proxy_endpoint_with(CoreType::Singbox, || zero_api.clone(), None, None)
                .is_err()
        );
    }

    #[test]
    fn request_to_rejects_non_2xx_across_methods() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for idx in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let resp: &[u8] = match idx {
                    0 => b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    1 => b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 10\r\nConnection: close\r\n\r\nbad secret",
                    _ => b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 5\r\nConnection: close\r\n\r\nboom!",
                };
                let _ = stream.write_all(resp);
                let _ = stream.flush();
            }
        });

        assert!(request_to(Method::Post, &url, None, "/restart", None, 2).is_ok());

        let err_401 = request_to(Method::Patch, &url, None, "/configs", None, 2)
            .unwrap_err()
            .to_string();
        assert!(err_401.contains("HTTP 401") && err_401.contains("bad secret"));

        let err_500 = request_to(Method::Put, &url, None, "/proxies/Select", None, 2)
            .unwrap_err()
            .to_string();
        assert!(err_500.contains("HTTP 500") && err_500.contains("boom!"));

        server.join().unwrap();
    }

    fn load_singbox_connections() -> ConnInfo {
        serde_json::from_str(&crate::test_support::read_fixture(
            "tests/apidata/sing-box/connections.json",
        ))
        .unwrap()
    }

    #[test]
    fn singbox_connections_deserialization() {
        let info = load_singbox_connections();
        assert!(info.download_total > 0);
        assert!(info.upload_total > 0);
        let conns = info.connections.unwrap();
        assert!(!conns[0].chains.is_empty());
        assert!(conns[0].metadata.destination_ip.is_some());
        for conn in &conns {
            assert!(conn.rule.is_some());
        }
        let dns = conns
            .iter()
            .find(|c| c.metadata.destination_port == "53" && c.metadata.host.is_empty())
            .expect("DNS connection without host missing");
        assert!(dns.metadata.destination_ip.is_some());
        assert!(!dns.chains.is_empty());
        assert!(dns.rule.is_some());
    }
}
