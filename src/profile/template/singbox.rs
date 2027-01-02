use anyhow::{Context, bail};
use indexmap::IndexMap;
use serde_json::Value as JsonValue;
use std::collections::HashMap;
use std::path::PathBuf;

use super::{dedup_provider_items, resolve_template_placeholder};
use crate::config::{Config, database::ProxyProviderGroups};
use crate::http::{self, DEFAULT_CONCURRENCY};
use crate::profile::net_resource::{
    NetResourceUpdate, ResourceSection, ensure_net_updates_succeeded,
    singbox_provider_cache_filename,
};

pub(crate) fn proxy_provider_cache_path_in(cfg: &Config, url: &str) -> PathBuf {
    cfg.singbox_proxy_providers_path()
        .join(singbox_provider_cache_filename(url))
}

fn load_cached_proxies_in(cfg: &Config, url: &str) -> Option<Vec<JsonValue>> {
    let path = proxy_provider_cache_path_in(cfg, url);
    let file = std::fs::File::open(&path).ok()?;
    serde_json::from_reader(file).ok()
}

fn save_cached_proxies_in(
    cfg: &Config,
    url: &str,
    proxies: &[JsonValue],
) -> anyhow::Result<PathBuf> {
    let path = proxy_provider_cache_path_in(cfg, url);
    let bytes = serde_json::to_vec(proxies).context("Failed to serialize cached proxies")?;
    crate::config::atomic_write(&path, &bytes)?;
    Ok(path)
}

/// Parse downloaded subscription bytes (JSON node array, sing-box config with `outbounds`,
/// or a single valid JSON outbound object) into a list of sing-box outbounds.
pub fn parse_subscription_outbounds(bytes: &[u8]) -> anyhow::Result<Vec<JsonValue>> {
    let value: JsonValue = serde_json::from_slice(bytes)
        .map_err(|e| anyhow::anyhow!("Failed to parse sing-box subscription JSON: {e}"))?;
    match value {
        JsonValue::Array(values) => Ok(values),
        JsonValue::Object(mut obj) => {
            if let Some(JsonValue::Array(arr)) = obj.remove("outbounds") {
                Ok(arr)
            } else if obj
                .get("type")
                .and_then(JsonValue::as_str)
                .is_some_and(|s| !s.trim().is_empty())
                && obj
                    .get("tag")
                    .and_then(JsonValue::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
            {
                Ok(vec![JsonValue::Object(obj)])
            } else {
                bail!(
                    "Subscription JSON object must contain an 'outbounds' array or a valid outbound ('type' and 'tag')"
                )
            }
        }
        _ => bail!("Subscription JSON must be an outbound array or object"),
    }
}

/// Deduplicate proxy tags across proxy-providers for sing-box in deterministic provider order.
fn dedup_singbox_proxy_tags(
    providers: HashMap<String, Vec<JsonValue>>,
) -> HashMap<String, Vec<JsonValue>> {
    dedup_provider_items(
        providers,
        |proxy| proxy.get("tag").and_then(JsonValue::as_str),
        |proxy, new_tag| {
            if let Some(obj) = proxy.as_object_mut() {
                obj.insert("tag".to_owned(), JsonValue::String(new_tag));
            }
        },
    )
}

/// Resolve a `${...}` placeholder in the context of the `default` field.
///
/// Resolved provider names (from `${PPG.<group>.<provider>}`) are mapped to
/// their corresponding generated group tags (e.g. `"singbox"` -> `"Auto-singbox"`)
/// in deterministic template declaration order (`IndexMap`).
fn resolve_default_placeholder(
    value: &str,
    pg_names: &IndexMap<String, Vec<String>>,
    groups: &ProxyProviderGroups,
) -> anyhow::Result<String> {
    let names = resolve_template_placeholder(value, pg_names, groups)?;
    let name = names
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("resolved placeholder returned empty for: {value}"))?;
    let suffix = format!("-{name}");
    for group_tags in pg_names.values() {
        if let Some(tag) = group_tags.iter().find(|t| t.ends_with(&suffix)) {
            return Ok(tag.clone());
        }
    }
    Ok(name)
}

