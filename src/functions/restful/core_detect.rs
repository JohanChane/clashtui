use anyhow::{Context, ensure};
use serde::Deserialize;

use super::*;
use crate::config::CoreType;

/// Response from the `/version` endpoint.
///
/// Sing-box >=1.13.x also returns `"meta": true` in its clash API emulation,
/// so we detect by the `version` string contents instead.
#[derive(Deserialize)]
struct VersionResponse {
    version: String,
}

fn parse_version(v: VersionResponse) -> (CoreType, String) {
    let core = if v.version.contains("sing-box") {
        CoreType::Singbox
    } else {
        CoreType::Mihomo
    };
    (core, v.version)
}

pub(crate) fn probe_from(
    controller: &str,
    secret: Option<&str>,
    timeout_secs: u64,
) -> Result<(CoreType, String)> {
    let response = request_to(
        Method::Get,
        controller,
        secret,
        "/version",
        None,
        timeout_secs,
    )?;
    let parsed: VersionResponse = response
        .json()
        .context("Failed to parse GET /version JSON")?;
    Ok(parse_version(parsed))
}

fn verify_core_match(expected: CoreType, running: CoreType, version: String) -> Result<String> {
    ensure!(
        running == expected,
        "API returned {running} data, but {expected} is configured"
    );
    Ok(version)
}

/// Probe `GET /version` against `core`'s configured controller and secret.
pub fn probe_core(core: CoreType) -> Result<(CoreType, String)> {
    probe_from(
        CONFIG.controller(core),
        CONFIG.secret(core),
        CONFIG.http_timeout(),
    )
}

/// Probe `GET /version` for the currently selected core.
pub fn probe() -> Result<(CoreType, String)> {
    probe_core(CONFIG.current_core())
}

/// Verify that the running API at `expected`'s controller actually serves `expected`.
pub fn ensure_core_matches(expected: CoreType) -> Result<String> {
    let (running, version) = probe_core(expected)?;
    verify_core_match(expected, running, version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn detect_singbox_from_version_string() {
        let json = r#"{"meta": true, "premium": true, "version": "sing-box 1.13.11"}"#;
        let v: VersionResponse = serde_json::from_str(json).unwrap();
        assert!(v.version.contains("sing-box"));
    }

    #[test]
    fn detect_mihomo_from_version_string() {
        let json = r#"{"meta": true, "version": "v1.18.10"}"#;
        let v: VersionResponse = serde_json::from_str(json).unwrap();
        assert!(!v.version.contains("sing-box"));
    }

    #[test]
    fn verify_core_match_rejects_mismatch_with_clear_message() {
        assert_eq!(
            verify_core_match(CoreType::Mihomo, CoreType::Mihomo, "v1.18.10".into()).unwrap(),
            "v1.18.10"
        );
        let err = verify_core_match(CoreType::Mihomo, CoreType::Singbox, "sing-box 1.13".into())
            .unwrap_err()
            .to_string();
        assert_eq!(err, "API returned sing-box data, but mihomo is configured");
    }

    #[test]
    fn probe_from_sends_bearer_secret_and_rejects_non_2xx() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for idx in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(req.starts_with("GET /version "));
                let response: &[u8] = match idx {
                    0 => {
                        assert!(
                            req.to_ascii_lowercase()
                                .contains("authorization: bearer top-secret"),
                            "missing Authorization header in request: {req:?}"
                        );
                        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 31\r\nConnection: close\r\n\r\n{\"version\":\"sing-box 1.13.11\"}"
                    }
                    1 => {
                        b"HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: 26\r\nConnection: close\r\n\r\n{\"message\":\"unauthorized\"}"
                    }
                    _ => {
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    }
                };
                stream.write_all(response).unwrap();
                stream.flush().unwrap();
            }
        });

        let (core, version) = probe_from(&url, Some("top-secret"), 2).unwrap();
        assert_eq!(core, CoreType::Singbox);
        assert_eq!(version, "sing-box 1.13.11");

        let err_401 = probe_from(&url, None, 2).unwrap_err().to_string();
        assert!(err_401.contains("HTTP 401"), "unexpected error: {err_401}");
        assert!(
            err_401.contains("unauthorized"),
            "missing body snippet: {err_401}"
        );

        let err_503 = probe_from(&url, None, 2).unwrap_err().to_string();
        assert!(err_503.contains("HTTP 503"), "unexpected error: {err_503}");

        server.join().unwrap();
    }
}
