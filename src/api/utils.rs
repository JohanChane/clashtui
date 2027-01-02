use super::*;
use anyhow::Context;

fn method_str(method: &Method) -> &'static str {
    match method {
        Method::Get => "GET",
        Method::Head => "HEAD",
        Method::Post => "POST",
        Method::Put => "PUT",
        Method::Delete => "DELETE",
        Method::Connect => "CONNECT",
        Method::Options => "OPTIONS",
        Method::Trace => "TRACE",
        Method::Patch => "PATCH",
        Method::Custom(_) => "CUSTOM",
    }
}

pub fn request(
    method: minreq::Method,
    sub_url: &str,
    payload: Option<String>,
) -> Result<minreq::Response> {
    let controller = CONFIG.controller_for_core();
    let secret = CONFIG.secret_for_core();
    request_to(
        method,
        &controller,
        secret.as_deref(),
        sub_url,
        payload,
        CONFIG.http_timeout(),
    )
}

/// Explicit target for operations that must survive a change of selected core.
pub fn request_to(
    method: minreq::Method,
    controller: &str,
    secret: Option<&str>,
    sub_url: &str,
    payload: Option<String>,
    timeout_secs: u64,
) -> Result<minreq::Response> {
    let verb = method_str(&method);
    let endpoint = sub_url.split('?').next().unwrap_or(sub_url);
    let mut req = minreq::Request::new(method, format!("{controller}{sub_url}"));
    if let Some(kv) = payload {
        req = req
            .with_header("Content-Type", "application/json")
            .with_body(kv);
    }
    if let Some(s) = secret {
        req = req.with_header(headers::AUTHORIZATION, format!("Bearer {s}"));
    }
    let resp = req
        .with_timeout(timeout_secs)
        .send()
        .with_context(|| format!("{verb} {endpoint} failed"))?;
    crate::http::ensure_http_success(&resp, &format!("{verb} {endpoint}"))?;
    Ok(resp)
}
