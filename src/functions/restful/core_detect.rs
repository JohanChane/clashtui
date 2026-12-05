use serde::Deserialize;

use super::*;

/// Response from the `/version` endpoint.
///
/// Sing-box ≥1.13.x also returns `"meta": true` in its clash API emulation,
/// so we detect by the `version` string contents instead.
#[derive(Deserialize)]
struct VersionResponse {
    version: String,
}

fn parse_version(v: VersionResponse) -> (crate::config::CoreType, String) {
    let core = if v.version.contains("sing-box") {
        crate::config::CoreType::Singbox
    } else {
        crate::config::CoreType::Mihomo
    };
    (core, v.version)
}

fn probe_from(
    controller: &str,
    secret: Option<&str>,
    timeout_secs: u64,
) -> Result<(crate::config::CoreType, String)> {
    let response = request_to(
        Method::Get,
        controller,
        secret,
        "/version",
        None,
        timeout_secs,
    )?;
    if !(200..300).contains(&response.status_code) {
        return Err(minreq::Error::IoError(std::io::Error::other(format!(
            "GET /version: HTTP {}",
            response.status_code
        ))));
    }
    response.json().map(parse_version)
}

/// Probe `GET /version` against `core`'s configured controller and secret.
/// Uses `request_to` directly so it honors `core` and bypasses `CORE_MISMATCH`.
pub fn probe_core(core: crate::config::CoreType) -> Result<(crate::config::CoreType, String)> {
    probe_from(CONFIG.controller(core), CONFIG.secret(core), timeout!())
}

/// Probe `GET /version` for the currently selected core.
pub fn probe() -> Result<(crate::config::CoreType, String)> {
    probe_core(CONFIG.current_core())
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
        assert_eq!(core, crate::config::CoreType::Singbox);
        assert_eq!(version, "sing-box 1.13.11");

        let err_401 = probe_from(&url, None, 2).unwrap_err().to_string();
        assert!(err_401.contains("HTTP 401"), "unexpected error: {err_401}");

        let err_503 = probe_from(&url, None, 2).unwrap_err().to_string();
        assert!(err_503.contains("HTTP 503"), "unexpected error: {err_503}");

        server.join().unwrap();
    }
}
