//! External HTTP client helpers for subscription downloads, provider fetches, and URL parsing.

use crate::config::CONFIG;
use anyhow::{Context, Result, bail};
use std::sync::Mutex;

pub const DEFAULT_CONCURRENCY: usize = 8;

const HEADER_USER_AGENT: &str = "user-agent";
const HEADER_AUTHORIZATION: &str = "authorization";
const MAX_ERROR_BODY_CHARS: usize = 200;

/// Execute `f` across `items` on up to `limit` worker threads, preserving input order.
pub fn parallel_map<T: Send, R: Send>(
    items: Vec<T>,
    limit: usize,
    f: impl Fn(T) -> R + Sync,
) -> Vec<R> {
    let total = items.len();
    if total == 0 {
        return Vec::new();
    }
    let workers = limit.max(1).min(total);
    if workers == 1 {
        return items.into_iter().map(f).collect();
    }

    let queue = Mutex::new(items.into_iter().enumerate());
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..total).map(|_| None).collect());

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().unwrap().next();
                    let Some((idx, item)) = next else {
                        break;
                    };
                    let value = f(item);
                    results.lock().unwrap()[idx] = Some(value);
                }
            });
        }
    });

    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|slot| slot.expect("every item processed"))
        .collect()
}

/// Extract a concise, single-line diagnostic snippet from an HTTP error response body.
pub(crate) fn response_error_snippet(resp: &minreq::Response) -> String {
    let raw = match resp.as_str() {
        Ok(text) => text.trim(),
        Err(_) => return "(non-utf8 body)".to_owned(),
    };
    if raw.is_empty() {
        return String::new();
    }
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let snippet: String = chars.by_ref().take(MAX_ERROR_BODY_CHARS).collect();
    if chars.next().is_some() {
        format!("{snippet}...")
    } else {
        snippet
    }
}

pub(crate) fn ensure_http_success(resp: &minreq::Response, context: &str) -> Result<()> {
    if (200..300).contains(&resp.status_code) {
        return Ok(());
    }
    let snippet = response_error_snippet(resp);
    if snippet.is_empty() {
        bail!("{context}: HTTP {}", resp.status_code);
    }
    bail!("{context}: HTTP {}: {snippet}", resp.status_code);
}

fn send_get_with_config(
    cfg: &crate::config::Config,
    url: &str,
    with_proxy: bool,
) -> Result<minreq::Response> {
    let core = cfg.current_core();
    let proxy_addr = if with_proxy {
        Some(crate::functions::service::resolve_proxy_addr(cfg, core)?)
    } else {
        None
    };
    send_get_with(
        url,
        cfg.user_agent(core),
        cfg.http_timeout(),
        proxy_addr.as_deref(),
    )
}

pub fn download_profile(url: &str, with_proxy: bool) -> Result<Vec<u8>> {
    download_profile_with(&CONFIG, url, with_proxy)
}

pub(crate) fn download_profile_with(
    cfg: &crate::config::Config,
    url: &str,
    with_proxy: bool,
) -> Result<Vec<u8>> {
    Ok(send_get_with_config(cfg, url, with_proxy)?.into_bytes())
}

