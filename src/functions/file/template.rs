use crate::config::{
    CONFIG, CoreType,
    database::{ProfileType, ProxyProviderGroups},
};
use crate::functions::file::net_resource::{
    ExtractNetResources, NetResource, NetResourceUpdate, ResourceSection, validate_resource_bytes,
};
use crate::functions::http::{self, DEFAULT_CONCURRENCY};
use anyhow::{Context as _, bail};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Resolve a `${...}` template placeholder using domain-prefixed syntax.
///
/// Two domains are supported:
/// - `PPG.<group>` or `PPG.<group>.<provider>` — proxy-provider group lookup in `ppg_data`
/// - `PGG.<name>` or `PGG.<name>.<provider>` — proxy-group group lookup in `pg_names`
///
/// Returns the resolved names/tags as a Vec (may be multiple for group-level refs).
pub fn resolve_template_placeholder(
    value: &str,
    pg_names: &HashMap<String, Vec<String>>,
    ppg_data: &ProxyProviderGroups,
) -> anyhow::Result<Vec<String>> {
    let inner = if value.starts_with("${") && value.ends_with('}') {
        &value[2..value.len() - 1]
    } else {
        bail!("Template placeholder must be wrapped in ${{}}: {value}");
    };

    let (domain, path) = inner
        .split_once('.')
        .map(|(d, p)| (d, p.to_string()))
        .unwrap_or_else(|| (inner, String::new()));

    match domain {
        "PPG" => {
            if path.is_empty() {
                bail!("PPG placeholder requires a group name: ${{PPG.<group>}}");
            }
            let mut parts: Vec<&str> = path.split('.').collect();
            let group_name = parts.remove(0);
            let providers = ppg_data.get(group_name).with_context(|| {
                format!("PPG group '{group_name}' not found in proxy-provider groups")
            })?;

            if let Some(provider_name) = parts.first() {
                providers.get(*provider_name).with_context(|| {
                    format!("Provider '{provider_name}' not found in PPG group '{group_name}'")
                })?;
                Ok(vec![provider_name.to_string()])
            } else {
                Ok(providers.keys().cloned().collect())
            }
        }
        "PGG" => {
            if path.is_empty() {
                bail!("PGG placeholder requires a template name: ${{PGG.<name>}}");
            }
            let mut parts: Vec<&str> = path.split('.').collect();
            let group_name = parts.remove(0);
            let names = pg_names.get(group_name).with_context(|| {
                format!("PGG template '{group_name}' not found in generated proxy-group names")
            })?;
            if let Some(provider_name) = parts.first() {
                let suffix = format!("-{provider_name}");
                let filtered: Vec<String> = names
                    .iter()
                    .filter(|n| n.ends_with(&suffix))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    bail!(
                        "PGG entry ending with '{suffix}' not found in generated proxy-group names for '{group_name}'"
                    );
                }
                Ok(filtered)
            } else {
                Ok(names.clone())
            }
        }
        _ => bail!("Unknown domain prefix '{domain}' in template placeholder. Expected PPG or PGG"),
    }
}

mod mihomo;
pub mod singbox;

/// Records a proxy name rename applied during deduplication.
#[derive(Clone, Debug, PartialEq)]
pub struct RenameEntry {
    pub origin_name: String,
    pub new_name: String,
}

/// Per-provider rename record: provider_name -> list of renames applied.
pub type RenameRecord = HashMap<String, Vec<RenameEntry>>;

/// Deduplicate proxy names across proxy-providers.
///
/// Proxies are processed in iteration order (determined by the providers HashMap).
/// First occurrence of a name wins; subsequent collisions are renamed to
/// `<origin_name>-<provider_name>`. Returns the deduplicated proxy map and
/// a rename record grouped by provider.
pub(super) fn dedup_mihomo_proxy_names(
    providers: HashMap<String, Vec<serde_yml::Value>>,
) -> (HashMap<String, Vec<serde_yml::Value>>, RenameRecord) {
    let mut seen: HashSet<String> = HashSet::new();
    let mut rename_record: RenameRecord = HashMap::new();
    let mut result: HashMap<String, Vec<serde_yml::Value>> = HashMap::new();

    for (pp_name, proxies) in providers {
        let mut renamed_proxies = Vec::new();
        let mut pp_renames: Vec<RenameEntry> = Vec::new();

        for mut proxy in proxies {
            if let Some(serde_yml::Value::String(name)) = proxy.get("name") {
                let name_str = name.clone();
                if seen.contains(&name_str) {
                    let new_name = format!("{}-{}", name_str, pp_name);
                    pp_renames.push(RenameEntry {
                        origin_name: name_str,
                        new_name: new_name.clone(),
                    });
                    seen.insert(new_name.clone());
                    proxy["name"] = serde_yml::Value::String(new_name);
                } else {
                    seen.insert(name_str);
                }
            }
            renamed_proxies.push(proxy);
        }

        if !pp_renames.is_empty() {
            rename_record.insert(pp_name.clone(), pp_renames);
        }
        result.insert(pp_name, renamed_proxies);
    }

    (result, rename_record)
}

