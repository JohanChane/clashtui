pub mod net_resource;
pub mod template;

use crate::config::{
    CONFIG, Config, CoreType,
    database::{Profile, ProfileType},
};
use crate::http;
use anyhow::{Context, Result, bail, ensure};
use net_resource::{
    ExtractNetResources, NetResource, NetResourceUpdate, ResourceFormat, ResourceSection,
    ensure_net_updates_succeeded, extract_singbox_net_resources, fetch_missing_net_resources,
    fetch_net_resource_statuses_from_resources as fetch_net_resource_statuses_from_resources_with,
    mihomo_provider_cache_rel_path,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

impl Profile {
    pub fn local_path(&self) -> PathBuf {
        self.local_path_in(&CONFIG)
    }

    pub(crate) fn local_path_in(&self, cfg: &Config) -> PathBuf {
        cfg.profiles_dir(self.core)
            .join(format!("{}.{}", self.name, self.core.profile_ext()))
    }

    /// Returns the time elapsed since the profile file on disk was last modified.
    pub fn mtime_elapsed(&self) -> Option<std::time::Duration> {
        let meta = std::fs::metadata(self.local_path()).ok()?;
        if !meta.is_file() {
            return None;
        }
        std::time::SystemTime::now()
            .duration_since(meta.modified().ok()?)
            .ok()
    }
}

impl ProfileType {
    pub fn get_domain(&self) -> Option<String> {
        match self {
            ProfileType::File | ProfileType::Template { .. } => None,
            ProfileType::Url(url) => http::extract_domain(url).map(str::to_owned),
        }
    }
}

pub fn remove_profile(pf: Profile) -> Result<()> {
    let path = pf.local_path();
    if let Err(e) = std::fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("Failed to remove profile file {}: {e}", path.display());
    }
    CONFIG.remove_profile(pf.core, &pf.name)?;
    Ok(())
}

pub fn toggle_no_pp(name: &str) -> Result<bool> {
    let core = CONFIG.current_core();
    let updated = CONFIG.update_profile_flags(core, name, |data| {
        data.no_pp = !data.no_pp;
    })?;
    Ok(updated.is_some_and(|pf| pf.no_pp))
}

pub fn toggle_update_with_proxy(name: &str) -> Result<bool> {
    let core = CONFIG.current_core();
    let updated = CONFIG.update_profile_flags(core, name, |data| {
        data.update_with_proxy = !data.update_with_proxy;
    })?;
    Ok(updated.is_some_and(|pf| pf.update_with_proxy))
}

pub fn validate_no_pp_target(
    current_name: Option<&str>,
    profiles: &[Profile],
    without_proxyprovider: bool,
) -> Result<()> {
    if without_proxyprovider
        && !profiles
            .iter()
            .any(|pf| current_name == Some(pf.name.as_str()))
    {
        bail!(
            "--without-proxyprovider only applies to the active profile; select it first or toggle no_pp in TUI"
        );
    }
    Ok(())
}

fn resolve_import_name(uri: &str, name_opt: Option<&str>) -> Result<String> {
    let raw = match name_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => name.to_owned(),
        None => {
            if uri.starts_with("http://") || uri.starts_with("https://") {
                http::extract_domain(uri)
                    .unwrap_or("profile")
                    .replace(':', "_")
            } else {
                Path::new(uri)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Cannot derive profile name from '{uri}'"))?
                    .to_owned()
            }
        }
    };
    ensure!(
        !raw.contains('/') && !raw.contains('\\') && !raw.contains(".."),
        "Invalid profile name '{raw}'"
    );
    Ok(raw)
}

/// Import a profile from an HTTP(S) URL or a local file path for `core`.
///
/// Validates format (YAML for Mihomo, JSON for sing-box), writes atomically into
/// `profiles/`, and upserts the profile record in `clashtui.db`.
pub fn import_profile(
    core: CoreType,
    uri: &str,
    name_opt: Option<&str>,
    with_proxy: bool,
) -> Result<String> {
    let name = resolve_import_name(uri, name_opt)?;
    let is_url = uri.starts_with("http://") || uri.starts_with("https://");
    let dest = CONFIG
        .profiles_dir(core)
        .join(format!("{name}.{}", core.profile_ext()));

    if is_url {
        let bytes = http::download_profile(uri, with_proxy)?;
        match core {
            CoreType::Mihomo => {
                let content: serde_yml::Mapping = serde_yml::from_slice(&bytes)
                    .context("Failed to parse downloaded profile YAML")?;
                let serialized = serde_yml::to_string(&content)?;
                crate::config::atomic_write(&dest, serialized.as_bytes())?;
            }
            CoreType::Singbox => {
                let content: serde_json::Value = serde_json::from_slice(&bytes)
                    .context("Failed to parse downloaded profile JSON")?;
                let serialized = serde_json::to_string_pretty(&content)?;
                crate::config::atomic_write(&dest, serialized.as_bytes())?;
            }
        }
        CONFIG.upsert_profile(core, &name, ProfileType::Url(uri.to_owned()))?;
    } else {
        let source = Path::new(uri);
        ensure!(source.exists(), "Source file not found: {uri}");
        ensure!(source.is_file(), "Source path is not a file: {uri}");
        ensure!(
            !dest.exists(),
            "Profile '{name}' already exists in profiles/"
        );

        let bytes =
            std::fs::read(source).with_context(|| format!("Failed to read source file: {uri}"))?;
        match core {
            CoreType::Mihomo => {
                let content: serde_yml::Mapping = serde_yml::from_slice(&bytes)
                    .map_err(|e| anyhow::anyhow!("Invalid YAML in source file: {e}"))?;
                ensure!(
                    content.get("proxies").is_some_and(|v| v.is_sequence())
                        || content
                            .get("proxy-providers")
                            .is_some_and(|v| v.is_mapping()),
                    "Not a valid clash YAML file"
                );
            }
            CoreType::Singbox => {
                let content: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|e| anyhow::anyhow!("Invalid JSON in source file: {e}"))?;
                ensure!(
                    content.get("outbounds").is_some_and(|v| v.is_array()),
                    "Not a valid sing-box JSON profile (missing 'outbounds' array)"
                );
            }
        }
        crate::config::atomic_write(&dest, &bytes)?;
        CONFIG.upsert_profile(core, &name, ProfileType::File)?;
    }

    Ok(name)
}

