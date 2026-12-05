use crate::config::CONFIG;
use anyhow::{Context, Result};
use minreq::Method;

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
    pub fn restart(payload: Option<String>) -> Result<()> {
        request(
            Method::Post,
            "/restart",
            Some(payload.unwrap_or_else(|| DEFAULT_PAYLOAD.to_owned())),
        )?;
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

    pub fn reload<S: AsRef<str>>(path: S) -> Result<String> {
        reload_to(
            CONFIG.controller_for_core(),
            CONFIG.secret_for_core(),
            CONFIG.http_timeout(),
            path,
        )
    }

    pub(crate) fn reload_to<S: AsRef<str>>(
        controller: &str,
        secret: Option<&str>,
        timeout_secs: u64,
        path: S,
    ) -> Result<String> {
        let resp = request_to(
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
        resp.as_str()
            .map(str::to_owned)
            .context("PUT /configs returned non-UTF-8 body")
    }

    pub fn patch(payload: String) -> Result<String> {
        request(Method::Patch, "/configs", Some(payload))?
            .as_str()
            .map(str::to_owned)
            .context("PATCH /configs returned non-UTF-8 body")
    }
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
        #[cfg(test)]
        pub network: String,
        pub host: String,
        #[cfg(test)]
        #[serde(default)]
        pub process_path: String,
        #[serde(default)]
        pub remote_destination: String,
        #[serde(default, rename = "destinationPort")]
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

    /// Terminate a single connection (`DELETE /connections/{id}`), or all if `id` is `None`.
    pub fn terminate_connection(id: Option<String>) -> Result<bool> {
        let resp = request(
            Method::Delete,
            &format!(
                "/connections{}",
                id.map(|c| format!("/{c}")).unwrap_or_default()
            ),
            None,
        )?;
        let body = resp
            .as_str()
            .context("DELETE /connections returned non-UTF-8 body")?;
        log::debug!("terminate conn:{body}");
        Ok(body.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::connection::*;
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn default_payload_is_valid_json() {
        let parsed: serde_json::Value = serde_json::from_str(DEFAULT_PAYLOAD).unwrap();
        assert_eq!(parsed["path"], "");
        assert_eq!(parsed["payload"], "");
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
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/apidata/sing-box/connections.json"
        );
        let data = std::fs::read_to_string(path).unwrap();
        serde_json::from_str(&data).unwrap()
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
            assert_eq!(conn.metadata.process_path, "");
            assert!(conn.rule.is_some());
        }
        let udp = conns
            .iter()
            .find(|c| c.metadata.network == "udp")
            .expect("UDP connection missing");
        assert_eq!(udp.metadata.destination_port, "53");
        assert_eq!(udp.metadata.host, "");
    }
}