pub fn get_all_templates() -> std::io::Result<Vec<String>> {
    let dir = crate::config::templates_dir(CONFIG.current_core());
    Ok(std::fs::read_dir(dir)?
        .collect::<std::io::Result<Vec<std::fs::DirEntry>>>()?
        .into_iter()
        .map(|p| {
            p.file_name()
                .into_string()
                .unwrap_or("Containing non UTF-8 char".to_owned())
        })
        .collect())
}

fn parse_ppg_from_content(
    core: CoreType,
    content: &str,
    path: &Path,
) -> anyhow::Result<Option<ProxyProviderGroups>> {
    if content.trim().is_empty() {
        return Ok(None);
    }
    match core {
        CoreType::Singbox => {
            let value: serde_json::Value = serde_json::from_str(content)
                .with_context(|| format!("Failed to parse JSON: {}", path.display()))?;
            value
                .get("clashtui")
                .and_then(|c| c.get("proxy_provider_groups"))
                .map(|g| serde_json::from_value(g.clone()))
                .transpose()
                .with_context(|| {
                    format!(
                        "Failed to parse clashtui.proxy_provider_groups in: {}",
                        path.display()
                    )
                })
        }
        CoreType::Mihomo => {
            let value: serde_yml::Value = serde_yml::from_str(content)
                .with_context(|| format!("Failed to parse YAML: {}", path.display()))?;
            value
                .get("clashtui")
                .and_then(|c| c.get("proxy_provider_groups"))
                .map(|g| serde_yml::from_value(g.clone()))
                .transpose()
                .with_context(|| {
                    format!(
                        "Failed to parse clashtui.proxy_provider_groups in: {}",
                        path.display()
                    )
                })
        }
    }
}

/// Read `clashtui.proxy_provider_groups` from a template file in `templates/`.
/// Falls back to the shared `template_proxy_providers.yaml` if absent or empty.
pub fn read_template_ppg(
    core: CoreType,
    template_name: &str,
) -> anyhow::Result<ProxyProviderGroups> {
    let path = crate::config::templates_dir(core).join(template_name);
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read template: {}", path.display()))?;
    match parse_ppg_from_content(core, &content, &path)? {
        Some(g) if !g.is_empty() => Ok(g),
        _ => read_shared_template_ppg(core),
    }
}

/// Read proxy-provider groups from the shared `template_proxy_providers.yaml`.
fn read_shared_template_ppg(core: CoreType) -> anyhow::Result<ProxyProviderGroups> {
    let path = crate::config::core_data_dir(core).join("template_proxy_providers.yaml");
    if !path.exists() {
        return Ok(ProxyProviderGroups::new());
    }
    let content = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "Failed to read template_proxy_providers: {}",
            path.display()
        )
    })?;
    if content.trim().is_empty() {
        return Ok(ProxyProviderGroups::new());
    }
    let groups: ProxyProviderGroups = serde_yml::from_str(&content).with_context(|| {
        format!(
            "Failed to parse template_proxy_providers.yaml: {}",
            path.display()
        )
    })?;
    log::info!(
        "Read proxy-provider groups from shared template_proxy_providers.yaml ({} groups)",
        groups.len()
    );
    Ok(groups)
}

/// Read `clashtui.proxy_provider_groups` from a generated profile file in `profiles/`.
pub fn read_profile_ppg(profile_name: &str) -> anyhow::Result<ProxyProviderGroups> {
    read_profile_ppg_for_core(CONFIG.current_core(), profile_name)
}