/// Fetch (or load from local cache) sing-box proxy providers and expand `tpl`.
///
/// When `prefer_cache` is `true` (initial template generation), valid cached entries are
/// reused without network I/O and any uncached download failure aborts generation.
/// When `prefer_cache` is `false` (profile update), all providers are refreshed over HTTP,
/// falling back to cached entries on partial download failures while returning per-provider
/// update statuses.
pub(crate) fn render_singbox_template_in(
    cfg: &Config,
    tpl: &JsonValue,
    groups: &ProxyProviderGroups,
    proxy_addr: Option<&str>,
    prefer_cache: bool,
) -> anyhow::Result<(JsonValue, Vec<NetResourceUpdate>)> {
    let items: Vec<(String, String)> = groups
        .values()
        .flat_map(|providers| providers.iter().map(|(n, u)| (n.clone(), u.clone())))
        .collect();

    let fetched = http::parallel_map(items, DEFAULT_CONCURRENCY, |(pp_name, url)| {
        if prefer_cache && let Some(cached) = load_cached_proxies_in(cfg, &url) {
            log::info!("Using cached proxies for {pp_name} ({})", cached.len());
            return (pp_name, url, Some(cached), false, None);
        }
        let downloaded = http::download_profile_with(cfg, &url, proxy_addr)
            .and_then(|bytes| parse_subscription_outbounds(&bytes));
        match downloaded {
            Ok(proxies) => {
                if let Err(err) = save_cached_proxies_in(cfg, &url, &proxies) {
                    log::warn!("Failed to cache proxies for {pp_name}: {err:#}");
                }
                (pp_name, url, Some(proxies), false, None)
            }
            Err(e) => {
                let err_msg = format!("{e:#}");
                let fallback = if prefer_cache {
                    None
                } else {
                    load_cached_proxies_in(cfg, &url)
                };
                if fallback.is_some() {
                    log::warn!(
                        "Using cached proxies for '{pp_name}' after download error: {err_msg}"
                    );
                }
                let used_cache = fallback.is_some();
                (pp_name, url, fallback, used_cache, Some(err_msg))
            }
        }
    });

    let mut statuses = Vec::with_capacity(fetched.len());
    let mut provider_proxies: HashMap<String, Vec<JsonValue>> = HashMap::new();

    for (name, url, proxies_opt, used_cache, err_opt) in fetched {
        let ok = proxies_opt.is_some();
        if let Some(proxies) = proxies_opt {
            provider_proxies.insert(name.clone(), proxies);
        }
        statuses.push(NetResourceUpdate {
            name,
            url,
            section: ResourceSection::ProxyProvider,
            ok,
            used_cache,
            error: err_opt,
        });
    }

    ensure_net_updates_succeeded(&statuses, "proxy providers")?;

    let expanded = expand_singbox_template(tpl, provider_proxies, groups)?;
    Ok((expanded, statuses))
}