#[derive(Debug)]
pub(crate) struct ProfileUpdateReport {
    pub resources: Vec<NetResourceUpdate>,
    pub traffic: Option<(String, TrafficInfo)>,
}

/// Update local profile & provider files on disk without touching runtime config or reloading.
pub fn update_profile_files(profile: &Profile, with_proxy: bool) -> Result<Vec<NetResourceUpdate>> {
    update_profile_files_with(&CONFIG, profile, with_proxy).map(|report| report.resources)
}

pub(crate) fn update_profile_files_with_traffic(
    profile: &Profile,
    with_proxy: bool,
) -> Result<ProfileUpdateReport> {
    update_profile_files_with(&CONFIG, profile, with_proxy)
}

fn update_profile_files_with(
    cfg: &Config,
    profile: &Profile,
    with_proxy: bool,
) -> Result<ProfileUpdateReport> {
    if matches!(profile.kind, ProfileType::Template { .. }) {
        return update_template_profile(cfg, profile, with_proxy).map(|resources| {
            ProfileUpdateReport {
                resources,
                traffic: None,
            }
        });
    }
    if profile.core == CoreType::Singbox {
        return update_singbox_profile(cfg, profile, with_proxy);
    }

    let path = profile.local_path_in(cfg);
    let mut downloaded: Option<(String, Option<(String, TrafficInfo)>)> = None;
    let content: serde_yml::Mapping = if let ProfileType::Url(ref url) = profile.kind {
        let (bytes, userinfo) = http::download_profile_with_userinfo(cfg, url, with_proxy)?;
        let parsed: serde_yml::Mapping = serde_yml::from_slice(&bytes)
            .map_err(|e| anyhow::anyhow!("Failed to parse downloaded profile YAML: {e}"))?;
        let serialized = serde_yml::to_string(&parsed)?;
        let traffic = userinfo.map(|header| (url.clone(), parse_traffic_info(&header)));
        downloaded = Some((serialized, traffic));
        parsed
    } else {
        ensure!(
            path.exists(),
            "Profile file not found: {}. Download it first.",
            path.display()
        );
        serde_yml::from_reader(std::fs::File::open(&path)?)
            .map_err(|e| anyhow::anyhow!("Failed to read profile YAML: {e}"))?
    };

    let resources = content.extract(&[
        ResourceSection::ProxyProvider,
        ResourceSection::RuleProvider,
    ]);
    let statuses = fetch_net_resource_statuses_from_resources_with(
        cfg,
        &resources,
        &cfg.cfg_file.mihomo.core.config_dir,
        with_proxy,
        true,
    );
    ensure_net_updates_succeeded(&statuses, "network resources")?;

    let mut traffic = None;
    if let Some((serialized, parsed_traffic)) = downloaded {
        crate::config::atomic_write(&path, serialized.as_bytes())?;
        traffic = parsed_traffic;
    }
    Ok(ProfileUpdateReport {
        resources: statuses,
        traffic,
    })
}

fn update_singbox_profile(
    cfg: &Config,
    profile: &Profile,
    with_proxy: bool,
) -> Result<ProfileUpdateReport> {
    let path = profile.local_path_in(cfg);
    let mut downloaded: Option<(String, Option<(String, TrafficInfo)>)> = None;
    let content: serde_json::Value = if let ProfileType::Url(ref url) = profile.kind {
        let (bytes, userinfo) = http::download_profile_with_userinfo(cfg, url, with_proxy)?;
        let parsed: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|e| anyhow::anyhow!("Failed to parse downloaded profile JSON: {e}"))?;
        let serialized = serde_json::to_string_pretty(&parsed)?;
        let traffic = userinfo.map(|header| (url.clone(), parse_traffic_info(&header)));
        downloaded = Some((serialized, traffic));
        parsed
    } else {
        ensure!(
            path.exists(),
            "Profile file not found: {}. Download it first.",
            path.display()
        );
        serde_json::from_reader(std::fs::File::open(&path)?)
            .map_err(|e| anyhow::anyhow!("Failed to read profile JSON: {e}"))?
    };

    let net_resources = extract_singbox_net_resources(&content);
    let statuses = fetch_net_resource_statuses_from_resources_with(
        cfg,
        &net_resources,
        &cfg.cfg_file.singbox.core.config_dir,
        with_proxy,
        true,
    );
    ensure_net_updates_succeeded(&statuses, "network resources")?;

    let mut traffic = None;
    if let Some((serialized, parsed_traffic)) = downloaded {
        crate::config::atomic_write(&path, serialized.as_bytes())?;
        traffic = parsed_traffic;
    }
    Ok(ProfileUpdateReport {
        resources: statuses,
        traffic,
    })
}