pub fn read_profile_ppg_for_core(
    core: CoreType,
    profile_name: &str,
) -> anyhow::Result<ProxyProviderGroups> {
    let path =
        crate::config::profiles_dir(core).join(format!("{profile_name}.{}", core.profile_ext()));
    if !path.exists() {
        return Ok(ProxyProviderGroups::new());
    }
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read profile: {}", path.display()))?;
    Ok(parse_ppg_from_content(core, &content, &path)?.unwrap_or_default())
}

/// Verify that all proxy-provider files for a template profile exist.
/// Returns an error listing missing files, or Ok(()) if all are present.
pub fn check_template_ppg_availability(
    profile: &crate::config::database::Profile,
) -> anyhow::Result<()> {
    if !matches!(profile.dtype, ProfileType::Template { .. }) {
        return Ok(());
    }

    let groups = read_profile_ppg_for_core(profile.core, &profile.name)?;
    if groups.is_empty() {
        return Ok(());
    }

    let is_singbox = profile.core == CoreType::Singbox;
    let mut missing: Vec<String> = Vec::new();
    for providers in groups.values() {
        for (name, url) in providers {
            let path = if is_singbox {
                singbox::proxy_provider_cache_path(url)
            } else {
                let cfg_dir = PathBuf::from(&CONFIG.cfg_file.mihomo.core.config_dir);
                let hash = format!("{:x}", md5::compute(url.as_bytes()));
                cfg_dir.join(format!("proxies/{hash}"))
            };
            if !path.exists() {
                missing.push(format!("  {name} ({url}) -> {}", path.display()));
            }
        }
    }

    if !missing.is_empty() {
        bail!(
            "Proxy-provider files missing for template profile '{}':\n{}\nRun update first.",
            profile.name,
            missing.join("\n")
        );
    }
    Ok(())
}

/// Generate a profile from a template for either Mihomo or sing-box.
pub fn apply_template(
    core: CoreType,
    tpl_name: &str,
    profile_name: &str,
    with_proxy: bool,
) -> anyhow::Result<()> {
    let groups = read_template_ppg(core, tpl_name)?;
    let path = crate::config::templates_dir(core).join(tpl_name);
    let file =
        std::fs::File::open(&path).with_context(|| format!("Opening template {tpl_name}"))?;

    match core {
        CoreType::Mihomo => {
            let map: serde_yml::Mapping = serde_yml::from_reader(file)?;
            let gened = match map
                .get("clashtui_template_version")
                .and_then(|v| v.as_u64())
            {
                None | Some(1) => mihomo::gen_template(map, tpl_name, &groups)?,
                Some(v) => bail!("Unsupported clashtui_template_version: {v}"),
            };
            let output_path =
                crate::config::profiles_dir(CoreType::Mihomo).join(format!("{profile_name}.yaml"));
            let yaml = serde_yml::to_string(&gened)?;
            crate::config::atomic_write(&output_path, yaml.as_bytes())?;
        }
        CoreType::Singbox => {
            let map: serde_json::Value = serde_json::from_reader(file)?;
            let gened = singbox::gen_template_singbox(&map, tpl_name, &groups, with_proxy, false)?;
            let output_path =
                crate::config::profiles_dir(CoreType::Singbox).join(format!("{profile_name}.json"));
            let json = serde_json::to_string_pretty(&gened)?;
            crate::config::atomic_write(&output_path, json.as_bytes())?;
        }
    }

    CONFIG.upsert_profile(
        core,
        profile_name,
        ProfileType::Template {
            template: tpl_name.to_owned(),
        },
    )?;
    Ok(())
}

const PROXY_PROVIDERS: &str = "proxy-providers";
const PROXY_GROUPS: &str = "proxy-groups";
const PROXIES: &str = "proxies";
const RULE_PROVIDERS: &str = "rule-providers";
const RULES: &str = "rules";