pub fn fetch_subscription_userinfo(url: &str, with_proxy: bool) -> Result<Option<String>> {
    let resp = send_get_with_config(&CONFIG, url, with_proxy)?;
    Ok(resp.headers.get("subscription-userinfo").cloned())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32);
        out.push(B64[((n >> 18) & 0x3F) as usize] as char);
        out.push(B64[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn strip_userinfo(url: &str) -> (String, Option<String>) {
    let Some(scheme_end) = url.find("://") else {
        return (url.to_string(), None);
    };
    let rest = &url[(scheme_end + 3)..];
    let at_pos = rest.find('@');
    let slash_pos = rest.find('/');
    let is_in_authority = match (at_pos, slash_pos) {
        (Some(a), Some(s)) => a < s,
        (Some(_), None) => true,
        _ => false,
    };
    if !is_in_authority {
        return (url.to_string(), None);
    }
    let userinfo = &rest[..at_pos.unwrap()];
    let auth_value = if userinfo.contains(':') {
        userinfo.to_string()
    } else {
        format!("{userinfo}:")
    };
    let auth_header = format!("Basic {}", base64_encode(auth_value.as_bytes()));
    let prefix = &url[..(scheme_end + 3)];
    let suffix = &rest[(at_pos.unwrap() + 1)..];
    (format!("{prefix}{suffix}"), Some(auth_header))
}

fn send_get_with(
    url: &str,
    user_agent: &str,
    timeout_secs: u64,
    proxy_addr: Option<&str>,
) -> Result<minreq::Response> {
    let (clean_url, auth_header) = strip_userinfo(url);
    let mut req = minreq::get(&clean_url)
        .with_timeout(timeout_secs)
        .with_header(HEADER_USER_AGENT, user_agent);
    if let Some(proxy_addr) = proxy_addr {
        let proxy = minreq::Proxy::new(proxy_addr)
            .with_context(|| format!("Invalid proxy address '{proxy_addr}'"))?;
        req = req.with_proxy(proxy);
    }
    if let Some(auth) = auth_header {
        req = req.with_header(HEADER_AUTHORIZATION, auth);
    }
    let target = extract_domain(&clean_url).unwrap_or(&clean_url);
    let resp = req.send().with_context(|| format!("GET {target} failed"))?;
    ensure_http_success(&resp, &format!("GET {target}"))?;
    Ok(resp)
}

pub fn extract_domain(url: &str) -> Option<&str> {
    let protocol_end = url.find("://")?;
    let rest = &url[(protocol_end + 3)..];
    let rest = if let Some(at_pos) = rest.find('@') {
        match rest.find('/') {
            Some(slash_pos) if at_pos < slash_pos => &rest[(at_pos + 1)..],
            None => &rest[(at_pos + 1)..],
            _ => rest,
        }
    } else {
        rest
    };
    Some(match rest.find('/') {
        Some(path_start) => &rest[..path_start],
        None => rest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn strip_token_from_github_url() {
        let url = "https://ghp_token@raw.githubusercontent.com/user/repo/main/config.yaml";
        let (clean, auth) = strip_userinfo(url);
        assert_eq!(
            clean,
            "https://raw.githubusercontent.com/user/repo/main/config.yaml"
        );
        assert_eq!(auth.unwrap(), "Basic Z2hwX3Rva2VuOg==");
    }

    #[test]
    fn strip_user_pass_from_url() {
        let url = "https://user:pass@example.com/path";
        let (clean, auth) = strip_userinfo(url);
        assert_eq!(clean, "https://example.com/path");
        assert_eq!(auth.unwrap(), "Basic dXNlcjpwYXNz");
    }

    #[test]
    fn no_userinfo_no_change() {
        let url = "https://example.com/path";
        let (clean, auth) = strip_userinfo(url);
        assert_eq!(clean, url);
        assert!(auth.is_none());
    }

    #[test]
    fn at_in_path_not_userinfo() {
        let url = "https://example.com/path?q=@test";
        let (clean, auth) = strip_userinfo(url);
        assert_eq!(clean, url);
        assert!(auth.is_none());
    }

    #[test]
    fn extract_domain_strips_userinfo_and_path() {
        assert_eq!(
            extract_domain("https://user:pass@example.com:8443/sub?a=1"),
            Some("example.com:8443")
        );
        assert_eq!(extract_domain("https://example.com"), Some("example.com"));
        assert_eq!(extract_domain("not-a-url"), None);
    }

    #[test]
    fn parallel_map_preserves_order_and_respects_concurrency_limit() {
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let input: Vec<usize> = (0..24).collect();
        let out = parallel_map(input, 4, |n| {
            let cur = active.fetch_add(1, Ordering::AcqRel) + 1;
            peak.fetch_max(cur, Ordering::AcqRel);
            std::thread::sleep(std::time::Duration::from_millis(5));
            active.fetch_sub(1, Ordering::AcqRel);
            n * 3 + 1
        });
        assert_eq!(out, (0..24).map(|n| n * 3 + 1).collect::<Vec<_>>());
        assert!(peak.load(Ordering::Acquire) <= 4);
    }

    #[test]
    fn send_get_rejects_non_2xx_and_preserves_2xx_bytes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for idx in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let resp: &[u8] = match idx {
                    0 => b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nproxies: []",
                    1 => b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 13\r\nConnection: close\r\n\r\ninvalid token",
                    2 => b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                    _ => b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 12\r\nConnection: close\r\n\r\nserver crash",
                };
                let _ = stream.write_all(resp);
                let _ = stream.flush();
            }
        });

        let ok_bytes = send_get_with(&format!("{base}/ok"), "test-ua", 2, None)
            .unwrap()
            .into_bytes();
        assert_eq!(ok_bytes, b"proxies: []");

        for (code, expected_body) in [
            ("HTTP 401", "invalid token"),
            ("HTTP 404", "not found"),
            ("HTTP 500", "server crash"),
        ] {
            let err = send_get_with(&format!("{base}/err"), "test-ua", 2, None)
                .unwrap_err()
                .to_string();
            assert!(err.contains(code), "missing {code} in {err}");
            assert!(
                err.contains(expected_body),
                "missing {expected_body} in {err}"
            );
        }

        server.join().unwrap();
    }
}
