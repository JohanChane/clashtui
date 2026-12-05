use anyhow::{Context, bail};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use super::resolve_template_placeholder;
use crate::config::database::ProxyProviderGroups;
use crate::functions::http::{self, DEFAULT_CONCURRENCY};

pub(crate) fn proxy_provider_cache_path(url: &str) -> PathBuf {
    let hash = format!("{:x}", md5::compute(url.as_bytes()));
    crate::config::singbox_proxy_providers_path().join(format!("{hash}.json"))
}

pub(crate) fn load_cached_proxies(url: &str) -> Option<Vec<JsonValue>> {
    let path = proxy_provider_cache_path(url);
    let file = std::fs::File::open(&path).ok()?;
    serde_json::from_reader(file).ok()
}

pub(crate) fn save_cached_proxies(url: &str, proxies: &[JsonValue]) -> anyhow::Result<PathBuf> {
    let path = proxy_provider_cache_path(url);
    let bytes = serde_json::to_vec(proxies).context("Failed to serialize cached proxies")?;
    crate::config::atomic_write(&path, &bytes)?;
    Ok(path)
}

/// Parse downloaded subscription bytes (JSON node array, sing-box config with `outbounds`,
/// single JSON outbound object, or Mihomo YAML with `proxies`) into a list of sing-box outbounds.
pub fn parse_subscription_outbounds(bytes: &[u8]) -> anyhow::Result<Vec<JsonValue>> {
    if let Ok(values) = serde_json::from_slice::<Vec<JsonValue>>(bytes) {
        return Ok(values);
    }
    if let Ok(value) = serde_json::from_slice::<JsonValue>(bytes) {
        if let Some(arr) = value.get("outbounds").and_then(|v| v.as_array()) {
            return Ok(arr.clone());
        }
        if value.is_object() {
            return Ok(vec![value]);
        }
        bail!("Subscription JSON must be an outbound array or object");
    }

    let yaml: serde_yml::Mapping = serde_yml::from_slice(bytes)
        .map_err(|e| anyhow::anyhow!("Failed to parse subscription as JSON or YAML: {e}"))?;
    let proxies = yaml
        .get("proxies")
        .and_then(|v| v.as_sequence())
        .ok_or_else(|| anyhow::anyhow!("Subscription YAML is missing 'proxies' sequence"))?;
    Ok(proxies
        .iter()
        .filter_map(|v| serde_json::to_value(v).ok())
        .filter(|v| !v.is_null())
        .collect())
}

pub(crate) fn tag_nodes(pp_name: &str, proxies: Vec<JsonValue>) -> Vec<JsonValue> {
    proxies
        .into_iter()
        .map(|mut proxy| {
            if let Some(obj) = proxy.as_object_mut()
                && !obj.contains_key("tag")
            {
                let tag = format!(
                    "{pp_name}-{}",
                    obj.get("server").and_then(|v| v.as_str()).unwrap_or("node")
                );
                obj.insert("tag".to_string(), JsonValue::String(tag));
            }
            proxy
        })
        .collect()
}

fn download_subscription(url: &str, with_proxy: bool) -> anyhow::Result<Vec<JsonValue>> {
    let bytes = http::download_profile(url, with_proxy)?;
    parse_subscription_outbounds(&bytes)
}

/// Deduplicate proxy tags across proxy-providers for sing-box in deterministic provider order.
fn dedup_singbox_proxy_tags(
    mut providers: HashMap<String, Vec<JsonValue>>,
) -> HashMap<String, Vec<JsonValue>> {
    let mut keys: Vec<String> = providers.keys().cloned().collect();
    keys.sort();

    let mut seen: HashSet<String> = HashSet::new();
    let mut result: HashMap<String, Vec<JsonValue>> = HashMap::with_capacity(providers.len());

    for pp_name in keys {
        let Some(proxies) = providers.remove(&pp_name) else {
            continue;
        };
        let mut renamed_proxies = Vec::with_capacity(proxies.len());
        for mut proxy in proxies {
            if let Some(obj) = proxy.as_object_mut()
                && let Some(tag) = obj.get("tag").and_then(|v| v.as_str())
            {
                let tag_str = tag.to_string();
                if seen.contains(&tag_str) {
                    let new_tag = format!("{tag_str}-{pp_name}");
                    seen.insert(new_tag.clone());
                    obj.insert("tag".to_string(), JsonValue::String(new_tag));
                } else {
                    seen.insert(tag_str);
                }
            }
            renamed_proxies.push(proxy);
        }
        result.insert(pp_name, renamed_proxies);
    }

    result
}