/// Remove net resource sections (`proxy-providers`, `rule-providers`) and embed
/// their remote content into the profile YAML. Uses local provider cache when valid,
/// otherwise downloads concurrently and caches via atomic write.
pub fn update_profile_without_pp(
    mut tpl: serde_yml::Mapping,
    with_proxy: bool,
) -> anyhow::Result<(serde_yml::Mapping, Vec<NetResourceUpdate>)> {
    let mut statuses: Vec<NetResourceUpdate> = Vec::new();
    let cfg_dir = PathBuf::from(&CONFIG.cfg_file.mihomo.core.config_dir);

    // --- Proxy-Providers ---
    #[derive(serde::Deserialize, Debug)]
    struct PPitem {
        url: Option<String>,
        #[serde(flatten)]
        __others: serde_yml::Value,
    }

    let pp_proxies = if let Some(pps) = tpl.remove(PROXY_PROVIDERS) {
        let pps: HashMap<String, PPitem> = serde_yml::from_value(pps)?;
        let items: Vec<(String, String, String)> = pps
            .into_iter()
            .filter_map(|(pp_name, pp)| {
                let url = pp.url?;
                let pp_path = pp
                    .__others
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned();
                Some((pp_name, url, pp_path))
            })
            .collect();

        let fetched = http::parallel_map(items, DEFAULT_CONCURRENCY, |(pp_name, url, pp_path)| {
            let hash = format!("{:x}", md5::compute(url.as_bytes()));
            let fallback_path = format!("proxies/{hash}");
            for candidate in [pp_path.as_str(), fallback_path.as_str()] {
                if candidate.is_empty() {
                    continue;
                }
                let dest = cfg_dir.join(candidate);
                if let Ok(buf) = std::fs::read(&dest)
                    && let Ok(yaml) = serde_yml::from_slice::<serde_yml::Mapping>(&buf)
                {
                    return (pp_name, url, Ok(yaml));
                }
            }
            match http::download_profile(&url, with_proxy) {
                Ok(buf) => match serde_yml::from_slice::<serde_yml::Mapping>(&buf) {
                    Ok(yaml) => {
                        let cache_rel = if !pp_path.is_empty() {
                            pp_path.as_str()
                        } else {
                            fallback_path.as_str()
                        };
                        let _ = crate::config::atomic_write(&cfg_dir.join(cache_rel), &buf);
                        (pp_name, url, Ok(yaml))
                    }
                    Err(e) => (pp_name, url, Err(e.to_string())),
                },
                Err(e) => (pp_name, url, Err(e.to_string())),
            }
        });

        let mut pp_proxies: HashMap<String, Vec<serde_yml::Value>> = HashMap::new();
        for (pp_name, url, result) in fetched {
            match result {
                Ok(mut loaded) => {
                    let loaded_proxies: Vec<serde_yml::Value> = loaded
                        .remove(PROXIES)
                        .and_then(|v| serde_yml::from_value(v).ok())
                        .unwrap_or_default();
                    pp_proxies.insert(pp_name.clone(), loaded_proxies);
                    statuses.push(NetResourceUpdate {
                        name: pp_name,
                        url,
                        section: ResourceSection::ProxyProvider,
                        ok: true,
                        error: None,
                    });
                }
                Err(e) => {
                    statuses.push(NetResourceUpdate {
                        name: pp_name,
                        url,
                        section: ResourceSection::ProxyProvider,
                        ok: false,
                        error: Some(e),
                    });
                }
            }
        }
        let (pp_proxies, _rename_record) = dedup_mihomo_proxy_names(pp_proxies);
        pp_proxies
    } else {
        HashMap::new()
    };

    if !pp_proxies.is_empty() {
        tpl = inline_proxy_providers(tpl, pp_proxies)?;
    }

    // --- Rule-Providers ---
    #[derive(serde::Deserialize, Debug)]
    struct RPitem {
        url: Option<String>,
        #[serde(flatten)]
        __others: serde_yml::Value,
    }

    if let Some(rps) = tpl.remove(RULE_PROVIDERS) {
        let rps: HashMap<String, RPitem> = serde_yml::from_value(rps)?;
        let items: Vec<(String, String, String)> = rps
            .into_iter()
            .filter_map(|(rp_name, rp)| {
                let url = rp.url?;
                let rp_path = rp
                    .__others
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned();
                Some((rp_name, url, rp_path))
            })
            .collect();

        let fetched = http::parallel_map(items, DEFAULT_CONCURRENCY, |(rp_name, url, rp_path)| {
            if !rp_path.is_empty() {
                let dest = cfg_dir.join(&rp_path);
                if let Ok(buf) = std::fs::read(&dest)
                    && let Ok(yaml) = serde_yml::from_slice::<serde_yml::Mapping>(&buf)
                {
                    return (rp_name, url, Ok(yaml));
                }
            }
            match http::download_profile(&url, with_proxy) {
                Ok(buf) => match serde_yml::from_slice::<serde_yml::Mapping>(&buf) {
                    Ok(yaml) => {
                        if !rp_path.is_empty() {
                            let _ = crate::config::atomic_write(&cfg_dir.join(&rp_path), &buf);
                        }
                        (rp_name, url, Ok(yaml))
                    }
                    Err(e) => (rp_name, url, Err(e.to_string())),
                },
                Err(e) => (rp_name, url, Err(e.to_string())),
            }
        });

        let mut all_rules: Vec<serde_yml::Value> = Vec::new();
        for (rp_name, url, result) in fetched {
            match result {
                Ok(mut loaded) => {
                    let rules: Vec<serde_yml::Value> = loaded
                        .remove("payload")
                        .or_else(|| loaded.remove(RULES))
                        .and_then(|v| serde_yml::from_value(v).ok())
                        .unwrap_or_default();
                    all_rules.extend(rules);
                    statuses.push(NetResourceUpdate {
                        name: rp_name,
                        url,
                        section: ResourceSection::RuleProvider,
                        ok: true,
                        error: None,
                    });
                }
                Err(e) => {
                    statuses.push(NetResourceUpdate {
                        name: rp_name,
                        url,
                        section: ResourceSection::RuleProvider,
                        ok: false,
                        error: Some(e),
                    });
                }
            }
        }
        tpl = inline_rule_providers(tpl, &all_rules);
    }

    Ok((tpl, statuses))
}