/// Refresh remote provider nodes for a profile generated from a template.
///
/// Both cores read the `clashtui.proxy_provider_groups` snapshot recorded inside
/// `profiles/<name>` when the template was applied (so multiple profiles created from
/// one template keep independent provider sets). Mihomo natively supports `proxy-providers`
/// and only refreshes cached provider files on disk; sing-box lacks native `proxy-providers`
/// and must re-expand `templates/<template>` to update inlined outbound node tags.
fn update_template_profile(
    cfg: &Config,
    profile: &Profile,
    with_proxy: bool,
) -> Result<Vec<NetResourceUpdate>> {
    let ProfileType::Template { ref template } = profile.kind else {
        bail!("update_template_profile called on non-Template profile");
    };

    let groups =
        template::read_profile_ppg_in(cfg, profile.core, &profile.name).unwrap_or_default();

    if profile.core == CoreType::Singbox {
        let tpl_path = cfg.templates_dir(CoreType::Singbox).join(template);
        let tpl_file = std::fs::File::open(&tpl_path).with_context(|| {
            format!(
                "Failed to open template '{}' for re-expansion",
                tpl_path.display()
            )
        })?;
        let tpl_json: serde_json::Value = serde_json::from_reader(tpl_file)
            .with_context(|| format!("Failed to parse template '{}'", tpl_path.display()))?;
        let (expanded, statuses) = template::singbox::render_singbox_template_in(
            cfg, &tpl_json, &groups, with_proxy, false,
        )?;
        let serialized = serde_json::to_string_pretty(&expanded)?;
        crate::config::atomic_write(&profile.local_path_in(cfg), serialized.as_bytes())?;
        return Ok(statuses);
    }

    let resources = collect_mihomo_profile_providers(cfg, profile, &groups);
    let statuses = fetch_net_resource_statuses_from_resources_with(
        cfg,
        &resources,
        &cfg.cfg_file.mihomo.core.config_dir,
        with_proxy,
        true,
    );
    ensure_net_updates_succeeded(&statuses, "proxy providers")?;
    Ok(statuses)
}

fn collect_mihomo_profile_providers(
    cfg: &Config,
    profile: &Profile,
    groups: &crate::config::database::ProxyProviderGroups,
) -> Vec<NetResource> {
    let mut resources: Vec<NetResource> = groups
        .values()
        .flat_map(|providers| {
            providers.iter().map(|(name, url)| NetResource {
                name: name.clone(),
                url: url.clone(),
                path: mihomo_provider_cache_rel_path(url),
                section: ResourceSection::ProxyProvider,
                format: ResourceFormat::Yaml,
            })
        })
        .collect();

    let profile_path = profile.local_path_in(cfg);
    if let Ok(content) = std::fs::read_to_string(&profile_path)
        && let Ok(mapping) = serde_yml::from_str::<serde_yml::Mapping>(&content)
    {
        for resource in mapping.extract(&[ResourceSection::ProxyProvider]) {
            if !resources.iter().any(|r| r.url == resource.url) {
                resources.push(resource);
            }
        }
    }
    resources
}

#[derive(Debug, PartialEq, Eq)]
pub enum SelectionOutcome {
    Reloaded,
    Saved,
}

/// Select a profile (CLI path): validates merged config if core binary is configured, writes
/// atomically to `config_path`, updates `clashtui.db`, and reloads only if the service is running.
pub fn select_profile(profile: Profile) -> Result<SelectionOutcome> {
    select_profile_with_override(profile, None)
}

pub fn select_profile_with_override(
    profile: Profile,
    no_pp_override: Option<bool>,
) -> Result<SelectionOutcome> {
    select_profile_with(&CONFIG, profile, no_pp_override)
}

fn select_profile_with(
    cfg: &Config,
    profile: Profile,
    no_pp_override: Option<bool>,
) -> Result<SelectionOutcome> {
    let (core, out_path) =
        save_profile_selection_with(cfg, profile, false, no_pp_override, &AtomicBool::new(false))?;
    let reloaded = crate::service::reload_core_cli(cfg, core, &out_path)?;
    Ok(if reloaded {
        SelectionOutcome::Reloaded
    } else {
        SelectionOutcome::Saved
    })
}

fn deep_merge_yaml(base: &mut serde_yml::Value, overlay: &serde_yml::Value) {
    let (serde_yml::Value::Mapping(base_map), serde_yml::Value::Mapping(overlay_map)) =
        (&mut *base, overlay)
    else {
        *base = overlay.clone();
        return;
    };
    for (key, value) in overlay_map {
        match base_map.get_mut(key) {
            Some(base_value) => deep_merge_yaml(base_value, value),
            None => {
                base_map.insert(key.clone(), value.clone());
            }
        }
    }
}

fn render_mihomo_config_with(
    cfg: &Config,
    profile: &Profile,
    fetch_missing_resources: bool,
    no_pp_override: Option<bool>,
) -> Result<String> {
    let path = profile.local_path_in(cfg);
    ensure!(
        path.is_file(),
        "Profile {} is empty or not yet downloaded. Run update first.",
        profile.name
    );
    let mut content: serde_yml::Mapping = serde_yml::from_reader(std::fs::File::open(&path)?)
        .with_context(|| format!("Failed to parse profile {}", path.display()))?;

    let no_pp = no_pp_override.unwrap_or(profile.no_pp);
    if no_pp {
        content = template::update_profile_without_pp_in(cfg, content, profile.update_with_proxy)?;
    }
    if fetch_missing_resources {
        fetch_missing_net_resources(
            cfg,
            &content,
            &cfg.cfg_file.mihomo.core.config_dir,
            profile.update_with_proxy,
        );
    }

    let override_path = cfg.core_override_path(CoreType::Mihomo);
    let mut merged = serde_yml::Value::Mapping(content);
    if override_path.exists() {
        let overlay = serde_yml::Value::Mapping(cfg.load_mihomo_override()?);
        deep_merge_yaml(&mut merged, &overlay);
    } else {
        log::warn!(
            "core_override_config.yaml not found at {}, using profile as-is",
            override_path.display()
        );
    }
    if let serde_yml::Value::Mapping(ref mut map) = merged {
        map.remove("clashtui");
    }
    serde_yml::to_string(&merged)
        .map_err(|e| anyhow::anyhow!("Failed to serialize merged config: {e}"))
}

