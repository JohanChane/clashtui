use crate::config::{
    CONFIG, Config, CoreType,
    database::{ProfileType, ProxyProviderGroups},
};
use crate::http::{self, DEFAULT_CONCURRENCY};
use crate::profile::net_resource::mihomo_provider_cache_rel_path;
use anyhow::{Context as _, bail, ensure};
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Resolve a `${...}` template placeholder using domain-prefixed syntax.
///
/// Two domains are supported:
/// - `PPG.<group>` or `PPG.<group>.<provider>` — proxy-provider group lookup in `ppg_data`
/// - `PGG.<name>` or `PGG.<name>.<provider>` — proxy-group group lookup in `pg_names`
///
/// Returns the resolved names/tags as a Vec (may be multiple for group-level refs).
pub fn resolve_template_placeholder(
    value: &str,
    pg_names: &IndexMap<String, Vec<String>>,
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

/// Deduplicate proxy names/tags across providers in deterministic provider order.
///
/// Providers are processed in lexicographical order by provider name; the first
/// occurrence of a name wins and subsequent collisions are renamed to
/// `<origin_name>-<provider_name>` (appending `-<n>` if that suffixed name also collides).
pub(super) fn dedup_provider_items<T>(
    mut providers: HashMap<String, Vec<T>>,
    get_name: impl Fn(&T) -> Option<&str>,
    mut set_name: impl FnMut(&mut T, String),
) -> HashMap<String, Vec<T>> {
    let mut keys: Vec<String> = providers.keys().cloned().collect();
    keys.sort();

    let mut seen: HashSet<String> = HashSet::new();
    let mut result: HashMap<String, Vec<T>> = HashMap::with_capacity(providers.len());

    for pp_name in keys {
        let Some(proxies) = providers.remove(&pp_name) else {
            continue;
        };
        let mut renamed_proxies = Vec::with_capacity(proxies.len());
        for mut proxy in proxies {
            if let Some(name) = get_name(&proxy).map(str::to_owned) {
                if seen.contains(&name) {
                    let base = format!("{name}-{pp_name}");
                    let mut candidate = base.clone();
                    let mut idx = 2usize;
                    while seen.contains(&candidate) {
                        candidate = format!("{base}-{idx}");
                        idx += 1;
                    }
                    seen.insert(candidate.clone());
                    set_name(&mut proxy, candidate);
                } else {
                    seen.insert(name);
                }
            }
            renamed_proxies.push(proxy);
        }
        result.insert(pp_name, renamed_proxies);
    }

    result
}

pub(super) fn dedup_mihomo_proxy_names(
    providers: HashMap<String, Vec<serde_yml::Value>>,
) -> HashMap<String, Vec<serde_yml::Value>> {
    dedup_provider_items(
        providers,
        |proxy| proxy.get("name").and_then(serde_yml::Value::as_str),
        |proxy, new_name| {
            proxy["name"] = serde_yml::Value::String(new_name);
        },
    )
}

pub fn get_all_templates() -> std::io::Result<Vec<String>> {
    let dir = CONFIG.templates_dir(CONFIG.current_core());
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .collect::<std::io::Result<Vec<std::fs::DirEntry>>>()?
        .into_iter()
        .filter(|entry| entry.file_type().is_ok_and(|ft| ft.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    Ok(names)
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
fn read_template_ppg_in(
    cfg: &Config,
    core: CoreType,
    template_name: &str,
) -> anyhow::Result<ProxyProviderGroups> {
    let path = cfg.templates_dir(core).join(template_name);
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read template: {}", path.display()))?;
    match parse_ppg_from_content(core, &content, &path)? {
        Some(g) if !g.is_empty() => Ok(g),
        _ => read_shared_template_ppg_in(cfg, core),
    }
}

/// Read proxy-provider groups from the shared `template_proxy_providers.yaml`.
fn read_shared_template_ppg_in(
    cfg: &Config,
    core: CoreType,
) -> anyhow::Result<ProxyProviderGroups> {
    let path = cfg
        .core_data_dir(core)
        .join("template_proxy_providers.yaml");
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
pub fn read_profile_ppg_for_core(
    core: CoreType,
    profile_name: &str,
) -> anyhow::Result<ProxyProviderGroups> {
    read_profile_ppg_in(&CONFIG, core, profile_name)
}

pub(crate) fn read_profile_ppg_in(
    cfg: &Config,
    core: CoreType,
    profile_name: &str,
) -> anyhow::Result<ProxyProviderGroups> {
    let path = cfg
        .profiles_dir(core)
        .join(format!("{profile_name}.{}", core.profile_ext()));
    if !path.exists() {
        return Ok(ProxyProviderGroups::new());
    }
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read profile: {}", path.display()))?;
    Ok(parse_ppg_from_content(core, &content, &path)?.unwrap_or_default())
}

/// Verify that all proxy-provider files for a template profile exist.
/// Returns an error listing missing files, or Ok(()) if all are present.
pub(crate) fn check_template_ppg_availability_in(
    cfg: &Config,
    profile: &crate::config::database::Profile,
) -> anyhow::Result<()> {
    if !matches!(profile.kind, ProfileType::Template { .. }) {
        return Ok(());
    }

    let groups = read_profile_ppg_in(cfg, profile.core, &profile.name)?;
    if groups.is_empty() {
        return Ok(());
    }

    let is_singbox = profile.core == CoreType::Singbox;
    let mihomo_cfg_dir = &cfg.cfg_file.mihomo.core.config_dir;
    let mut missing: Vec<String> = Vec::new();
    for providers in groups.values() {
        for (name, url) in providers {
            let path = if is_singbox {
                singbox::proxy_provider_cache_path_in(cfg, url)
            } else {
                mihomo_cfg_dir.join(mihomo_provider_cache_rel_path(url))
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
    let groups = read_template_ppg_in(&CONFIG, core, tpl_name)?;
    let path = CONFIG.templates_dir(core).join(tpl_name);
    let file =
        std::fs::File::open(&path).with_context(|| format!("Opening template {tpl_name}"))?;

    match core {
        CoreType::Mihomo => {
            let map: serde_yml::Mapping = serde_yml::from_reader(file)?;
            let gened = mihomo::gen_template(map, &groups)?;
            let output_path = CONFIG
                .profiles_dir(CoreType::Mihomo)
                .join(format!("{profile_name}.yaml"));
            let yaml = serde_yml::to_string(&gened)?;
            crate::config::atomic_write(&output_path, yaml.as_bytes())?;
        }
        CoreType::Singbox => {
            let proxy_addr = if with_proxy {
                Some(crate::api::resolve_proxy_addr(&CONFIG, CoreType::Singbox)?)
            } else {
                None
            };
            let map: serde_json::Value = serde_json::from_reader(file)?;
            let (gened, _) = singbox::render_singbox_template_in(
                &CONFIG,
                &map,
                &groups,
                proxy_addr.as_deref(),
                true,
            )?;
            let output_path = CONFIG
                .profiles_dir(CoreType::Singbox)
                .join(format!("{profile_name}.json"));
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

/// Remove `proxy-providers` and embed their remote proxy nodes directly into `proxies`
/// and `proxy-groups` (leaving `rule-providers` and `RULE-SET` untouched).
/// Uses local provider cache when valid, otherwise downloads concurrently and caches via atomic write.
pub(crate) fn update_profile_without_pp_in(
    cfg: &Config,
    mut tpl: serde_yml::Mapping,
    proxy_addr: Option<&str>,
) -> anyhow::Result<serde_yml::Mapping> {
    let cfg_dir = &cfg.cfg_file.mihomo.core.config_dir;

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
            let fallback_path = mihomo_provider_cache_rel_path(&url);
            for candidate in [pp_path.as_str(), fallback_path.as_str()] {
                if candidate.is_empty() {
                    continue;
                }
                let dest = cfg_dir.join(candidate);
                if let Ok(buf) = std::fs::read(&dest)
                    && let Ok(yaml) = serde_yml::from_slice::<serde_yml::Mapping>(&buf)
                {
                    return (pp_name, Ok(yaml));
                }
            }
            match http::download_profile_with(cfg, &url, proxy_addr) {
                Ok(buf) => match serde_yml::from_slice::<serde_yml::Mapping>(&buf) {
                    Ok(yaml) => {
                        let cache_rel = if !pp_path.is_empty() {
                            pp_path.as_str()
                        } else {
                            fallback_path.as_str()
                        };
                        let _ = crate::config::atomic_write(&cfg_dir.join(cache_rel), &buf);
                        (pp_name, Ok(yaml))
                    }
                    Err(e) => (pp_name, Err(e.to_string())),
                },
                Err(e) => (pp_name, Err(e.to_string())),
            }
        });

        let mut pp_proxies: HashMap<String, Vec<serde_yml::Value>> = HashMap::new();
        let mut failures: Vec<String> = Vec::new();
        for (pp_name, result) in fetched {
            match result {
                Ok(mut loaded) => {
                    let loaded_proxies: Vec<serde_yml::Value> = loaded
                        .remove(PROXIES)
                        .and_then(|v| serde_yml::from_value(v).ok())
                        .unwrap_or_default();
                    pp_proxies.insert(pp_name, loaded_proxies);
                }
                Err(err) => failures.push(format!("  {pp_name}: {err}")),
            }
        }
        ensure!(
            failures.is_empty(),
            "Failed to load proxy-providers for no_pp:\n{}",
            failures.join("\n")
        );
        dedup_mihomo_proxy_names(pp_proxies)
    } else {
        HashMap::new()
    };

    if !pp_proxies.is_empty() {
        tpl = inline_proxy_providers(tpl, pp_proxies)?;
    }

    Ok(tpl)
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
        if proxies.is_empty() {
            let group_name = pg
                .__others
                .get("name")
                .and_then(serde_yml::Value::as_str)
                .unwrap_or("<unnamed>");
            bail!("Proxy group '{group_name}' has no proxies after inlining proxy-providers");
        }
        pg.proxies = Some(proxies);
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
    fn resolve_template_placeholder_expands_ppg_and_pgg() {
        let ppg = make_ppg();
        let mut pg_names = IndexMap::new();
        pg_names.insert(
            "auto".to_string(),
            vec!["auto-pvd0".to_string(), "auto-pvd1".to_string()],
        );

        for (placeholder, expected) in [
            ("${PPG.pvd}", vec!["pvd0", "pvd1"]),
            ("${PPG.pvd.pvd0}", vec!["pvd0"]),
            ("${PGG.auto}", vec!["auto-pvd0", "auto-pvd1"]),
            ("${PGG.auto.pvd0}", vec!["auto-pvd0"]),
        ] {
            let result = resolve_template_placeholder(placeholder, &pg_names, &ppg).unwrap();
            assert_eq!(result, expected, "placeholder: {placeholder}");
        }
    }

    #[test]
    fn resolve_template_placeholder_rejects_invalid_or_missing_targets() {
        let ppg = make_ppg();
        let pg_names = IndexMap::new();
        for placeholder in [
            "${XYZ.thing}",
            "${PPG.nonexistent}",
            "${PGG.nonexistent}",
            "${PPG.pvd.nonexistent}",
            "${PPG}",
        ] {
            assert!(
                resolve_template_placeholder(placeholder, &pg_names, &ppg).is_err(),
                "expected error for {placeholder}"
            );
        }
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
    fn inline_pp_rejects_empty_group_after_inlining() {
        let pp_proxies = make_pp_proxies();
        let pg_str = r#"
- name: Empty
  type: select
  use:
    - nonexistent
"#;
        let pgs = serde_yml::from_str(pg_str).unwrap();
        let tpl = make_profile_yaml(pgs, serde_yml::Value::Sequence(vec![]));

        let err = inline_proxy_providers(tpl, pp_proxies).unwrap_err();
        assert!(err.to_string().contains("Empty"));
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
    fn dedup_mihomo_proxy_names_orders_providers_deterministically() {
        let mut providers = HashMap::new();
        providers.insert(
            "z_pvd".to_owned(),
            vec![serde_yml::from_str("name: HK-01\ntype: ss").unwrap()],
        );
        providers.insert(
            "a_pvd".to_owned(),
            vec![serde_yml::from_str("name: HK-01\ntype: vmess").unwrap()],
        );
        let deduped = dedup_mihomo_proxy_names(providers);
        assert_eq!(deduped["a_pvd"][0]["name"].as_str(), Some("HK-01"));
        assert_eq!(deduped["z_pvd"][0]["name"].as_str(), Some("HK-01-z_pvd"));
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