pub fn inline_proxy_providers(
    mut tpl: serde_yml::Mapping,
    pp_proxies: HashMap<String, Vec<serde_yml::Value>>,
) -> anyhow::Result<serde_yml::Mapping> {
    #[derive(serde::Deserialize, serde::Serialize, Debug)]
    struct PGitem {
        #[serde(rename = "use")]
        #[serde(skip_serializing_if = "Option::is_none")]
        us_: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        proxies: Option<Vec<String>>,
        #[serde(flatten)]
        __others: serde_yml::Value,
    }

    if pp_proxies.is_empty() {
        return Ok(tpl);
    }

    let pgs = tpl
        .remove(PROXY_GROUPS)
        .ok_or(anyhow::anyhow!("{PROXY_GROUPS} not found"))?;
    let mut pgs: Vec<PGitem> = serde_yml::from_value(pgs)?;
    for pg in &mut pgs {
        let mut proxies = pg.proxies.take().unwrap_or_default();
        if let Some(uses) = pg.us_.take() {
            for pp_name in uses {
                proxies.extend(
                    pp_proxies
                        .get(&pp_name)
                        .iter()
                        .flat_map(|v| v.iter())
                        .filter_map(|proxy| proxy.get("name"))
                        .filter_map(|name| name.as_str().map(str::to_owned)),
                );
            }
        }
        pg.proxies = if proxies.is_empty() {
            Some(vec!["COMPATIBLE".to_owned()])
        } else {
            Some(proxies)
        };
    }
    tpl.insert(PROXY_GROUPS.into(), serde_yml::to_value(pgs)?);

    let mut tpl_proxies: Vec<serde_yml::Value> = tpl
        .remove(PROXIES)
        .and_then(|v| serde_yml::from_value(v).ok())
        .unwrap_or_default();
    tpl_proxies.extend(pp_proxies.into_values().flatten());
    tpl.insert(PROXIES.into(), tpl_proxies.into());

    Ok(tpl)
}

pub fn inline_rule_providers(
    mut tpl: serde_yml::Mapping,
    all_rules: &[serde_yml::Value],
) -> serde_yml::Mapping {
    if all_rules.is_empty() {
        return tpl;
    }
    let mut existing_rules: Vec<serde_yml::Value> = tpl
        .remove(RULES)
        .and_then(|v| serde_yml::from_value(v).ok())
        .unwrap_or_default();
    existing_rules.extend(all_rules.iter().cloned());
    tpl.insert(RULES.into(), existing_rules.into());
    tpl
}

/// Download only net resources whose local cache files are currently missing on disk.
pub fn fetch_missing_net_resources(
    yaml: &serde_yml::Mapping,
    base_dir: &Path,
    with_proxy: bool,
) -> Vec<NetResourceUpdate> {
    let missing: Vec<NetResource> = yaml
        .extract(&[
            ResourceSection::ProxyProvider,
            ResourceSection::RuleProvider,
        ])
        .into_iter()
        .filter(|resource| !base_dir.join(&resource.path).exists())
        .collect();
    fetch_net_resource_statuses_from_resources(&missing, base_dir, with_proxy)
}