fn deep_merge(base: &mut serde_json::Value, overlay: &serde_json::Value) {
    let (serde_json::Value::Object(base_map), serde_json::Value::Object(overlay_map)) =
        (&mut *base, overlay)
    else {
        *base = overlay.clone();
        return;
    };
    for (key, value) in overlay_map {
        match base_map.get_mut(key.as_str()) {
            Some(base_value) => deep_merge(base_value, value),
            None => {
                base_map.insert(key.clone(), value.clone());
            }
        }
    }
}

fn render_singbox_config_with(cfg: &Config, profile_path: &Path) -> Result<String> {
    ensure!(
        profile_path.exists(),
        "Profile file not found: {}. Download it first.",
        profile_path.display()
    );

    let profile_content = std::fs::read_to_string(profile_path)
        .map_err(|e| anyhow::anyhow!("Failed to read profile {}: {e}", profile_path.display()))?;
    let mut config: serde_json::Value = serde_json::from_str(&profile_content)
        .map_err(|e| anyhow::anyhow!("Failed to parse profile {}: {e}", profile_path.display()))?;

    let override_path = cfg.core_override_path(CoreType::Singbox);
    if override_path.exists() {
        let overlay = cfg.load_singbox_override()?;
        deep_merge(&mut config, &overlay);
    } else {
        log::warn!(
            "core_override_config.json not found at {}, using profile as-is",
            override_path.display()
        );
    }
    if let Some(obj) = config.as_object_mut() {
        obj.remove("clashtui");
    }

    serde_json::to_string_pretty(&config)
        .map_err(|e| anyhow::anyhow!("Failed to serialize merged config: {e}"))
}

/// Render the final merged runtime configuration for either core.
pub fn render_profile_config(profile: &Profile, fetch_missing_resources: bool) -> Result<String> {
    render_profile_config_with(&CONFIG, profile, fetch_missing_resources, None)
}

fn render_profile_config_with(
    cfg: &Config,
    profile: &Profile,
    fetch_missing_resources: bool,
    no_pp_override: Option<bool>,
) -> Result<String> {
    match profile.core {
        CoreType::Mihomo => {
            render_mihomo_config_with(cfg, profile, fetch_missing_resources, no_pp_override)
        }
        CoreType::Singbox => render_singbox_config_with(cfg, &profile.local_path_in(cfg)),
    }
}

pub fn save_profile_selection(
    profile: Profile,
    require_check: bool,
    cancel: &AtomicBool,
) -> Result<(CoreType, PathBuf)> {
    save_profile_selection_with(&CONFIG, profile, require_check, None, cancel)
}

