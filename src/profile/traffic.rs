use std::collections::HashMap;

use super::{collect_mihomo_profile_providers, template};
use crate::config::{CONFIG, Config, CoreType, database::ProfileType};
use crate::http;

pub(crate) fn human_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit_idx = 0;
    while size >= 1024.0 && unit_idx < UNITS.len() - 1 {
        size /= 1024.0;
        unit_idx += 1;
    }
    if unit_idx == 0 {
        format!("{size:.0} {}", UNITS[unit_idx])
    } else {
        format!("{size:.1} {}", UNITS[unit_idx])
    }
}

/// Traffic usage info parsed from `subscription-userinfo` HTTP header.
#[derive(Debug, Clone, Default)]
pub(crate) struct TrafficInfo {
    pub upload: u64,
    pub download: u64,
    pub total: u64,
    pub expire: u64,
}

/// Parse `subscription-userinfo` header value (`upload=123; download=456; total=789; expire=...`).
pub(super) fn parse_traffic_info(header_value: &str) -> TrafficInfo {
    let mut info = TrafficInfo::default();
    for part in header_value.split(';') {
        if let Some((key, value)) = part.trim().split_once('=') {
            let value: u64 = value.trim().parse().unwrap_or(0);
            match key.trim() {
                "upload" => info.upload = value,
                "download" => info.download = value,
                "total" => info.total = value,
                "expire" => info.expire = value,
                _ => {}
            }
        }
    }
    info
}

fn traffic_percentage(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64 * 100.0).min(100.0)
    }
}

fn format_traffic_entry(name: &str, url: &str, info: &TrafficInfo) -> [String; 2] {
    let domain = http::extract_domain(url).unwrap_or(url);
    let used = info.upload + info.download;
    let total_str = if info.total == 0 {
        "unlimited".to_owned()
    } else {
        format!(
            "{} ({:.0}%)",
            human_bytes(info.total),
            traffic_percentage(used, info.total)
        )
    };
    [
        format!("[{name}] {domain}"),
        format!("  [Used: {} / {}]", human_bytes(used), total_str),
    ]
}

fn fetch_traffic_info_with(
    cfg: &Config,
    url: &str,
    proxy_addr: Option<&str>,
) -> Option<TrafficInfo> {
    http::fetch_subscription_userinfo_with(cfg, url, proxy_addr)
        .ok()
        .flatten()
        .map(|header| parse_traffic_info(&header))
}

/// Collect formatted traffic lines for a profile and its proxy-provider URLs, reusing `cached`
/// entries where available and returning newly fetched `(url, TrafficInfo)` pairs for caching.
pub(crate) fn collect_profile_traffic(
    name: &str,
    cached: &HashMap<String, TrafficInfo>,
) -> (Vec<String>, Vec<(String, TrafficInfo)>) {
    let pf = CONFIG.profile_for_core(name);
    let with_proxy = pf.as_ref().is_some_and(|p| p.update_with_proxy);

    let mut lines = Vec::new();
    let mut urls_to_fetch: Vec<(String, String)> = Vec::new();

    if let Some(ref p) = pf
        && let ProfileType::Url(ref url) = p.kind
    {
        if let Some(info) = cached.get(url) {
            lines.extend(format_traffic_entry(name, url, info));
        } else {
            urls_to_fetch.push((name.to_owned(), url.clone()));
        }
    }

    let mut pp_urls: Vec<(String, String)> = Vec::new();
    if let Some(ref p) = pf {
        let groups = template::read_profile_ppg_for_core(p.core, name).unwrap_or_default();
        if p.core == CoreType::Mihomo {
            for resource in collect_mihomo_profile_providers(&CONFIG, p, &groups) {
                pp_urls.push((resource.name, resource.url));
            }
        } else {
            for providers in groups.values() {
                for (pp_name, pp_url) in providers {
                    if !pp_urls.iter().any(|(_, u)| u == pp_url) {
                        pp_urls.push((pp_name.clone(), pp_url.clone()));
                    }
                }
            }
        }
    }

    for (pp_name, pp_url) in pp_urls {
        if !urls_to_fetch.iter().any(|(_, u)| u == &pp_url) {
            urls_to_fetch.push((pp_name, pp_url));
        }
    }

    let proxy_addr = if !urls_to_fetch.is_empty() && with_proxy {
        match crate::api::resolve_proxy_addr(&CONFIG, CONFIG.current_core()) {
            Ok(addr) => Some(addr),
            Err(_) => {
                if lines.is_empty() {
                    lines.push("No traffic data available.".to_owned());
                }
                return (lines, Vec::new());
            }
        }
    } else {
        None
    };

    let fetched = http::parallel_map(
        urls_to_fetch,
        http::DEFAULT_CONCURRENCY,
        |(entry_name, entry_url)| {
            fetch_traffic_info_with(&CONFIG, &entry_url, proxy_addr.as_deref())
                .map(|info| (entry_name, entry_url, info))
        },
    );

    let mut new_entries = Vec::new();
    for (entry_name, entry_url, info) in fetched.into_iter().flatten() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend(format_traffic_entry(&entry_name, &entry_url, &info));
        new_entries.push((entry_url, info));
    }

    if lines.is_empty() {
        lines.push("No traffic data available.".to_owned());
    }
    (lines, new_entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_traffic_info_handles_valid_partial_and_malformed_headers() {
        let full = parse_traffic_info("upload=1000; download=2000; total=5000; expire=1234567890");
        assert_eq!(
            (full.upload, full.download, full.total, full.expire),
            (1000, 2000, 5000, 1234567890)
        );

        let spaced = parse_traffic_info(" upload = 1024 ; foo = bar ; invalid ; download = 2048 ");
        assert_eq!(
            (spaced.upload, spaced.download, spaced.total, spaced.expire),
            (1024, 2048, 0, 0)
        );

        let bad = parse_traffic_info("upload=abc; download=200");
        assert_eq!((bad.upload, bad.download), (0, 200));

        let empty = parse_traffic_info("");
        assert_eq!(
            (empty.upload, empty.download, empty.total, empty.expire),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn traffic_formatting_units_and_percentages() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1023), "1023 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(1_048_576), "1.0 MB");
        assert_eq!(human_bytes(1_073_741_824), "1.0 GB");
        assert_eq!(human_bytes(1_099_511_627_776), "1.0 TB");

        assert!((traffic_percentage(50, 200) - 25.0).abs() < 0.01);
        assert_eq!(traffic_percentage(100, 0), 0.0);
        assert_eq!(traffic_percentage(200, 100), 100.0);

        let limited = parse_traffic_info("upload=123456789; download=987654321; total=5368709120");
        assert_eq!(
            format_traffic_entry("sub", "https://sub.example.com/path", &limited),
            [
                "[sub] sub.example.com".to_owned(),
                "  [Used: 1.0 GB / 5.0 GB (21%)]".to_owned(),
            ]
        );

        let unlimited = parse_traffic_info("upload=5242880; download=0; total=0");
        assert_eq!(
            format_traffic_entry("bak", "https://pp.example.com/sub", &unlimited),
            [
                "[bak] pp.example.com".to_owned(),
                "  [Used: 5.0 MB / unlimited]".to_owned(),
            ]
        );
    }
}
