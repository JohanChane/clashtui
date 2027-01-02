use crate::config::Config;
use crate::http::{self, DEFAULT_CONCURRENCY};
use anyhow::{Result, bail, ensure};
use serde_yml::Value;
use std::path::Path;

pub fn md5_hex(bytes: &[u8]) -> String {
    format!("{:x}", md5::compute(bytes))
}

pub fn mihomo_provider_cache_rel_path(url: &str) -> String {
    format!("proxies/{}", md5_hex(url.as_bytes()))
}

pub fn singbox_provider_cache_filename(url: &str) -> String {
    format!("{}.json", md5_hex(url.as_bytes()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceSection {
    ProxyProvider,
    RuleProvider,
}

impl std::fmt::Display for ResourceSection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResourceSection::ProxyProvider => write!(f, "proxy-provider"),
            ResourceSection::RuleProvider => write!(f, "rule-provider"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceFormat {
    Yaml,
    Json,
    Binary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetResource {
    pub name: String,
    pub url: String,
    pub path: String,
    pub section: ResourceSection,
    pub format: ResourceFormat,
}

#[derive(Clone, Debug)]
pub struct NetResourceUpdate {
    pub name: String,
    pub url: String,
    pub section: ResourceSection,
    pub ok: bool,
    pub used_cache: bool,
    pub error: Option<String>,
}

pub fn validate_resource_bytes(format: ResourceFormat, bytes: &[u8]) -> Result<()> {
    match format {
        ResourceFormat::Yaml => {
            if serde_yml::from_slice::<serde_yml::Mapping>(bytes).is_err() {
                bail!("Invalid YAML format");
            }
            Ok(())
        }
        ResourceFormat::Json => {
            if serde_json::from_slice::<serde_json::Value>(bytes).is_err() {
                bail!("Invalid JSON format");
            }
            Ok(())
        }
        ResourceFormat::Binary => {
            ensure!(!bytes.is_empty(), "Empty binary resource");
            Ok(())
        }
    }
}

pub fn format_net_updates(updates: &[NetResourceUpdate]) -> String {
    updates
        .iter()
        .map(|u| {
            let domain = http::extract_domain(&u.url).unwrap_or(&u.url);
            if u.ok && u.used_cache {
                format!(
                    "  {} {} {}: WARN (using cached copy) — {}",
                    u.section,
                    u.name,
                    domain,
                    u.error.as_deref().unwrap_or("download failed")
                )
            } else if u.ok {
                format!("  {} {} {}: ok", u.section, u.name, domain)
            } else {
                format!(
                    "  {} {} {}: FAILED — {}",
                    u.section,
                    u.name,
                    domain,
                    u.error.as_deref().unwrap_or("unknown")
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn ensure_net_updates_succeeded(updates: &[NetResourceUpdate], label: &str) -> Result<()> {
    let failures: Vec<String> = updates
        .iter()
        .filter(|u| !u.ok)
        .map(|u| {
            format!(
                "  {} {}: {} — {}",
                u.section,
                u.name,
                http::extract_domain(&u.url).unwrap_or(&u.url),
                u.error.as_deref().unwrap_or("unknown error")
            )
        })
        .collect();
    ensure!(
        failures.is_empty(),
        "Failed to download {label}:\n{}",
        failures.join("\n")
    );
    Ok(())
}

fn has_valid_cached_resource(path: &Path, format: ResourceFormat) -> bool {
    std::fs::read(path).is_ok_and(|bytes| validate_resource_bytes(format, &bytes).is_ok())
}

/// Download only net resources whose local cache files are currently missing on disk.
pub fn fetch_missing_net_resources(
    cfg: &Config,
    yaml: &serde_yml::Mapping,
    base_dir: &Path,
    proxy_addr: Option<&str>,
) -> Vec<NetResourceUpdate> {
    let missing: Vec<NetResource> = yaml
        .extract(&[
            ResourceSection::ProxyProvider,
            ResourceSection::RuleProvider,
        ])
        .into_iter()
        .filter(|resource| {
            !has_valid_cached_resource(&base_dir.join(&resource.path), resource.format)
        })
        .collect();
    fetch_net_resource_statuses_from_resources(cfg, &missing, base_dir, proxy_addr, false)
}

pub(crate) fn fetch_net_resource_statuses_from_resources(
    cfg: &Config,
    resources: &[NetResource],
    base_dir: &Path,
    proxy_addr: Option<&str>,
    allow_cache_fallback: bool,
) -> Vec<NetResourceUpdate> {
    if resources.is_empty() {
        return Vec::new();
    }

    let items: Vec<NetResource> = resources.to_vec();
    http::parallel_map(items, DEFAULT_CONCURRENCY, |resource| {
        let dest = base_dir.join(&resource.path);
        match http::download_profile_with(cfg, &resource.url, proxy_addr).and_then(|buf| {
            validate_resource_bytes(resource.format, &buf)?;
            crate::config::atomic_write(&dest, &buf)
        }) {
            Ok(()) => NetResourceUpdate {
                name: resource.name,
                url: resource.url,
                section: resource.section,
                ok: true,
                used_cache: false,
                error: None,
            },
            Err(e) => {
                let err_msg = format!("{e:#}");
                if allow_cache_fallback && has_valid_cached_resource(&dest, resource.format) {
                    log::warn!(
                        "Using cached {} '{}' after download error: {err_msg}",
                        resource.section,
                        resource.name
                    );
                    NetResourceUpdate {
                        name: resource.name,
                        url: resource.url,
                        section: resource.section,
                        ok: true,
                        used_cache: true,
                        error: Some(err_msg),
                    }
                } else {
                    NetResourceUpdate {
                        name: resource.name,
                        url: resource.url,
                        section: resource.section,
                        ok: false,
                        used_cache: false,
                        error: Some(err_msg),
                    }
                }
            }
        }
    })
}

pub trait ExtractNetResources {
    fn extract(&self, sections: &[ResourceSection]) -> Vec<NetResource>;
}

impl ExtractNetResources for serde_yml::Mapping {
    fn extract(&self, sections: &[ResourceSection]) -> Vec<NetResource> {
        let mut resources = Vec::new();

        for section in sections {
            let key = match section {
                ResourceSection::ProxyProvider => "proxy-providers",
                ResourceSection::RuleProvider => "rule-providers",
            };

            let section_val = match self.get(Value::String(key.to_string())) {
                Some(Value::Mapping(map)) => map,
                _ => continue,
            };

            for (provider_key, provider_val) in section_val {
                let provider_map = match provider_val.as_mapping() {
                    Some(m) => m,
                    None => continue,
                };

                let name = match provider_key.as_str() {
                    Some(s) => s.to_owned(),
                    None => continue,
                };

                let url = match provider_map
                    .get(Value::String("url".to_string()))
                    .and_then(|v| v.as_str())
                {
                    Some(s) => s.to_owned(),
                    None => continue,
                };

                let path = provider_map
                    .get(Value::String("path".to_string()))
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| mihomo_provider_cache_rel_path(&url));

                resources.push(NetResource {
                    name,
                    url,
                    path,
                    section: section.clone(),
                    format: ResourceFormat::Yaml,
                });
            }
        }

        resources
    }
}

fn singbox_rule_set_format(path: &str, declared_format: Option<&str>) -> ResourceFormat {
    if path.to_ascii_lowercase().ends_with(".json") || declared_format == Some("source") {
        ResourceFormat::Json
    } else {
        ResourceFormat::Binary
    }
}

fn default_rule_set_path(tag: &str, url: &str, declared_format: Option<&str>) -> String {
    let hash = md5_hex(format!("{tag}\0{url}").as_bytes());
    let url_path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    let ext = if declared_format == Some("source") || url_path.ends_with(".json") {
        "json"
    } else if url_path.ends_with(".db") {
        "db"
    } else {
        "srs"
    };
    format!("rule-sets/{hash}.{ext}")
}

pub fn extract_singbox_net_resources(content: &serde_json::Value) -> Vec<NetResource> {
    let mut resources = Vec::new();

    if let serde_json::Value::Array(outbounds) = &content["outbounds"] {
        for outbound in outbounds {
            let name = outbound["tag"].as_str().unwrap_or("unnamed");
            if let Some(url) = outbound["outbound"]["url"].as_str()
                && let Some(path) = outbound["outbound"]["path"].as_str()
            {
                let lower = path.to_ascii_lowercase();
                let format = if lower.ends_with(".yaml") || lower.ends_with(".yml") {
                    ResourceFormat::Yaml
                } else {
                    ResourceFormat::Json
                };
                resources.push(NetResource {
                    name: name.to_owned(),
                    url: url.to_owned(),
                    path: path.to_owned(),
                    section: ResourceSection::ProxyProvider,
                    format,
                });
            }
        }
    }

    if let serde_json::Value::Array(rule_sets) = &content["route"]["rule_set"] {
        for rule_set in rule_sets {
            let tag = rule_set["tag"].as_str().unwrap_or("unnamed");
            let is_remote = rule_set["type"].as_str() == Some("remote");
            if is_remote && let Some(url) = rule_set["url"].as_str() {
                let declared_format = rule_set["format"].as_str();
                let path = rule_set["path"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| default_rule_set_path(tag, url, declared_format));
                let format = singbox_rule_set_format(&path, declared_format);
                resources.push(NetResource {
                    name: tag.to_owned(),
                    url: url.to_owned(),
                    path,
                    section: ResourceSection::RuleProvider,
                    format,
                });
            }
        }
    }

    resources
}

#[cfg(test)]
mod tests {
    use super::*;
    fn load_test_yaml() -> serde_yml::Mapping {
        serde_yml::from_str(&crate::test_support::read_fixture(
            "tests/profiles/mihomo/net_resource_test.yaml",
        ))
        .unwrap()
    }

    #[test]
    fn extract_mihomo_sections_and_fields() {
        let yaml = load_test_yaml();

        let resources = yaml.extract(&[
            ResourceSection::ProxyProvider,
            ResourceSection::RuleProvider,
        ]);
        assert_eq!(resources.len(), 5, "should find 2 PP + 3 RP = 5 resources");
        assert!(resources.iter().all(|r| r.format == ResourceFormat::Yaml));
        assert_eq!(
            resources
                .iter()
                .filter(|r| r.section == ResourceSection::ProxyProvider)
                .count(),
            2
        );
        assert_eq!(
            resources
                .iter()
                .filter(|r| r.section == ResourceSection::RuleProvider)
                .count(),
            3
        );

        let pp_only = yaml.extract(&[ResourceSection::ProxyProvider]);
        assert_eq!(pp_only.len(), 2);
        assert!(
            pp_only
                .iter()
                .all(|r| r.section == ResourceSection::ProxyProvider)
        );

        let rp_only = yaml.extract(&[ResourceSection::RuleProvider]);
        assert_eq!(rp_only.len(), 3);
        assert!(
            rp_only
                .iter()
                .all(|r| r.section == ResourceSection::RuleProvider)
        );

        assert!(yaml.extract(&[]).is_empty());

        for (name, url, path, section) in [
            (
                "pp-dcdn",
                "https://cdn.example.com/dcdn.yaml",
                "./proxy-providers/dcdn.yaml",
                ResourceSection::ProxyProvider,
            ),
            (
                "pp-aws",
                "https://s3.amazonaws.com/bucket/proxies.yaml",
                "./proxy-providers/aws.yaml",
                ResourceSection::ProxyProvider,
            ),
            (
                "rp-reject",
                "https://rules.example.org/reject.yaml",
                "./rule-providers/reject.yaml",
                ResourceSection::RuleProvider,
            ),
            (
                "rp-ads",
                "https://filters.example.net/ads.yaml",
                "./rule-providers/ads.yaml",
                ResourceSection::RuleProvider,
            ),
        ] {
            let entry = resources
                .iter()
                .find(|r| r.name == name)
                .unwrap_or_else(|| panic!("{name} should exist"));
            assert_eq!(entry.url, url);
            assert_eq!(entry.path, path);
            assert_eq!(entry.section, section);
        }
    }

    #[test]
    fn extract_mihomo_ignores_missing_or_non_mapping_provider_sections() {
        for raw in ["proxies: []\n", "proxy-providers: not-a-mapping\n"] {
            let yaml: serde_yml::Mapping = serde_yml::from_str(raw).unwrap();
            let resources = yaml.extract(&[
                ResourceSection::ProxyProvider,
                ResourceSection::RuleProvider,
            ]);
            assert!(resources.is_empty(), "{raw}");
        }
    }

    #[test]
    fn extract_singbox_ignores_empty_and_local_entries() {
        for json in [
            serde_json::json!({}),
            serde_json::json!({"log": {"level": "info"}}),
            serde_json::json!({
                "route": {
                    "rule_set": [
                        {
                            "type": "local",
                            "tag": "my-rules",
                            "path": "./rules/local.json"
                        }
                    ]
                }
            }),
        ] {
            assert!(extract_singbox_net_resources(&json).is_empty(), "{json}");
        }
    }

    #[test]
    fn extract_singbox_outbounds_with_url() {
        let json: serde_json::Value = serde_json::json!({
            "outbounds": [
                {
                    "tag": "hk-node",
                    "type": "vless",
                    "outbound": {
                        "url": "https://example.com/hk.json",
                        "path": "./outbounds/hk.json"
                    }
                }
            ]
        });
        let resources = extract_singbox_net_resources(&json);
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0].name, "hk-node");
        assert_eq!(resources[0].url, "https://example.com/hk.json");
        assert_eq!(resources[0].path, "./outbounds/hk.json");
        assert_eq!(resources[0].format, ResourceFormat::Json);
    }

    #[test]
    fn extract_singbox_rule_set_remote_formats_and_unique_paths() {
        let json: serde_json::Value = serde_json::json!({
            "route": {
                "rule_set": [
                    {
                        "type": "remote",
                        "tag": "geoip-cn",
                        "format": "binary",
                        "url": "https://example.com/geoip.srs"
                    },
                    {
                        "type": "remote",
                        "tag": "geosite-cn",
                        "format": "binary",
                        "url": "https://example.com/geosite.srs"
                    },
                    {
                        "type": "remote",
                        "tag": "custom-json",
                        "format": "source",
                        "url": "https://example.com/custom.json",
                        "path": "./rules/custom.json"
                    }
                ]
            }
        });
        let resources = extract_singbox_net_resources(&json);
        assert_eq!(resources.len(), 3);
        assert_eq!(resources[0].format, ResourceFormat::Binary);
        assert_eq!(resources[1].format, ResourceFormat::Binary);
        assert_eq!(resources[2].format, ResourceFormat::Json);
        assert_ne!(
            resources[0].path, resources[1].path,
            "pathless remote rule_sets must not collide"
        );
        assert!(resources[0].path.ends_with(".srs"));
        assert!(resources[1].path.ends_with(".srs"));
        assert_eq!(resources[2].path, "./rules/custom.json");
    }

    #[test]
    fn validate_resource_bytes_checks_each_format() {
        assert!(validate_resource_bytes(ResourceFormat::Yaml, b"proxies:\n  - name: a\n").is_ok());
        assert!(validate_resource_bytes(ResourceFormat::Yaml, b"- not a mapping").is_err());

        assert!(validate_resource_bytes(ResourceFormat::Json, br#"{"rules":[]}"#).is_ok());
        assert!(validate_resource_bytes(ResourceFormat::Json, b"{bad").is_err());

        assert!(validate_resource_bytes(ResourceFormat::Binary, b"\x00\x01\xff").is_ok());
        assert!(validate_resource_bytes(ResourceFormat::Binary, b"").is_err());
    }
}