fn save_profile_selection_with(
    cfg: &Config,
    profile: Profile,
    require_check: bool,
    no_pp_override: Option<bool>,
    cancel: &AtomicBool,
) -> Result<(CoreType, PathBuf)> {
    let core = profile.core;
    if matches!(profile.kind, ProfileType::Template { .. }) {
        template::check_template_ppg_availability_in(cfg, &profile)?;
    }

    let merged_content = render_profile_config_with(cfg, &profile, true, no_pp_override)?;

    if cancel.load(Ordering::Acquire) {
        return Err(crate::command::CommandError::cancelled().into());
    }

    let core_cfg = &cfg.cfg_file.section(core).core;
    if require_check || !core_cfg.bin_path.as_os_str().is_empty() {
        crate::core_check::check_rendered_config_with(cfg, core, &merged_content, cancel)?;
    }

    if cancel.load(Ordering::Acquire) {
        return Err(crate::command::CommandError::cancelled().into());
    }

    ensure!(
        !core_cfg.config_path.as_os_str().is_empty(),
        "Missing {core} config_path"
    );
    let out_path = core_cfg.config_path.clone();
    crate::config::atomic_write(&out_path, merged_content.as_bytes())?;

    cfg.select_profile_in_db(profile.core, &profile.name)?;
    Ok((core, out_path))
}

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
pub(crate) fn parse_traffic_info(header_value: &str) -> TrafficInfo {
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

pub(crate) fn fetch_traffic_info(url: &str, with_proxy: bool) -> Option<TrafficInfo> {
    http::fetch_subscription_userinfo(url, with_proxy)
        .ok()
        .flatten()
        .map(|header| parse_traffic_info(&header))
}

/// Collect formatted traffic lines for a profile and its proxy-provider URLs, reusing `cached`
/// entries where available and returning newly fetched `(url, TrafficInfo)` pairs for caching.
pub(crate) fn collect_profile_traffic(
    name: &str,
    cached: &std::collections::HashMap<String, TrafficInfo>,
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

    let fetched = http::parallel_map(
        urls_to_fetch,
        http::DEFAULT_CONCURRENCY,
        |(entry_name, entry_url)| {
            fetch_traffic_info(&entry_url, with_proxy).map(|info| (entry_name, entry_url, info))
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

pub(crate) fn subscription_url(kind: &ProfileType) -> Result<&str> {
    match kind {
        ProfileType::Url(url) if !url.is_empty() => Ok(url),
        _ => bail!("Selected profile has no subscription URL"),
    }
}

pub(crate) fn display_duration(t: std::time::Duration) -> String {
    use std::time::Duration;
    if t < Duration::from_secs(60) {
        "just now".to_owned()
    } else if t < Duration::from_secs(3600) {
        format!("{} mins ago", t.as_secs() / 60)
    } else if t < Duration::from_secs(3600 * 24) {
        format!("{} hours ago", t.as_secs() / 3600)
    } else {
        format!("{} days ago", t.as_secs() / (3600 * 24))
    }
}

pub(crate) fn list_profiles_with_summary() -> (Vec<String>, Vec<String>) {
    let mut composed: Vec<(String, String)> = CONFIG
        .profiles_for_core()
        .into_iter()
        .map(|pf| {
            let is_singbox = pf.core == CoreType::Singbox;
            let domain = match &pf.kind {
                ProfileType::File => "local import".to_owned(),
                ProfileType::Url(url) => http::extract_domain(url).unwrap_or("unknown").to_owned(),
                ProfileType::Template { .. } => "template".to_owned(),
            };
            let mtime = pf
                .mtime_elapsed()
                .map(display_duration)
                .unwrap_or_else(|| "Unknown".to_owned());
            let no_pp_str = if is_singbox {
                "N/A"
            } else if pf.no_pp {
                "nopp"
            } else {
                ""
            };
            let pxy_str = if pf.update_with_proxy { "proxy" } else { "" };
            (pf.name, format!("{domain}|{mtime}|{no_pp_str}|{pxy_str}"))
        })
        .collect();
    composed.sort_unstable();
    composed.into_iter().unzip()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_merge_semantics() {
        let cases = [
            (
                r#"{"port": 7890}"#,
                r#"{"port": 20122}"#,
                r#"{"port": 20122}"#,
            ),
            (
                r#"{"a": {"b": {"c": 1, "d": 2}}, "dns": {}}"#,
                r#"{"a": {"b": {"c": 10, "e": 3}}, "log": {"level": "info"}}"#,
                r#"{"a": {"b": {"c": 10, "d": 2, "e": 3}}, "dns": {}, "log": {"level": "info"}}"#,
            ),
            (
                r#"{"inbounds": [{"type": "mixed"}], "a": {"b": [1, 2, 3], "c": "keep"}}"#,
                r#"{"inbounds": [{"type": "tun"}], "a": {"b": [4, 5]}}"#,
                r#"{"inbounds": [{"type": "tun"}], "a": {"b": [4, 5], "c": "keep"}}"#,
            ),
            (
                r#"{"log": "info"}"#,
                r#"{"log": {"level": "debug"}}"#,
                r#"{"log": {"level": "debug"}}"#,
            ),
            (
                r#"{"experimental": {"port": 9090}}"#,
                r#"{"experimental": "disabled"}"#,
                r#"{"experimental": "disabled"}"#,
            ),
            (r#"{"port": 7890}"#, r#"{}"#, r#"{"port": 7890}"#),
            (r#"{}"#, r#"{"port": 20122}"#, r#"{"port": 20122}"#),
        ];
        for (base_json, overlay_json, expected_json) in cases {
            let mut base: serde_json::Value = serde_json::from_str(base_json).unwrap();
            let overlay: serde_json::Value = serde_json::from_str(overlay_json).unwrap();
            let expected: serde_json::Value = serde_json::from_str(expected_json).unwrap();
            deep_merge(&mut base, &overlay);
            assert_eq!(base, expected, "base={base_json}, overlay={overlay_json}");
        }
    }

    #[test]
    fn deep_merge_yaml_merges_nested_mappings_and_replaces_sequences() {
        let mut base: serde_yml::Value = serde_yml::from_str(
            "dns:\n  enable: true\n  nameserver:\n    - 1.1.1.1\n  ipv6: false\nmixed-port: 7890\n",
        )
        .unwrap();
        let overlay: serde_yml::Value = serde_yml::from_str(
            "dns:\n  enhanced-mode: fake-ip\n  nameserver:\n    - 223.5.5.5\nmixed-port: 7891\n",
        )
        .unwrap();
        deep_merge_yaml(&mut base, &overlay);

        assert_eq!(base["mixed-port"].as_u64(), Some(7891));
        assert_eq!(base["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(base["dns"]["ipv6"].as_bool(), Some(false));
        assert_eq!(base["dns"]["enhanced-mode"].as_str(), Some("fake-ip"));
        assert_eq!(
            base["dns"]["nameserver"]
                .as_sequence()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["223.5.5.5"]
        );
    }

    #[test]
    fn offline_selection_and_current_profile_update_save_both_cores() {
        use std::io::{Read, Write};
        use std::net::{SocketAddr, TcpListener, TcpStream};
        use std::sync::Arc;

        struct OfflineApiServer {
            addr: SocketAddr,
            stop: Arc<AtomicBool>,
            handle: Option<std::thread::JoinHandle<()>>,
        }

        impl OfflineApiServer {
            fn start() -> Self {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let addr = listener.local_addr().unwrap();
                let stop = Arc::new(AtomicBool::new(false));
                let thread_stop = stop.clone();
                let handle = std::thread::spawn(move || {
                    for mut stream in listener.incoming().flatten() {
                        if thread_stop.load(Ordering::Acquire) {
                            break;
                        }
                        let mut buf = [0u8; 512];
                        let _ = stream.read(&mut buf);
                        let _ = stream.write_all(
                            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        let _ = stream.flush();
                    }
                });
                Self {
                    addr,
                    stop,
                    handle: Some(handle),
                }
            }
        }

        impl Drop for OfflineApiServer {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::Release);
                let _ = TcpStream::connect(self.addr);
                if let Some(handle) = self.handle.take() {
                    let _ = handle.join();
                }
            }
        }

        let offline_api = OfflineApiServer::start();
        let root = crate::test_support::TempDir::new("clashtui-offline");
        let config = serde_json::json!({
            "mihomo": {"core": {"config_dir": root.join("mihomo-runtime"),
                "config_path": root.join("mihomo-runtime/config.yaml")}},
            "sing-box": {"core": {"config_dir": root.join("singbox-runtime"),
                "config_path": root.join("singbox-runtime/config.json")}}
        });
        std::fs::write(root.join("config.yaml"), config.to_string()).unwrap();
        let status_cmd = if cfg!(windows) {
            serde_json::json!({"program": "cmd.exe", "args": ["/c", "echo inactive"]})
        } else {
            serde_json::json!({"program": "/bin/sh", "args": ["-c", "printf 'inactive\\n'"]})
        };
        std::fs::write(
            root.join("scripts.json"),
            serde_json::json!({"root": ".", "actions": [{"id": "status_core", "cmd": status_cmd}]})
                .to_string(),
        )
        .unwrap();

        // Point default override controllers at the isolated offline endpoint so a live
        // Mihomo/sing-box daemon on the host's 127.0.0.1:9090 is never probed or reloaded.
        Config::load_for_test(root.path().to_path_buf()).unwrap();
        for rel in [
            "mihomo/core_override_config.yaml",
            "sing-box/core_override_config.json",
        ] {
            let path = root.join(rel);
            let raw = std::fs::read_to_string(&path).unwrap();
            assert!(
                raw.contains("127.0.0.1:9090"),
                "{rel} missing default controller"
            );
            std::fs::write(
                &path,
                raw.replace("127.0.0.1:9090", &offline_api.addr.to_string()),
            )
            .unwrap();
        }

        let cfg = Config::load_for_test(root.path().to_path_buf()).unwrap();
        let expected_controller = format!("http://{}", offline_api.addr);
        assert_eq!(cfg.controller(CoreType::Mihomo), expected_controller);
        assert_eq!(cfg.controller(CoreType::Singbox), expected_controller);
        for core in CoreType::ALL {
            let (source, target, mut content) = match core {
                CoreType::Mihomo => (
                    cfg.profiles_dir(CoreType::Mihomo).join("repair.yaml"),
                    cfg.cfg_file.mihomo.core.config_path.clone(),
                    serde_json::json!({"rules": ["MATCH,DIRECT"], "clashtui": {"test": true}}),
                ),
                CoreType::Singbox => (
                    cfg.profiles_dir(CoreType::Singbox).join("repair.json"),
                    cfg.cfg_file.singbox.core.config_path.clone(),
                    serde_json::json!({"outbounds": [{"type": "direct", "tag": "direct"}],
                        "route": {"final": "direct"}, "clashtui": {"test": true}}),
                ),
            };
            let profile = cfg
                .upsert_profile(core, "repair", ProfileType::File)
                .unwrap();
            std::fs::create_dir_all(source.parent().unwrap()).unwrap();
            std::fs::write(&source, content.to_string()).unwrap();
            assert!(!target.exists());
            let result = select_profile_with(&cfg, profile.clone(), None).unwrap();
            assert_eq!(result, SelectionOutcome::Saved);
            assert!(target.exists());
            assert_eq!(cfg.current_profile_name(core).as_deref(), Some("repair"));

            let saved: serde_json::Value =
                serde_yml::from_slice(&std::fs::read(&target).unwrap()).unwrap();
            assert!(saved.get("clashtui").is_none());
            assert!(
                saved
                    .get(if core == CoreType::Mihomo {
                        "external-controller"
                    } else {
                        "experimental"
                    })
                    .is_some()
            );

            if core == CoreType::Mihomo {
                content["rules"] = serde_json::json!(["MATCH,REJECT"]);
            } else {
                content["outbounds"][0]["tag"] = "updated".into();
                content["route"]["final"] = "updated".into();
            }
            std::fs::write(&source, content.to_string()).unwrap();
            update_profile_files_with(&cfg, &profile, false).unwrap();
            let outcome = select_profile_with(&cfg, profile.clone(), None).unwrap();
            assert_eq!(outcome, SelectionOutcome::Saved);
            let saved: serde_json::Value =
                serde_yml::from_slice(&std::fs::read(&target).unwrap()).unwrap();
            if core == CoreType::Mihomo {
                assert_eq!(saved["rules"], content["rules"]);
            } else {
                assert_eq!(saved["outbounds"], content["outbounds"]);
                assert_eq!(saved["route"], content["route"]);
            }

            let before = std::fs::read(&target).unwrap();
            std::fs::write(&source, "{invalid").unwrap();
            assert!(select_profile_with(&cfg, profile, None).is_err());
            assert_eq!(std::fs::read(&target).unwrap(), before);
        }
    }

    #[test]
    fn empty_singbox_override_renders_cleanly_and_strips_clashtui_metadata() {
        let root = crate::test_support::TempDir::new("clashtui-empty-sb-ovr");
        std::fs::create_dir_all(root.join("sing-box")).unwrap();
        std::fs::write(root.join("sing-box/core_override_config.json"), "  \n").unwrap();
        let cfg = Config::load_for_test(root.path().to_path_buf()).unwrap();
        let profile = cfg
            .upsert_profile(CoreType::Singbox, "plain", ProfileType::File)
            .unwrap();
        std::fs::write(
            profile.local_path_in(&cfg),
            r#"{"outbounds":[{"type":"direct","tag":"direct"}],"clashtui":{"meta":true}}"#,
        )
        .unwrap();
        let rendered = render_profile_config_with(&cfg, &profile, false, None).unwrap();
        let val: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        assert!(val.get("clashtui").is_none());
        assert_eq!(val["outbounds"][0]["tag"], "direct");
    }

    #[test]
    fn http_404_update_does_not_overwrite_existing_profile_file() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let root = crate::test_support::TempDir::new("clashtui-404");
        let cfg = Config::load_for_test(root.path().to_path_buf()).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/sub.yaml", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 14\r\nConnection: close\r\n\r\nerror: expired",
            );
            let _ = stream.flush();
        });

        let profile = cfg
            .upsert_profile(CoreType::Mihomo, "sub", ProfileType::Url(url))
            .unwrap();
        let local = profile.local_path_in(&cfg);
        let original = "proxies:\n  - name: good\n";
        std::fs::write(&local, original).unwrap();

        let err = update_profile_files_with(&cfg, &profile, false).unwrap_err();
        assert!(err.to_string().contains("HTTP 404"));
        assert_eq!(std::fs::read_to_string(&local).unwrap(), original);

        server.join().unwrap();
    }

    #[test]
    fn provider_update_warns_on_valid_cache_fallback_and_aborts_without_cache() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let root = crate::test_support::TempDir::new("clashtui-cache-fallback");
        let runtime_dir = root.join("mihomo-runtime");
        std::fs::create_dir_all(&runtime_dir).unwrap();
        std::fs::write(
            root.join("config.yaml"),
            serde_json::json!({
                "mihomo": {"core": {"config_dir": runtime_dir, "config_path": runtime_dir.join("config.yaml")}}
            })
            .to_string(),
        )
        .unwrap();
        let cfg = Config::load_for_test(root.path().to_path_buf()).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let provider_url = format!("http://{}/pvd.yaml", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 11\r\nConnection: close\r\n\r\nupstr error",
                );
                let _ = stream.flush();
            }
        });

        let profile = cfg
            .upsert_profile(CoreType::Mihomo, "pvd-test", ProfileType::File)
            .unwrap();
        std::fs::write(
            profile.local_path_in(&cfg),
            format!(
                "proxy-providers:\n  p1:\n    type: http\n    url: '{provider_url}'\n    path: ./proxies/p1.yaml\n"
            ),
        )
        .unwrap();

        // 1. Without a cached file on disk, update fails fast.
        let err = update_profile_files_with(&cfg, &profile, false)
            .expect_err("uncached failure must abort");
        assert!(err.to_string().contains("HTTP 502"), "{err}");

        // 2. With a valid cached file on disk, update succeeds with `used_cache` warning.
        let cache_file = runtime_dir.join("proxies/p1.yaml");
        std::fs::create_dir_all(cache_file.parent().unwrap()).unwrap();
        std::fs::write(&cache_file, "proxies:\n  - name: cached-node\n").unwrap();

        let report = update_profile_files_with(&cfg, &profile, false).unwrap();
        assert_eq!(report.resources.len(), 1);
        assert!(report.resources[0].ok);
        assert!(report.resources[0].used_cache);
        let formatted = net_resource::format_net_updates(&report.resources);
        assert!(
            formatted.contains("WARN (using cached copy)"),
            "{formatted}"
        );

        server.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn select_validates_merged_config_writes_atomically_and_reloads_only_when_active() {
        use std::io::{Read, Write};
        use std::os::unix::fs::PermissionsExt;

        let root = crate::test_support::TempDir::new("clashtui-select");

        let mihomo_runtime = root.join("mihomo-runtime");
        let singbox_runtime = root.join("singbox-runtime");
        std::fs::create_dir_all(&mihomo_runtime).unwrap();
        std::fs::create_dir_all(&singbox_runtime).unwrap();

        let fake_checker = root.join("fake-core.sh");
        let status_file = root.join("service-status.txt");
        let reload_log = root.join("reload.log");
        let service_script = root.join("service.sh");

        let checker_script = r#"#!/bin/sh
set -eu
cfg=""
while [ "$#" -gt 0 ]; do
    if [ "$1" = "-c" ] || [ "$1" = "-f" ]; then
        shift
        cfg="$1"
    fi
    shift
done
if grep -q 'clashtui' "$cfg"; then
    echo "unexpected clashtui field" >&2
    exit 1
fi
if grep -q 'bad-marker' "$cfg"; then
    echo "invalid profile content" >&2
    exit 1
fi
exit 0
"#;
        std::fs::write(&fake_checker, checker_script).unwrap();
        std::fs::set_permissions(&fake_checker, std::fs::Permissions::from_mode(0o755)).unwrap();

        let fake_service = format!(
            r#"#!/bin/sh
set -eu
case "$1" in
    status) cat "{}" ;;
    reload) printf '%s\n' "singbox-reloaded" >> "{}" ;;
    *) exit 1 ;;