pub fn fetch_net_resource_statuses_from_resources(
    resources: &[NetResource],
    base_dir: &Path,
    with_proxy: bool,
) -> Vec<NetResourceUpdate> {
    if resources.is_empty() {
        return Vec::new();
    }

    let items: Vec<NetResource> = resources.to_vec();
    http::parallel_map(items, DEFAULT_CONCURRENCY, |resource| {
        let dest = base_dir.join(&resource.path);
        match http::download_profile(&resource.url, with_proxy).and_then(|buf| {
            validate_resource_bytes(resource.format, &buf)?;
            crate::config::atomic_write(&dest, &buf)
        }) {
            Ok(()) => NetResourceUpdate {
                name: resource.name,
                url: resource.url,
                section: resource.section,
                ok: true,
                error: None,
            },
            Err(e) => NetResourceUpdate {
                name: resource.name,
                url: resource.url,
                section: resource.section,
                ok: false,
                error: Some(format!("{e:#}")),
            },
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn make_ppg() -> ProxyProviderGroups {
        let mut groups = ProxyProviderGroups::new();
        let mut providers = std::collections::BTreeMap::new();
        providers.insert(
            "pvd0".to_string(),
            "https://example.com/sub1.yaml".to_string(),
        );
        providers.insert(
            "pvd1".to_string(),
            "https://example.com/sub2.yaml".to_string(),
        );
        groups.insert("pvd".to_string(), providers);
        groups
    }

    #[test]
    fn parse_ppg_from_content_distinguishes_json_and_yaml() {
        let json = r#"{"clashtui":{"proxy_provider_groups":{"pvd":{"s1":"https://e.com/1"}}}}"#;
        let parsed = parse_ppg_from_content(CoreType::Singbox, json, Path::new("t.json")).unwrap();
        assert_eq!(parsed.unwrap()["pvd"]["s1"], "https://e.com/1");

        let yaml = "clashtui:\n  proxy_provider_groups:\n    pvd:\n      m1: https://e.com/2\n";
        let parsed = parse_ppg_from_content(CoreType::Mihomo, yaml, Path::new("t.yaml")).unwrap();
        assert_eq!(parsed.unwrap()["pvd"]["m1"], "https://e.com/2");
    }

    #[test]
    fn test_resolve_ppg_group() {
        let ppg = make_ppg();
        let pg_names = HashMap::new();
        let result = resolve_template_placeholder("${PPG.pvd}", &pg_names, &ppg).unwrap();
        assert_eq!(result, vec!["pvd0", "pvd1"]);
    }

    #[test]
    fn test_resolve_ppg_specific_provider() {
        let ppg = make_ppg();
        let pg_names = HashMap::new();
        let result = resolve_template_placeholder("${PPG.pvd.pvd0}", &pg_names, &ppg).unwrap();
        assert_eq!(result, vec!["pvd0"]);
    }

    #[test]
    fn test_resolve_pgg() {
        let ppg = make_ppg();
        let mut pg_names = HashMap::new();
        pg_names.insert(
            "auto".to_string(),
            vec!["auto-pvd0".to_string(), "auto-pvd1".to_string()],
        );
        let result = resolve_template_placeholder("${PGG.auto}", &pg_names, &ppg).unwrap();
        assert_eq!(result, vec!["auto-pvd0", "auto-pvd1"]);
    }

    #[test]
    fn test_resolve_pgg_specific_provider() {
        let ppg = make_ppg();
        let mut pg_names = HashMap::new();
        pg_names.insert(
            "auto".to_string(),
            vec!["auto-pvd0".to_string(), "auto-pvd1".to_string()],
        );
        let result = resolve_template_placeholder("${PGG.auto.pvd0}", &pg_names, &ppg).unwrap();
        assert_eq!(result, vec!["auto-pvd0"]);
    }

    #[test]
    fn test_resolve_unknown_domain() {
        let ppg = make_ppg();
        let pg_names = HashMap::new();
        let result = resolve_template_placeholder("${XYZ.thing}", &pg_names, &ppg);
        assert!(result.is_err());
    }

    #[test]
    fn test_resolve_missing_group() {
        let ppg = make_ppg();
        let pg_names = HashMap::new();
        let result = resolve_template_placeholder("${PPG.nonexistent}", &pg_names, &ppg);
        assert!(result.is_err());
    }

    #[test]
    fn test_resolve_missing_pgg_template() {
        let ppg = make_ppg();
        let pg_names = HashMap::new();
        let result = resolve_template_placeholder("${PGG.nonexistent}", &pg_names, &ppg);
        assert!(result.is_err());
    }

    #[test]
    fn test_resolve_missing_ppg_provider() {
        let ppg = make_ppg();
        let pg_names = HashMap::new();
        let result = resolve_template_placeholder("${PPG.pvd.nonexistent}", &pg_names, &ppg);
        assert!(result.is_err());
    }

    #[test]
    fn test_resolve_ppg_missing_group_name() {
        let ppg = make_ppg();
        let pg_names = HashMap::new();
        let result = resolve_template_placeholder("${PPG}", &pg_names, &ppg);
        assert!(result.is_err());
    }

    fn make_profile_yaml(
        proxy_groups: serde_yml::Value,
        proxies: serde_yml::Value,
    ) -> serde_yml::Mapping {
        let mut tpl = serde_yml::Mapping::new();
        tpl.insert("proxy-groups".into(), proxy_groups);
        tpl.insert("proxies".into(), proxies);
        tpl
    }

    fn make_pp_proxies() -> HashMap<String, Vec<serde_yml::Value>> {
        let mut pp = HashMap::new();
        pp.insert(
            "pvd0".to_string(),
            vec![
                serde_yml::from_str::<serde_yml::Value>(
                    "name: HK-01\ntype: ss\nserver: hk1.example.com\nport: 443",
                )
                .unwrap(),
                serde_yml::from_str::<serde_yml::Value>(
                    "name: HK-02\ntype: vmess\nserver: hk2.example.com\nport: 8443",
                )
                .unwrap(),
            ],
        );
        pp.insert(
            "pvd1".to_string(),
            vec![
                serde_yml::from_str::<serde_yml::Value>(
                    "name: JP-01\ntype: ss\nserver: jp1.example.com\nport: 8388",
                )
                .unwrap(),
            ],
        );
        pp
    }

    #[test]
    fn inline_pp_replaces_use_with_proxy_names() {
        let pp_proxies = make_pp_proxies();
        let pg_str = r#"
- name: Select
  type: select
  proxies:
    - DIRECT
- name: Auto
  type: url-test
  url: https://www.gstatic.com/generate_204
  interval: 300
  use:
    - pvd0
    - pvd1
- name: Direct
  type: select
  proxies:
    - DIRECT
"#;
        let pgs = serde_yml::from_str(pg_str).unwrap();
        let tpl = make_profile_yaml(pgs, serde_yml::Value::Sequence(vec![]));

        let result = inline_proxy_providers(tpl, pp_proxies).unwrap();

        let result_pgs: Vec<serde_yml::Value> =
            serde_yml::from_value(result.get("proxy-groups").unwrap().clone()).unwrap();
        let auto = &result_pgs[1];
        let proxies: Vec<String> = auto
            .get("proxies")
            .and_then(|v| serde_yml::from_value(v.clone()).ok())
            .unwrap();
        assert_eq!(proxies, vec!["HK-01", "HK-02", "JP-01"]);
        assert!(auto.get("use").is_none());

        let result_all_proxies: Vec<serde_yml::Value> =
            serde_yml::from_value(result.get("proxies").unwrap().clone()).unwrap();
        assert_eq!(result_all_proxies.len(), 3);
    }

    #[test]
    fn inline_pp_empty_use_gets_compatible() {
        let pp_proxies = make_pp_proxies();
        let pg_str = r#"
- name: Empty
  type: select
  use:
    - nonexistent
"#;
        let pgs = serde_yml::from_str(pg_str).unwrap();
        let tpl = make_profile_yaml(pgs, serde_yml::Value::Sequence(vec![]));

        let result = inline_proxy_providers(tpl, pp_proxies).unwrap();

        let result_pgs: Vec<serde_yml::Value> =
            serde_yml::from_value(result.get("proxy-groups").unwrap().clone()).unwrap();
        let proxies: Vec<String> = result_pgs[0]
            .get("proxies")
            .and_then(|v| serde_yml::from_value(v.clone()).ok())
            .unwrap();
        assert_eq!(proxies, vec!["COMPATIBLE"]);
    }

    #[test]
    fn inline_pp_preserves_direct_proxies() {
        let pp_proxies = make_pp_proxies();
        let pg_str = r#"
- name: Select
  type: select
  proxies:
    - DIRECT
    - REJECT
"#;
        let pgs = serde_yml::from_str(pg_str).unwrap();
        let tpl = make_profile_yaml(pgs, serde_yml::Value::Sequence(vec![]));

        let result = inline_proxy_providers(tpl, pp_proxies).unwrap();

        let result_pgs: Vec<serde_yml::Value> =
            serde_yml::from_value(result.get("proxy-groups").unwrap().clone()).unwrap();
        let proxies: Vec<String> = result_pgs[0]
            .get("proxies")
            .and_then(|v| serde_yml::from_value(v.clone()).ok())
            .unwrap();
        assert_eq!(proxies, vec!["DIRECT", "REJECT"]);
    }

    #[test]
    fn inline_pp_noop_when_empty_pp_proxies() {
        let pp_proxies: HashMap<String, Vec<serde_yml::Value>> = HashMap::new();
        let pg_str = r#"
- name: Select
  type: select
  proxies:
    - DIRECT
"#;
        let pgs = serde_yml::from_str(pg_str).unwrap();
        let tpl = make_profile_yaml(pgs, serde_yml::Value::Sequence(vec![]));
        let tpl_clone = tpl.clone();

        let result = inline_proxy_providers(tpl, pp_proxies).unwrap();
        assert_eq!(result, tpl_clone);
    }

    #[test]
    fn inline_rules_extends_existing() {
        let mut tpl = serde_yml::Mapping::new();
        tpl.insert(
            "rules".into(),
            serde_yml::to_value(vec!["MATCH,DIRECT"]).unwrap(),
        );
        let rules: Vec<serde_yml::Value> = vec![
            serde_yml::Value::String("DOMAIN-SUFFIX,google.com,Proxy".into()),
            serde_yml::Value::String("IP-CIDR,10.0.0.0/8,DIRECT".into()),
        ];

        let result = inline_rule_providers(tpl, &rules);

        let result_rules: Vec<String> = result
            .get("rules")
            .and_then(|v| serde_yml::from_value(v.clone()).ok())
            .unwrap();
        assert_eq!(
            result_rules,
            vec![
                "MATCH,DIRECT",
                "DOMAIN-SUFFIX,google.com,Proxy",
                "IP-CIDR,10.0.0.0/8,DIRECT"
            ]
        );
    }

    #[test]
    fn inline_rules_noop_when_empty() {
        let mut tpl = serde_yml::Mapping::new();
        tpl.insert(
            "rules".into(),
            serde_yml::to_value(vec!["MATCH,DIRECT"]).unwrap(),
        );
        let tpl_clone = tpl.clone();

        let result = inline_rule_providers(tpl, &[]);
        assert_eq!(result, tpl_clone);
    }

    #[test]
    fn inline_rules_creates_rules_when_missing() {
        let tpl = serde_yml::Mapping::new();
        let rules: Vec<serde_yml::Value> = vec![serde_yml::Value::String(
            "DOMAIN-SUFFIX,ads.example.com,REJECT".into(),
        )];

        let result = inline_rule_providers(tpl, &rules);

        let result_rules: Vec<String> = result
            .get("rules")
            .and_then(|v| serde_yml::from_value(v.clone()).ok())
            .unwrap();
        assert_eq!(result_rules, vec!["DOMAIN-SUFFIX,ads.example.com,REJECT"]);
    }

    #[test]
    fn inline_pp_combines_proxies_and_use() {
        let pp_proxies = make_pp_proxies();
        let pg_str = r#"
- name: Combined
  type: fallback
  proxies:
    - DIRECT
  use:
    - pvd0
  url: https://www.gstatic.com/generate_204
  interval: 300
"#;
        let pgs = serde_yml::from_str(pg_str).unwrap();
        let tpl = make_profile_yaml(pgs, serde_yml::Value::Sequence(vec![]));

        let result = inline_proxy_providers(tpl, pp_proxies).unwrap();

        let result_pgs: Vec<serde_yml::Value> =
            serde_yml::from_value(result.get("proxy-groups").unwrap().clone()).unwrap();
        let proxies: Vec<String> = result_pgs[0]
            .get("proxies")
            .and_then(|v| serde_yml::from_value(v.clone()).ok())
            .unwrap();
        assert_eq!(proxies, vec!["DIRECT", "HK-01", "HK-02"]);
        assert!(result_pgs[0].get("use").is_none());
    }
}