/// Resolve a `${...}` placeholder in the context of the `default` field.
///
/// Resolved provider names (from `${PPG.<group>.<provider>}`) are mapped to
/// their corresponding generated group tags (e.g. `"singbox"` -> `"Select-singbox"`)
/// by searching `pg_names` values for a suffix match.
fn resolve_default_placeholder(
    value: &str,
    pg_names: &HashMap<String, Vec<String>>,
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

/// Expand a sing-box JSON template into a complete sing-box JSON config.
pub fn gen_template_singbox(
    tpl: &JsonValue,
    _template_name: &str,
    groups: &ProxyProviderGroups,
    with_proxy: bool,
    force_refresh: bool,
) -> anyhow::Result<JsonValue> {
    let items: Vec<(String, String)> = groups
        .values()
        .flat_map(|providers| providers.iter().map(|(n, u)| (n.clone(), u.clone())))
        .collect();

    let results = http::parallel_map(items, DEFAULT_CONCURRENCY, |(pp_name, url)| {
        if !force_refresh && let Some(cached) = load_cached_proxies(&url) {
            log::info!("Using cached proxies for {pp_name} ({})", cached.len());
            return (pp_name, Ok(cached));
        }
        match download_subscription(&url, with_proxy) {
            Ok(proxies) => {
                if let Err(err) = save_cached_proxies(&url, &proxies) {
                    log::warn!("Failed to cache proxies for {pp_name}: {err:#}");
                }
                (pp_name, Ok(proxies))
            }
            Err(e) => {
                if !force_refresh && let Some(cached) = load_cached_proxies(&url) {
                    log::warn!("Failed to download subscription for {pp_name}: {e}, using cache");
                    (pp_name, Ok(cached))
                } else {
                    (pp_name, Err(e))
                }
            }
        }
    });

    let mut provider_proxies: HashMap<String, Vec<JsonValue>> = HashMap::new();
    let mut download_errors: Vec<String> = Vec::new();
    for (pp_name, result) in results {
        match result {
            Ok(proxies) => {
                let tagged = tag_nodes(&pp_name, proxies);
                log::info!("Downloaded {} proxies for {pp_name}", tagged.len());
                provider_proxies.insert(pp_name, tagged);
            }
            Err(e) => {
                download_errors.push(format!("{pp_name}: {e}"));
                log::warn!("Failed to download subscription for {pp_name}: {e}");
            }
        }
    }
    if !download_errors.is_empty() {
        bail!(
            "Failed to download proxy providers — profile not generated:\n{}",
            download_errors.join("\n")
        );
    }

    expand_singbox_template(tpl, provider_proxies, groups)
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
    let mut pg_names: HashMap<String, Vec<String>> = HashMap::new();

    // First pass: process expand_group_with outbounds to populate pg_names
    for ob in &tpl_outbounds {
        if ob.get("expand_group_with").is_none() {
            continue;
        }

        let expand_keys = ob["expand_group_with"]
            .as_array()
            .context("expand_group_with must be an array")?;

        let group_tag = ob
            .get("tag")
            .and_then(|v| v.as_str())
            .context("expand_group_with outbound must have a tag")?;

        for the_expand_key in expand_keys {
            let pk_str = the_expand_key
                .as_str()
                .context("expand_group_with entries must be strings")?;
            let provider_names = resolve_template_placeholder(pk_str, &pg_names, groups)?;

            for pp_name in &provider_names {
                let tags = pp_tags.get(pp_name).cloned().unwrap_or_default();
                if tags.is_empty() {
                    continue;
                }
                let new_tag = format!("{group_tag}-{pp_name}");
                pg_names
                    .entry(group_tag.to_string())
                    .or_default()
                    .push(new_tag);
            }
        }
    }

    // Second pass: emit all outbounds with placeholders resolved
    for ob in tpl_outbounds {
        let has_expand = ob.get("expand_group_with").is_some();

        if has_expand {
            let ob_type = ob.get("type").and_then(|v| v.as_str()).unwrap_or("urltest");
            let sb_type = match ob_type {
                "select" => "selector",
                "url-test" | "urltest" => "urltest",
                "fallback" => "urltest",
                _ => "selector",
            };

            let expand_keys = ob["expand_group_with"]
                .as_array()
                .context("expand_group_with must be an array")?;

            let group_tag = ob
                .get("tag")
                .and_then(|v| v.as_str())
                .context("expand_group_with outbound must have a tag")?;

            for the_expand_key in expand_keys {
                let pk_str = the_expand_key
                    .as_str()
                    .context("expand_group_with entries must be strings")?;
                let provider_names = resolve_template_placeholder(pk_str, &pg_names, groups)?;

                for pp_name in &provider_names {
                    let tags = pp_tags.get(pp_name).cloned().unwrap_or_default();
                    if tags.is_empty() {
                        continue;
                    }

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
                    if let Some(default) = ob.get("default") {
                        sb_group["default"] = default.clone();
                    }
                    if let Some(interrupt) = ob.get("interrupt_exist_connections") {
                        sb_group["interrupt_exist_connections"] = interrupt.clone();
                    }

                    new_outbounds.push(sb_group);
                }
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
    fn parse_subscription_outbounds_handles_json_array_singbox_and_yaml() {
        let arr = br#"[{"type":"ss","tag":"hk1","server":"1.2.3.4","server_port":443}]"#;
        assert_eq!(parse_subscription_outbounds(arr).unwrap().len(), 1);

        let sb =
            br#"{"outbounds":[{"type":"vmess","tag":"jp1"},{"type":"direct","tag":"direct"}]}"#;
        assert_eq!(parse_subscription_outbounds(sb).unwrap().len(), 2);

        let yaml = b"proxies:\n  - name: sg1\n    type: ss\n    server: 5.6.7.8\n    port: 443\n";
        let parsed = parse_subscription_outbounds(yaml).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0]["name"], "sg1");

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
        let tag_map: HashMap<String, Vec<String>> = vec![(
            "Auto-pvd".to_string(),
            vec!["Auto-pvd-pvd0".to_string(), "Auto-pvd-pvd1".to_string()],
        )]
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

        let result = resolve_default_placeholder("${PPG.pvd.pvd0}", &tag_map, &ppg);
        let tag = result.unwrap();
        assert!(tag.starts_with("Auto-pvd"));
    }

    #[test]
    fn resolve_default_placeholder_fallback() {
        let tag_map: HashMap<String, Vec<String>> = HashMap::new();
        let ppg: ProxyProviderGroups = HashMap::new();

        let result = resolve_default_placeholder("${PPG.pvd.pvd0}", &tag_map, &ppg);
        assert!(result.is_err());
    }

    #[test]
    fn resolve_default_placeholder_invalid_format() {
        let tag_map: HashMap<String, Vec<String>> = HashMap::new();
        let ppg: ProxyProviderGroups = HashMap::new();

        let result = resolve_default_placeholder("plain-string", &tag_map, &ppg);
        assert!(result.is_err());
    }

    fn load_json_fixture(path: &str) -> JsonValue {
        let full = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), path);
        let data = std::fs::read_to_string(full).unwrap();
        serde_json::from_str(&data).unwrap()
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

    fn make_provider_proxies() -> (
        HashMap<String, Vec<JsonValue>>,
        HashMap<String, Vec<JsonValue>>,
    ) {
        let hajimi = load_json_fixture("tests/proxy-providers/sing-box/hk.json");
        let manbo = load_json_fixture("tests/proxy-providers/sing-box/jp.json");

        let hajimi_arr: Vec<JsonValue> = hajimi.as_array().unwrap().clone();
        let manbo_arr: Vec<JsonValue> = manbo.as_array().unwrap().clone();

        let mut provider_proxies = HashMap::new();
        provider_proxies.insert("hajimi".to_string(), hajimi_arr.clone());
        provider_proxies.insert("manbo".to_string(), manbo_arr.clone());

        let mut expected = HashMap::new();
        expected.insert("hajimi".to_string(), hajimi_arr);
        expected.insert("manbo".to_string(), manbo_arr);
        (provider_proxies, expected)
    }

    #[test]
    fn expand_template_produces_expanded_groups() {
        let tpl = load_json_fixture("tests/templates/sing-box/expand_test_tpl.json");
        let groups = make_groups();
        let (provider_proxies, _) = make_provider_proxies();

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

        let select_manbo = outbounds
            .iter()
            .find(|ob| ob["tag"] == "Select-manbo")
            .expect("Select-manbo missing");
        assert_eq!(select_manbo["type"], "selector");
    }

    #[test]
    fn expand_template_resolves_pgg_placeholder() {
        let tpl = load_json_fixture("tests/templates/sing-box/expand_test_tpl.json");
        let groups = make_groups();
        let (provider_proxies, _) = make_provider_proxies();

        let result = expand_singbox_template(&tpl, provider_proxies, &groups).unwrap();
        let outbounds = result["outbounds"].as_array().unwrap();

        let entry = outbounds.iter().find(|ob| ob["tag"] == "Entry").unwrap();
        let entry_outbounds: Vec<String> = entry["outbounds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();

        assert!(entry_outbounds.contains(&"Auto-hajimi".to_string()));
        assert!(entry_outbounds.contains(&"Auto-manbo".to_string()));
        assert!(entry_outbounds.contains(&"Select-hajimi".to_string()));
        assert!(entry_outbounds.contains(&"Select-manbo".to_string()));
        assert!(entry_outbounds.contains(&"direct".to_string()));
    }

    #[test]
    fn expand_template_resolves_default_placeholder() {
        let tpl = load_json_fixture("tests/templates/sing-box/expand_test_tpl.json");
        let groups = make_groups();
        let (provider_proxies, _) = make_provider_proxies();

        let result = expand_singbox_template(&tpl, provider_proxies, &groups).unwrap();
        let outbounds = result["outbounds"].as_array().unwrap();

        let entry = outbounds.iter().find(|ob| ob["tag"] == "Entry").unwrap();
        let default = entry["default"].as_str().unwrap();
        assert!(default.starts_with("Auto"));

        let select_hajimi = outbounds
            .iter()
            .find(|ob| ob["tag"] == "Select-hajimi")
            .unwrap();
        let sel_default = select_hajimi["default"].as_str().unwrap();
        assert_eq!(sel_default, "${PPG.pvd.hajimi}");
    }

    #[test]
    fn expand_template_appends_proxy_nodes() {
        let tpl = load_json_fixture("tests/templates/sing-box/expand_test_tpl.json");
        let groups = make_groups();
        let (provider_proxies, _) = make_provider_proxies();

        let result = expand_singbox_template(&tpl, provider_proxies, &groups).unwrap();
        let outbounds = result["outbounds"].as_array().unwrap();

        let tags: Vec<&str> = outbounds
            .iter()
            .filter_map(|ob| ob.get("tag").and_then(|t| t.as_str()))
            .collect();
        assert!(tags.contains(&"hk-01"));
        assert!(tags.contains(&"hk-02"));
        assert!(tags.contains(&"hk-03"));
        assert!(tags.contains(&"jp-01"));
        assert!(tags.contains(&"jp-02"));
        assert!(tags.contains(&"jp-03"));
    }

    #[test]
    fn expand_template_injects_clashtui_metadata() {
        let tpl = load_json_fixture("tests/templates/sing-box/expand_test_tpl.json");
        let groups = make_groups();
        let (provider_proxies, _) = make_provider_proxies();

        let result = expand_singbox_template(&tpl, provider_proxies, &groups).unwrap();
        assert!(result.get("clashtui").is_some());
        let ppg = &result["clashtui"]["proxy_provider_groups"];
        assert!(ppg.get("pvd").is_some());
    }

    #[test]
    fn expand_template_preserves_non_outbound_sections() {
        let tpl = load_json_fixture("tests/templates/sing-box/expand_test_tpl.json");
        let groups = make_groups();
        let (provider_proxies, _) = make_provider_proxies();

        let result = expand_singbox_template(&tpl, provider_proxies, &groups).unwrap();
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
}
