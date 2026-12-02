use crate::config::CONFIG;
use minreq::Method;
use std::sync::atomic::{AtomicBool, Ordering};

#[macro_use]
mod utils;
pub mod core_detect;
pub mod types;

use utils::*;

static CORE_MISMATCH: AtomicBool = AtomicBool::new(false);

/// API-layer guard. CoreMonitor is the only writer: true while status is Mismatch.
pub fn set_core_mismatch(mismatch: bool) {
    CORE_MISMATCH.store(mismatch, Ordering::Release);
}

/// True when the running core does not match the configured core type.
pub fn is_core_mismatch() -> bool {
    CORE_MISMATCH.load(Ordering::Acquire)
}

const DEFAULT_PAYLOAD: &str = r#"'{"path": "", "payload": ""}'"#;
const DEFAULT_TIMEOUT: u64 = 5;

mod headers {
    pub const AUTHORIZATION: &str = "authorization";
}

type Result<T, E = minreq::Error> = core::result::Result<T, E>;

pub mod control {
    use super::*;

    /// Restart clash core via http
    ///
    /// usually, an empty str is returned
    pub fn restart(payload: Option<String>) -> Result<()> {
        request(
            Method::Post,
            "/restart",
            Some(payload.unwrap_or(DEFAULT_PAYLOAD.to_string())),
        )
        .map(|_| ())
    }

    /// Get clash core version
    ///
    /// for mihomo, it's like `{"meta": true, "version": "v1.1.1"}`
    pub fn version() -> Result<String> {
        request(Method::Get, "/version", None).and_then(|r| r.as_str().map(|s| s.to_owned()))
    }
}

pub mod cache {
    use super::*;

    /// Flush fake-IP cache
    ///
    /// API: POST /cache/fakeip/flush
    pub fn flush_fakeip() -> Result<()> {
        request(Method::Post, "/cache/fakeip/flush", None).map(|_| ())
    }

    /// Flush DNS cache
    ///
    /// API: POST /cache/dns/flush
    pub fn flush_dns() -> Result<()> {
        request(Method::Post, "/cache/dns/flush", None).map(|_| ())
    }
}

pub mod geo {
    use super::*;

    /// Update GEO databases
    ///
    /// API: POST /configs/geo
    pub fn upgrade_geo() -> Result<()> {
        request(Method::Post, "/configs/geo", None).map(|_| ())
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
            DEFAULT_TIMEOUT,
        )?;
        if !(200..300).contains(&response.status_code) {
            return Err(minreq::Error::IoError(std::io::Error::other(format!(
                "GET /configs: HTTP {}",
                response.status_code
            ))));
        }
        response.json()
    }

    pub fn fetch() -> Result<types::ClashConfig> {
        request(Method::Get, "/configs", None).and_then(|r| r.json())
    }

    pub fn reload<S: AsRef<str>>(path: S) -> Result<String> {
        request(
            Method::Put,
            "/configs?force=true",
            Some(
                serde_json::json!({
                    "path": path.as_ref(),
                    "payload": ""
                })
                .to_string(),
            ),
        )
        .and_then(|r| {
            if r.status_code >= 200 && r.status_code < 300 {
                r.as_str().map(|s| s.to_owned())
            } else {
                let body = r.as_str().unwrap_or("(non-utf8 body)");
                Err(minreq::Error::IoError(std::io::Error::other(format!(
                    "HTTP {}: {body}",
                    r.status_code
                ))))
            }
        })
    }

    pub fn patch(payload: String) -> Result<String> {
        request(Method::Patch, "/configs", Some(payload))
            .and_then(|r| r.as_str().map(|s| s.to_owned()))
    }
}

pub mod proxies;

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
    #[derive(Deserialize, serde::Serialize)]
    pub struct Conn {
        pub id: String,
        pub metadata: ConnMetaData,
        pub upload: u64,
        pub download: u64,
        #[allow(dead_code)]
        pub start: String,
        pub chains: Vec<String>,
        #[serde(default)]
        pub rule: Option<String>,
        #[allow(dead_code)]
        #[serde(default, rename = "rulePayload")]
        pub rule_payload: Option<String>,
    }

    #[cfg_attr(test, derive(Debug, Clone))]
    #[derive(Deserialize, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ConnMetaData {
        #[cfg_attr(not(test), allow(dead_code))]
        pub network: String,
        #[serde(rename = "type", default)]
        #[allow(dead_code)]
        pub ctype: String,
        pub host: String,
        #[serde(default)]
        #[allow(dead_code)]
        pub process: String,
        #[serde(default)]
        #[cfg_attr(not(test), allow(dead_code))]
        pub process_path: String,

        #[serde(rename = "sourceIP")]
        #[allow(dead_code)]
        pub source_ip: String,
        #[allow(dead_code)]
        pub source_port: String,
        #[serde(default)]
        pub remote_destination: String,
        #[serde(default, rename = "destinationPort")]
        pub destination_port: String,
        #[serde(default, rename = "destinationIP")]
        pub destination_ip: Option<String>,
        #[allow(dead_code)]
        #[serde(default, rename = "sniffHost")]
        pub sniff_host: Option<String>,
    }

    /// return [ConnInfo]
    pub fn get_connections() -> Result<ConnInfo> {
        request(Method::Get, "/connections", None).and_then(|r| r.json())
    }

    /// Terminate all active connections
    pub fn terminate_all_connections() -> Result<()> {
        request(Method::Delete, "/connections", None).map(|_| ())
    }

    /// if `id` is some, will try to terminate that connection,
    /// otherwise try to terminate **all** connections.
    ///
    /// Return true on success
    ///
    /// NOTE:
    /// Empty str is returned if connection is terminated successfully
    pub fn terminate_connection(id: Option<String>) -> Result<bool> {
        request(
            Method::Delete,
            &format!(
                "/connections{}",
                id.map(|c| format!("/{c}")).unwrap_or_default()
            ),
            None,
        )
        .and_then(|r| {
            r.as_str().map(|s| {
                // try to catch failure
                log::debug!("terminate conn:{s}");
                s.is_empty()
            })
        })
    }
}

pub mod api_log {

    pub struct LogEntry {
        pub type_: String,
        pub payload: String,
        pub time: String,
    }

    pub(crate) fn timestamp() -> String {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let days = secs / 86400;
        let time_of_day = secs % 86400;
        let hh = time_of_day / 3600;
        let mm = (time_of_day % 3600) / 60;
        let ss = time_of_day % 60;

        let mut y: i64 = 1970;
        let mut remaining_days = days;
        loop {
            let days_in_year = if is_leap(y) { 366 } else { 365 };
            if remaining_days < days_in_year {
                break;
            }
            remaining_days -= days_in_year;
            y += 1;
        }
        let dims: &[i64] = if is_leap(y) {
            &[31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
        } else {
            &[31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
        };
        let mut mo = 1;
        for dim in dims {
            if remaining_days < *dim {
                break;
            }
            remaining_days -= dim;
            mo += 1;
        }
        let yy = y % 100;
        let dd = remaining_days + 1;
        format!("{yy:02}-{mo:02}-{dd:02} {hh:02}:{mm:02}:{ss:02}")
    }

    fn is_leap(y: i64) -> bool {
        (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
    }
}

#[cfg(test)]
mod connection_tests {
    use super::connection::*;

    #[test]
    fn core_mismatch_flag_toggle() {
        assert!(!super::is_core_mismatch());
        super::set_core_mismatch(true);
        assert!(super::is_core_mismatch());
        super::set_core_mismatch(false);
        assert!(!super::is_core_mismatch());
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
