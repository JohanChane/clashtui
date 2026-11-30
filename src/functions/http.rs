//! External HTTP client helpers for subscription downloads, provider fetches, and URL parsing.

use crate::config::{CONFIG, CoreType};

const DEFAULT_TIMEOUT: u64 = 5;
const HEADER_USER_AGENT: &str = "user-agent";
const HEADER_AUTHORIZATION: &str = "authorization";

type Result<T, E = minreq::Error> = core::result::Result<T, E>;

fn timeout_secs() -> u64 {
    CONFIG.cfg_file.timeout.unwrap_or(DEFAULT_TIMEOUT)
}

fn default_user_agent() -> &'static str {
    CONFIG.global_ua.as_deref().unwrap_or_else(|| {
        if CONFIG.core_type() == CoreType::Singbox {
            "sing-box"
        } else {
            "clash.meta"
        }
    })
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

fn build_get_request(url: &str, with_proxy: bool) -> Result<minreq::Request> {
    let (clean_url, auth_header) = strip_userinfo(url);
    let mut req = minreq::get(&clean_url)
        .with_timeout(timeout_secs())
        .with_header(HEADER_USER_AGENT, default_user_agent());
    if with_proxy {
        let proxy_addr = CONFIG.proxy_addr_for_core().ok_or_else(|| {
            minreq::Error::IoError(std::io::Error::other(format!(
                "No proxy port configured for {}",
                CONFIG.core_type()
            )))
        })?;
        req = req.with_proxy(minreq::Proxy::new(proxy_addr)?);
    }
    if let Some(auth) = auth_header {
        req = req.with_header(HEADER_AUTHORIZATION, auth);
    }
    Ok(req)
}

pub fn download_profile(url: &str, with_proxy: bool) -> Result<minreq::ResponseLazy> {
    build_get_request(url, with_proxy)?.send_lazy()
}

pub fn fetch_subscription_userinfo(url: &str, with_proxy: bool) -> Result<Option<String>> {
    let resp = build_get_request(url, with_proxy)?.send()?;
    Ok(resp.headers.get("subscription-userinfo").cloned())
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
}