pub fn expand_singbox_template(
    tpl: &JsonValue,
    mut provider_proxies: HashMap<String, Vec<JsonValue>>,
    groups: &ProxyProviderGroups,
) -> anyhow::Result<JsonValue> {
    // Filter out group-type entries (selector, urltest, etc.) — only keep actual proxy nodes.
    for proxies in provider_proxies.values_mut() {
        proxies.retain(|p| {
            let t = p.get("type").and_then(|v| v.as_str()).unwrap_or("");
            !matches!(
                t,
                "selector"
                    | "urltest"
                    | "select"
                    | "url-test"
                    | "fallback"
                    | "load-balance"
                    | "direct"
                    | "block"
                    | "dns"
                    | ""
            )
        });
    }
    let provider_proxies = dedup_singbox_proxy_tags(provider_proxies);

    // Build tag index: provider_name -> [tag, ...]
    let mut pp_tags: HashMap<String, Vec<String>> = HashMap::new();
    for (pp_name, proxies) in &provider_proxies {
        let tags: Vec<String> = proxies
            .iter()
            .filter_map(|v| v.get("tag").and_then(|t| t.as_str()).map(String::from))
            .collect();
        pp_tags.insert(pp_name.clone(), tags);
    }

    let mut output = tpl.clone();
    let tpl_outbounds = output
        .get("outbounds")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut new_outbounds: Vec<JsonValue> = Vec::new();
    let mut pg_names: IndexMap<String, Vec<String>> = IndexMap::new();
    let mut expanded_specs: Vec<Option<(String, String, Vec<String>)>> =
        Vec::with_capacity(tpl_outbounds.len());

    // First pass: validate expand_group_with outbounds once and populate pg_names in template order.
    for ob in &tpl_outbounds {
        let Some(expand_val) = ob.get("expand_group_with") else {
            expanded_specs.push(None);
            continue;
        };
        let sb_type = match ob.get("type").and_then(|v| v.as_str()) {
            Some("selector") => "selector",
            Some("urltest") => "urltest",
            Some(other) => bail!(
                "Unsupported expand_group_with outbound type '{other}'; expected \"selector\" or \"urltest\""
            ),
            None => bail!(
                "expand_group_with outbound must specify \"type\" (\"selector\" or \"urltest\")"
            ),
        };
        let expand_keys = expand_val
            .as_array()
            .context("expand_group_with must be an array")?;
        let group_tag = ob
            .get("tag")
            .and_then(|v| v.as_str())
            .context("expand_group_with outbound must have a tag")?;

        let mut active_providers = Vec::new();
        for the_expand_key in expand_keys {
            let pk_str = the_expand_key
                .as_str()
                .context("expand_group_with entries must be strings")?;
            for pp_name in resolve_template_placeholder(pk_str, &pg_names, groups)? {
                if pp_tags.get(&pp_name).is_some_and(|tags| !tags.is_empty()) {
                    pg_names
                        .entry(group_tag.to_owned())
                        .or_default()
                        .push(format!("{group_tag}-{pp_name}"));
                    active_providers.push(pp_name);
                }
            }
        }
        expanded_specs.push(Some((
            sb_type.to_owned(),
            group_tag.to_owned(),
            active_providers,
        )));
    }

    // Second pass: emit all outbounds with placeholders resolved.
    for (ob, spec) in tpl_outbounds.into_iter().zip(expanded_specs) {
        if let Some((sb_type, group_tag, active_providers)) = spec {
            for pp_name in active_providers {
                let tags = pp_tags[&pp_name].clone();
                let new_tag = format!("{group_tag}-{pp_name}");
                let mut sb_group = serde_json::json!({
                    "type": sb_type,
                    "tag": new_tag,
                    "outbounds": tags,
                });

                if sb_type == "urltest" {
                    if let Some(url) = ob.get("url").and_then(|v| v.as_str()) {
                        sb_group["url"] = JsonValue::String(url.to_string());
                    }
                    if let Some(interval) = ob.get("interval").and_then(|v| v.as_str()) {
                        sb_group["interval"] = JsonValue::String(interval.to_string());
                    }
                    if let Some(tolerance) = ob.get("tolerance") {
                        sb_group["tolerance"] = tolerance.clone();
                    }
                }
                if let Some(default_val) = ob.get("default").and_then(|v| v.as_str()) {
                    if default_val.starts_with("${") && default_val.ends_with('}') {
                        let resolved_names =
                            resolve_template_placeholder(default_val, &pg_names, groups)?;
                        let candidate = resolved_names.iter().find_map(|name| {
                            if tags.contains(name) {
                                Some(name.clone())
                            } else if name == &pp_name {
                                tags.first().cloned()
                            } else {
                                None
                            }
                        });
                        if let Some(valid_default) = candidate {
                            sb_group["default"] = JsonValue::String(valid_default);
                        }
                    } else if tags.iter().any(|t| t == default_val) {
                        sb_group["default"] = JsonValue::String(default_val.to_owned());
                    }
                }
                if let Some(interrupt) = ob.get("interrupt_exist_connections") {
                    sb_group["interrupt_exist_connections"] = interrupt.clone();
                }

                new_outbounds.push(sb_group);
            }
        } else {
            let mut ob = ob.clone();
            if let Some(outbounds_arr) = ob.get("outbounds").and_then(|v| v.as_array()) {
                let mut resolved: Vec<String> = Vec::new();
                for item in outbounds_arr {
                    let item_str = item.as_str().unwrap_or("");
                    if item_str.starts_with("${") && item_str.ends_with('}') {
                        let names = resolve_template_placeholder(item_str, &pg_names, groups)
                            .with_context(|| {
                                format!("Can't resolve placeholder in outbounds: {item_str}")
                            })?;
                        for name in names {
                            if let Some(tags) = pp_tags.get(&name) {
                                resolved.extend(tags.clone());
                            } else {
                                resolved.push(name);
                            }
                        }
                    } else {
                        resolved.push(item_str.to_string());
                    }
                }
                ob["outbounds"] = serde_json::json!(resolved);
            }
            if let Some(default_val) = ob.get("default").and_then(|v| v.as_str())
                && default_val.starts_with("${")
                && default_val.ends_with('}')
            {
                let resolved_default = resolve_default_placeholder(default_val, &pg_names, groups)?;
                ob["default"] = JsonValue::String(resolved_default);
            }
            new_outbounds.push(ob);
        }
    }

    // Append downloaded proxy nodes in deterministic provider order
    let mut keys: Vec<&String> = provider_proxies.keys().collect();
    keys.sort();
    for key in keys {
        new_outbounds.extend(provider_proxies[key].clone());
    }

    output["outbounds"] = JsonValue::Array(new_outbounds);

    if !groups.is_empty() {
        let ppg_json = serde_json::to_value(groups).unwrap_or_default();
        output["clashtui"] = serde_json::json!({
            "proxy_provider_groups": ppg_json
        });
    }

    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_subscription_outbounds_accepts_json_only_and_rejects_yaml() {
        let arr = br#"[{"type":"ss","tag":"hk1","server":"1.2.3.4","server_port":443}]"#;
        assert_eq!(parse_subscription_outbounds(arr).unwrap().len(), 1);

        let sb =
            br#"{"outbounds":[{"type":"vmess","tag":"jp1"},{"type":"direct","tag":"direct"}]}"#;
        assert_eq!(parse_subscription_outbounds(sb).unwrap().len(), 2);

        let yaml = b"proxies:\n  - name: sg1\n    type: ss\n    server: 5.6.7.8\n    port: 443\n";
        assert!(parse_subscription_outbounds(yaml).is_err());

        // HTTP-200 JSON error payloads must be rejected rather than cached as fake single nodes.
        assert!(parse_subscription_outbounds(br#"{"code":403,"msg":"expired"}"#).is_err());
        assert_eq!(
            parse_subscription_outbounds(
                br#"{"type":"vless","tag":"single","server":"1.1.1.1","server_port":443}"#
            )
            .unwrap()
            .len(),
            1
        );

        assert!(parse_subscription_outbounds(b"<html>404</html>").is_err());
        assert!(parse_subscription_outbounds(b"42").is_err());
    }

    #[test]
    fn dedup_no_duplicates_preserves_tags() {
        let mut providers = HashMap::new();
        providers.insert(
            "pvd0".to_string(),
            vec![
                json!({"tag": "node1", "type": "ss", "server": "s1.com", "server_port": 443}),
                json!({"tag": "node2", "type": "vmess", "server": "s2.com", "server_port": 8443}),
            ],
        );
        providers.insert(
            "pvd1".to_string(),
            vec![json!({"tag": "node3", "type": "trojan", "server": "s3.com", "server_port": 443})],
        );
        let result = dedup_singbox_proxy_tags(providers);
        assert_eq!(result["pvd0"].len(), 2);
        assert_eq!(result["pvd0"][0]["tag"], "node1");
        assert_eq!(result["pvd0"][1]["tag"], "node2");
        assert_eq!(result["pvd1"][0]["tag"], "node3");
    }

    #[test]
    fn dedup_renames_colliding_tags() {
        let mut providers = HashMap::new();
        providers.insert(
            "pvd0".to_string(),
            vec![json!({"tag": "shared", "type": "ss", "server": "a.com", "server_port": 443})],
        );
        providers.insert(
            "pvd1".to_string(),
            vec![json!({"tag": "shared", "type": "vmess", "server": "b.com", "server_port": 8443})],
        );
        let result = dedup_singbox_proxy_tags(providers);
        assert_eq!(result["pvd0"][0]["tag"], "shared");
        assert_eq!(result["pvd1"][0]["tag"], "shared-pvd1");
    }

    #[test]
    fn dedup_handles_missing_tag() {
        let mut providers = HashMap::new();
        providers.insert(
            "pvd0".to_string(),
            vec![json!({"type": "ss", "server": "a.com", "server_port": 443})],
        );
        let result = dedup_singbox_proxy_tags(providers);
        assert_eq!(result["pvd0"].len(), 1);
        assert!(result["pvd0"][0].get("tag").is_none());
    }

    #[test]
    fn resolve_default_placeholder_exact_match() {
        let tag_map: IndexMap<String, Vec<String>> = vec![
            (
                "Auto-pvd".to_string(),
                vec!["Auto-pvd-pvd0".to_string(), "Auto-pvd-pvd1".to_string()],
            ),
            (
                "Select-pvd".to_string(),
                vec!["Select-pvd-pvd0".to_string(), "Select-pvd-pvd1".to_string()],
            ),
        ]
        .into_iter()
        .collect();
        let ppg: ProxyProviderGroups = vec![(
            "pvd".to_string(),
            vec![
                ("pvd0".to_string(), "https://e.com/1.json".to_string()),
                ("pvd1".to_string(), "https://e.com/2.json".to_string()),
            ]
            .into_iter()
            .collect(),
        )]
        .into_iter()
        .collect();

        assert_eq!(
            resolve_default_placeholder("${PPG.pvd.pvd0}", &tag_map, &ppg).unwrap(),
            "Auto-pvd-pvd0"
        );
        assert!(
            resolve_default_placeholder("${PPG.pvd.pvd0}", &IndexMap::new(), &HashMap::new())
                .is_err()
        );
        assert!(resolve_default_placeholder("plain-string", &tag_map, &ppg).is_err());
    }

    fn load_json_fixture(path: &str) -> JsonValue {
        serde_json::from_str(&crate::test_support::read_fixture(path)).unwrap()
    }

    fn make_groups() -> ProxyProviderGroups {
        let mut groups = ProxyProviderGroups::new();
        let mut pvd = std::collections::BTreeMap::new();
        pvd.insert(
            "hajimi".to_string(),
            "https://e.com/hajimi.json".to_string(),
        );
        pvd.insert("manbo".to_string(), "https://e.com/manbo.json".to_string());
        groups.insert("pvd".to_string(), pvd);
        groups
    }

    fn make_provider_proxies() -> HashMap<String, Vec<JsonValue>> {
        let hajimi = load_json_fixture("tests/proxy-providers/sing-box/hk.json");
        let manbo = load_json_fixture("tests/proxy-providers/sing-box/jp.json");
        let mut provider_proxies = HashMap::new();
        provider_proxies.insert("hajimi".to_string(), hajimi.as_array().unwrap().clone());
        provider_proxies.insert("manbo".to_string(), manbo.as_array().unwrap().clone());
        provider_proxies
    }

    #[test]
    fn expand_template_builds_groups_resolves_placeholders_and_preserves_sections() {
        let tpl = load_json_fixture("tests/templates/sing-box/expand_test_tpl.json");
        let groups = make_groups();
        let provider_proxies = make_provider_proxies();

        let result = expand_singbox_template(&tpl, provider_proxies, &groups).unwrap();
        let outbounds = result["outbounds"].as_array().unwrap();

        let auto_hajimi = outbounds
            .iter()
            .find(|ob| ob["tag"] == "Auto-hajimi")
            .expect("Auto-hajimi missing");
        assert_eq!(auto_hajimi["type"], "urltest");
        assert_eq!(auto_hajimi["outbounds"].as_array().unwrap().len(), 3);

        let auto_manbo = outbounds
            .iter()
            .find(|ob| ob["tag"] == "Auto-manbo")
            .expect("Auto-manbo missing");
        assert_eq!(auto_manbo["type"], "urltest");

        let select_hajimi = outbounds
            .iter()
            .find(|ob| ob["tag"] == "Select-hajimi")
            .expect("Select-hajimi missing");
        assert_eq!(select_hajimi["type"], "selector");
        assert_eq!(select_hajimi["default"].as_str(), Some("hk-01"));

        let select_manbo = outbounds
            .iter()
            .find(|ob| ob["tag"] == "Select-manbo")
            .expect("Select-manbo missing");
        assert_eq!(select_manbo["type"], "selector");
        assert!(select_manbo.get("default").is_none());

        let entry = outbounds.iter().find(|ob| ob["tag"] == "Entry").unwrap();
        let entry_outbounds: Vec<&str> = entry["outbounds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for expected in [
            "Auto-hajimi",
            "Auto-manbo",
            "Select-hajimi",
            "Select-manbo",
            "direct",
        ] {
            assert!(entry_outbounds.contains(&expected), "missing {expected}");
        }
        assert_eq!(entry["default"].as_str(), Some("Auto-hajimi"));

        let tags: Vec<&str> = outbounds
            .iter()
            .filter_map(|ob| ob.get("tag").and_then(|t| t.as_str()))
            .collect();
        for expected in ["hk-01", "hk-02", "hk-03", "jp-01", "jp-02", "jp-03"] {
            assert!(tags.contains(&expected), "missing proxy tag {expected}");
        }

        assert!(
            result["clashtui"]["proxy_provider_groups"]
                .get("pvd")
                .is_some()
        );
        assert_eq!(result["log"]["level"], "info");
        assert!(result["dns"]["servers"].as_array().is_some());
        assert!(result["inbounds"].as_array().is_some());
        assert!(result["route"]["rules"].as_array().is_some());
    }

    #[test]
    fn expand_template_fails_with_empty_providers() {
        let tpl = load_json_fixture("tests/templates/sing-box/expand_test_tpl.json");
        let groups = make_groups();
        let provider_proxies = HashMap::new();

        let result = expand_singbox_template(&tpl, provider_proxies, &groups);
        assert!(result.is_err());
    }

    #[test]
    fn expand_template_rejects_unknown_expand_group_type() {
        let tpl = json!({
            "outbounds": [
                {
                    "type": "select",
                    "tag": "BadGroup",
                    "expand_group_with": ["${PPG.pvd}"]
                }
            ]
        });
        let err =
            expand_singbox_template(&tpl, make_provider_proxies(), &make_groups()).unwrap_err();
        assert!(
            err.to_string()
                .contains("Unsupported expand_group_with outbound type")
        );
    }
}