esac
"#,
            status_file.display(),
            reload_log.display()
        );
        std::fs::write(&service_script, fake_service).unwrap();
        std::fs::set_permissions(&service_script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mihomo_target = mihomo_runtime.join("config.yaml");
        let singbox_target = singbox_runtime.join("config.json");
        std::fs::write(&mihomo_target, "old: true\n").unwrap();
        std::fs::write(&singbox_target, r#"{"old": true}"#).unwrap();
        std::fs::set_permissions(&mihomo_target, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::fs::set_permissions(&singbox_target, std::fs::Permissions::from_mode(0o640)).unwrap();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let api_log = reload_log.clone();
        let api_status = status_file.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let active = std::fs::read_to_string(&api_status)
                    .map(|s| s.trim() == "active")
                    .unwrap_or(false);
                if req.starts_with("GET /version") {
                    let response: &[u8] = if active {
                        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 21\r\nConnection: close\r\n\r\n{\"version\":\"v1.18.0\"}"
                    } else {
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    };
                    let _ = stream.write_all(response);
                } else if req.starts_with("PUT /configs") {
                    let mut f = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&api_log)
                        .unwrap();
                    writeln!(f, "mihomo-reloaded").unwrap();
                    let _ = stream.write_all(
                        b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            }
        });

        let config = serde_json::json!({
            "mihomo": {
                "core": {
                    "bin_path": fake_checker,
                    "config_dir": mihomo_runtime,
                    "config_path": mihomo_target,
                },
                "core_service": { "service_name": "clashtui_mihomo" }
            },
            "sing-box": {
                "core": {
                    "bin_path": fake_checker,
                    "config_dir": singbox_runtime,
                    "config_path": singbox_target,
                },
                "core_service": { "service_name": "clashtui_singbox" }
            }
        });
        std::fs::write(root.join("config.yaml"), config.to_string()).unwrap();
        let scripts = serde_json::json!({
            "root": ".",
            "actions": [
                {
                    "id": "status_core",
                    "cmd": {
                        "program": "/bin/sh",
                        "args": ["service.sh", "status"]
                    }
                },
                {
                    "id": "reload_core",
                    "cores": ["sing-box"],
                    "cmd": {
                        "program": "/bin/sh",
                        "args": ["service.sh", "reload"],
                        "output": "silent"
                    }
                }
            ]
        });
        std::fs::write(root.join("scripts.json"), scripts.to_string()).unwrap();
        std::fs::create_dir_all(root.join("mihomo")).unwrap();
        std::fs::write(
            root.join("mihomo/core_override_config.yaml"),
            format!("mixed-port: 7890\nexternal-controller: '{addr}'\n"),
        )
        .unwrap();

        let cfg = Config::load_for_test(root.path().to_path_buf()).unwrap();
        let mihomo_profiles = cfg.profiles_dir(CoreType::Mihomo);
        let singbox_profiles = cfg.profiles_dir(CoreType::Singbox);
        std::fs::create_dir_all(&mihomo_profiles).unwrap();
        std::fs::create_dir_all(&singbox_profiles).unwrap();
        std::fs::write(
            mihomo_profiles.join("good.yaml"),
            "rules:\n  - MATCH,DIRECT\nclashtui:\n  meta: true\n",
        )
        .unwrap();
        std::fs::write(mihomo_profiles.join("bad.yaml"), "rules:\n  - bad-marker\n").unwrap();
        std::fs::write(
            singbox_profiles.join("good.json"),
            serde_json::json!({
                "outbounds": [{"type": "direct", "tag": "direct"}],
                "route": {"final": "direct"},
                "clashtui": {"meta": true}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            singbox_profiles.join("bad.json"),
            serde_json::json!({
                "outbounds": [{"type": "direct", "tag": "direct"}],
                "route": {"final": "bad-marker"}
            })
            .to_string(),
        )
        .unwrap();

        for (core, target, expected_old, expected_reload) in [
            (
                CoreType::Mihomo,
                &mihomo_target,
                "old: true\n",
                "mihomo-reloaded\n",
            ),
            (
                CoreType::Singbox,
                &singbox_target,
                r#"{"old": true}"#,
                "mihomo-reloaded\nsingbox-reloaded\n",
            ),
        ] {
            let good = cfg.upsert_profile(core, "good", ProfileType::File).unwrap();
            let bad = cfg.upsert_profile(core, "bad", ProfileType::File).unwrap();

            // 1. Failing binary check leaves runtime config and clashtui.db untouched.
            std::fs::write(&status_file, "active\n").unwrap();
            let err = select_profile_with(&cfg, bad, None).unwrap_err();
            assert!(format!("{err:#}").contains("invalid profile content"));
            assert_eq!(std::fs::read_to_string(target).unwrap(), expected_old);
            assert_eq!(cfg.current_profile_name(core), None);

            // 2. Inactive service: validates, writes atomically preserving 0o640, skips reload.
            std::fs::write(&status_file, "inactive\n").unwrap();
            let outcome = select_profile_with(&cfg, good.clone(), None).unwrap();
            assert_eq!(outcome, SelectionOutcome::Saved);
            assert_eq!(cfg.current_profile_name(core).as_deref(), Some("good"));
            let mode = std::fs::metadata(target).unwrap().permissions().mode() & 0o777;
            assert_eq!(
                mode, 0o640,
                "atomic replace must preserve permissions for {core}"
            );

            // 3. Active service: validates, writes, and reloads running core.
            std::fs::write(&status_file, "active\n").unwrap();
            let outcome = select_profile_with(&cfg, good, None).unwrap();
            assert_eq!(outcome, SelectionOutcome::Reloaded);
            assert_eq!(
                std::fs::read_to_string(&reload_log).unwrap(),
                expected_reload
            );
        }
    }

    #[test]
    fn inactive_profile_rejects_no_pp_override() {
        let root = crate::test_support::TempDir::new("clashtui-nopp-inactive");
        let cfg = Config::load_for_test(root.path().to_path_buf()).unwrap();
        let profile = cfg
            .upsert_profile(CoreType::Mihomo, "inactive", ProfileType::File)
            .unwrap();
        let err = validate_no_pp_target(None, &[profile], true).unwrap_err();
        assert!(
            err.to_string()
                .contains("--without-proxyprovider only applies to the active profile")
        );
    }

    #[test]
    fn subscription_copy_preserves_url_and_rejects_profiles_without_one() {
        let url = "https://example.test/订阅?token=a%2Fb&next=$literal#fragment";
        assert_eq!(
            subscription_url(&ProfileType::Url(url.into())).unwrap(),
            url
        );
        for kind in [
            ProfileType::File,
            ProfileType::Template {
                template: "test.yaml".into(),
            },
            ProfileType::Url(String::new()),
        ] {
            assert!(
                subscription_url(&kind)
                    .unwrap_err()
                    .to_string()
                    .contains("no subscription URL")
            );
        }
    }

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

    #[test]
    fn display_duration_formats_past_elapsed_times() {
        use std::time::Duration;
        assert_eq!(display_duration(Duration::ZERO), "just now");
        assert_eq!(display_duration(Duration::from_secs(59)), "just now");
        assert_eq!(display_duration(Duration::from_secs(60)), "1 mins ago");
        assert_eq!(display_duration(Duration::from_secs(3599)), "59 mins ago");
        assert_eq!(display_duration(Duration::from_secs(3600)), "1 hours ago");
        assert_eq!(display_duration(Duration::from_secs(86399)), "23 hours ago");
        assert_eq!(display_duration(Duration::from_secs(86400)), "1 days ago");
        assert_eq!(
            display_duration(Duration::from_secs(86400 * 5)),
            "5 days ago"
        );
    }
}
