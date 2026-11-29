#[allow(clippy::module_inception)]
mod profile;

use super::PROFILE_JSONS_PATH;
use super::PROFILE_YAMLS_PATH;
use crate::config::database::{Profile, ProfileType};

pub mod db {
    use super::*;

    pub fn create(name: impl AsRef<str>, url: impl AsRef<str>) -> anyhow::Result<Profile> {
        let mut pm = pm!();
        pm.insert(&name, ProfileType::Url(url.as_ref().to_owned()));
        pm.to_file()?;
        Ok(pm.get(name).unwrap())
    }
    pub fn remove(pf: Profile) -> anyhow::Result<()> {
        for path in [
            PROFILE_JSONS_PATH.join(format!("{}.json", pf.name)),
            PROFILE_YAMLS_PATH.join(format!("{}.yaml", pf.name)),
        ] {
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("Failed to Remove profile file {}: {e}", path.display());
            }
        }
        let mut pm = pm!();
        pm.remove(pf.name);
        pm.to_file()
    }
    pub fn get(name: impl AsRef<str>) -> Option<Profile> {
        pm!().get(name)
    }
    pub fn get_all() -> Vec<Profile> {
        let pm = pm!();
        pm.all_for_core()
            .into_iter()
            .map(|k| pm.get(k).unwrap())
            .collect()
    }
    pub fn get_current() -> Profile {
        pm!().get_current().unwrap_or_default()
    }
    pub fn set_current(pf: Profile) -> anyhow::Result<()> {
        let mut pm = pm!();
        pm.set_current(pf);
        pm.to_file()
    }
    pub fn toggle_no_pp(name: impl AsRef<str>) -> anyhow::Result<bool> {
        let mut pm = pm!();
        let current = pm.get(name.as_ref()).map(|pf| pf.no_pp).unwrap_or(false);
        let new = !current;
        pm.set_no_pp(name.as_ref(), new);
        pm.to_file()?;
        Ok(new)
    }
    pub fn toggle_update_with_proxy(name: impl AsRef<str>) -> anyhow::Result<bool> {
        let mut pm = pm!();
        let current = pm
            .get(name.as_ref())
            .map(|pf| pf.update_with_proxy)
            .unwrap_or(false);
        let new = !current;
        pm.set_update_with_proxy(name.as_ref(), new);
        pm.to_file()?;
        Ok(new)
    }
}

pub fn import_profile_from_file(source_path: &str, profile_name: &str) -> anyhow::Result<Profile> {
    let source = std::path::Path::new(source_path);
    anyhow::ensure!(source.exists(), "Source file not found: {source_path}");
    anyhow::ensure!(source.is_file(), "Source path is not a file: {source_path}");

    let is_json = source
        .extension()
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false);

    if is_json {
        return import_singbox_profile(source, profile_name);
    }

    let content: serde_yml::Mapping = {
        let file = std::fs::File::open(source)?;
        serde_yml::from_reader(file)
            .map_err(|e| anyhow::anyhow!("Invalid YAML in source file: {e}"))?
    };
    anyhow::ensure!(
        content.get("proxies").is_some_and(|v| v.is_sequence())
            || content
                .get("proxy-providers")
                .is_some_and(|v| v.is_mapping()),
        "Not a valid clash YAML file"
    );

    let dest = PROFILE_YAMLS_PATH.join(format!("{profile_name}.yaml"));
    if dest.exists() {
        anyhow::bail!("Profile '{profile_name}' already exists in profile_yamls/");
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(source, &dest)?;

    let mut pm = pm!();
    pm.insert(profile_name, ProfileType::File);
    pm.to_file()?;
    Ok(pm.get(profile_name).unwrap())
}

fn import_singbox_profile(source: &std::path::Path, profile_name: &str) -> anyhow::Result<Profile> {
    let file = std::fs::File::open(source)?;
    let content: serde_json::Value = serde_json::from_reader(file)
        .map_err(|e| anyhow::anyhow!("Invalid JSON in source file: {e}"))?;

    anyhow::ensure!(
        content.get("outbounds").is_some_and(|v| v.is_array()),
        "Not a valid sing-box JSON profile (missing 'outbounds' array)"
    );

    if let Some(parent) = PROFILE_JSONS_PATH.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::create_dir_all(&*PROFILE_JSONS_PATH)?;

    let dest = PROFILE_JSONS_PATH.join(format!("{profile_name}.json"));
    if dest.exists() {
        anyhow::bail!("Profile '{profile_name}' already exists in profile_jsons/");
    }
    std::fs::copy(source, &dest)?;

    let mut pm = pm!();
    pm.insert(profile_name, ProfileType::Singbox);
    pm.to_file()?;
    Ok(pm.get(profile_name).unwrap())
}

pub struct UpdateResult {
    pub name: String,
    pub net_updates: Vec<crate::functions::file::net_resource::NetResourceUpdate>,
    pub selection: Option<anyhow::Result<SelectionOutcome>>,
}

pub async fn update_profile(profile: Profile, with_proxy: bool) -> anyhow::Result<UpdateResult> {
    update_profile_with_check(profile, with_proxy, || true).await
}

/// Updating the selected profile saves it locally; only the reload needs API permission.
pub async fn update_profile_with_check(
    profile: Profile,
    with_proxy: bool,
    allowed: impl Fn() -> bool + Send,
) -> anyhow::Result<UpdateResult> {
    use super::template::fetch_net_resource_statuses;

    let mut result = if matches!(profile.dtype, ProfileType::Template { .. }) {
        update_template_profile(profile.clone(), with_proxy).await
    } else if matches!(profile.dtype, ProfileType::Singbox)
        || crate::config::CONFIG.core_type() == crate::config::CoreType::Singbox
    {
        update_singbox_profile(profile.clone(), with_proxy).await
    } else {
        let path = PROFILE_YAMLS_PATH.join(format!("{}.yaml", profile.name));

        if let ProfileType::Url(ref url) = profile.dtype {
            let mut response = crate::functions::restful::download::profile(url, with_proxy)?;
            let content: serde_yml::Mapping = serde_yml::from_reader(&mut response)
                .map_err(|e| anyhow::anyhow!("Failed to parse downloaded profile YAML: {e}"))?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            serde_yml::to_writer(std::fs::File::create(&path)?, &content)?;
        }

        anyhow::ensure!(
            path.exists(),
            "Profile file not found: {}. Download it first.",
            path.display()
        );

        let content: serde_yml::Mapping = {
            let file = std::fs::File::open(&path)?;
            serde_yml::from_reader(file)
                .map_err(|e| anyhow::anyhow!("Failed to read profile YAML: {e}"))?
        };

        let net_updates = fetch_net_resource_statuses(&content, with_proxy).await;
        serde_yml::to_writer(std::fs::File::create(&path)?, &content)?;
        Ok(UpdateResult {
            name: profile.name.clone(),
            net_updates,
            selection: None,
        })
    };

    if let Ok(updated) = &mut result {
        let cur = db::get_current();
        if cur.name == profile.name {
            updated.selection = Some(select_with_check(profile, allowed).await);
        }
    }

    result
}

async fn update_singbox_profile(
    profile: Profile,
    with_proxy: bool,
) -> anyhow::Result<UpdateResult> {
    let path = PROFILE_JSONS_PATH.join(format!("{}.json", profile.name));

    if let ProfileType::Url(ref url) = profile.dtype {
        let mut response = crate::functions::restful::download::profile(url, with_proxy)?;
        let content: serde_json::Value = serde_json::from_reader(&mut response)
            .map_err(|e| anyhow::anyhow!("Failed to parse downloaded profile JSON: {e}"))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::File::create(&path)?;
        serde_json::to_writer_pretty(file, &content)?;
    }

    anyhow::ensure!(
        path.exists(),
        "Profile file not found: {}. Download it first.",
        path.display()
    );

    let content: serde_json::Value = {
        let file = std::fs::File::open(&path)?;
        serde_json::from_reader(file)
            .map_err(|e| anyhow::anyhow!("Failed to read profile JSON: {e}"))?
    };

    let net_resources =
        crate::functions::file::net_resource::extract_singbox_net_resources(&content);
    let base_dir = std::path::Path::new(&crate::config::CONFIG.cfg_file.singbox.core.config_dir);
    let net_updates = crate::functions::file::template::fetch_net_resource_statuses_from_resources(
        &net_resources,
        base_dir,
        with_proxy,
    )
    .await;

    Ok(UpdateResult {
        name: profile.name,
        net_updates,
        selection: None,
    })
}

async fn update_template_profile(
    profile: Profile,
    with_proxy: bool,
) -> anyhow::Result<UpdateResult> {
    use crate::functions::file::net_resource::{
        ExtractNetResources, NetResourceUpdate, ResourceSection,
    };

    let template = match &profile.dtype {
        ProfileType::Template { template } => template.clone(),
        _ => anyhow::bail!("update_template_profile called on non-Template profile"),
    };

    // Read proxy-provider URLs from the generated profile file
    let groups = super::template::read_profile_ppg(&profile.name).unwrap_or_default();

    let is_singbox = crate::config::CONFIG.core_type() == crate::config::CoreType::Singbox;
    let mut statuses: Vec<NetResourceUpdate> = Vec::new();

    if is_singbox {
        // For sing-box, download proxy-provider subscription content to proxy-providers dir
        let mut download_handles = Vec::new();
        for providers in groups.values() {
            for (name, url) in providers {
                let url = url.clone();
                let name = name.clone();
                let hash = format!("{:x}", md5::compute(url.as_bytes()));
                let path =
                    crate::config::singbox_proxy_providers_path().join(format!("{hash}.json"));
                download_handles.push(tokio::task::spawn_blocking(move || {
                    match crate::functions::restful::download::profile(&url, with_proxy) {
                        Ok(mut rdr) => {
                            let mut buf = Vec::new();
                            if let Err(e) = std::io::Read::read_to_end(&mut rdr, &mut buf) {
                                return (name, url, path, false, Some(e.to_string()));
                            }
                            if let Some(parent) = path.parent()
                                && let Err(e) = std::fs::create_dir_all(parent)
                            {
                                return (name, url, path, false, Some(e.to_string()));
                            }
                            match std::fs::write(&path, &buf) {
                                Ok(()) => (name, url, path, true, None),
                                Err(e) => (name, url, path, false, Some(e.to_string())),
                            }
                        }
                        Err(e) => {
                            if path.exists() {
                                (name, url, path, true, None)
                            } else {
                                (name, url, path, false, Some(e.to_string()))
                            }
                        }
                    }
                }));
            }
        }

        for handle in download_handles {
            let (name, url, path, ok, error) = handle.await?;
            statuses.push(NetResourceUpdate {
                name,
                url,
                path: path.display().to_string(),
                section: ResourceSection::ProxyProvider,
                ok,
                error,
            });
        }
    } else {
        let cfg_dir =
            std::path::PathBuf::from(&crate::config::CONFIG.cfg_file.mihomo.core.config_dir);
        let _tpl_name = std::path::Path::new(&template)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&template);

        // Collect URLs from both proxy-provider groups and standalone providers.
        // Standalone proxy-providers (with own `url`, no `tpl_param`) are not in
        // clashtui.proxy_provider_groups but need to be pre-downloaded as well.
        let mut download_urls: Vec<(String, String)> = Vec::new();
        for providers in groups.values() {
            for (name, url) in providers {
                download_urls.push((name.clone(), url.clone()));
            }
        }

        // Also extract standalone proxy-provider URLs from the generated profile
        let profile_path = super::PROFILE_YAMLS_PATH.join(format!("{}.yaml", profile.name));
        if let Ok(content) = std::fs::read_to_string(&profile_path)
            && let Ok(mapping) = serde_yml::from_str::<serde_yml::Mapping>(&content)
        {
            for resource in mapping.extract(&[ResourceSection::ProxyProvider]) {
                let already_in_groups = groups
                    .values()
                    .flat_map(|providers| providers.values())
                    .any(|url| url == &resource.url);
                if !already_in_groups {
                    download_urls.push((resource.name, resource.url));
                }
            }
        }

        let mut download_handles = Vec::new();
        for (name, url) in download_urls {
            let url = url.clone();
            let name = name.clone();
            let hash = format!("{:x}", md5::compute(url.as_bytes()));
            let path = cfg_dir.join(format!("proxies/{hash}"));
            download_handles.push(tokio::task::spawn_blocking(move || {
                match crate::functions::restful::download::profile(&url, with_proxy) {
                    Ok(mut rdr) => {
                        let mut buf = Vec::new();
                        if let Err(e) = std::io::Read::read_to_end(&mut rdr, &mut buf) {
                            return (name, url, path, false, Some(e.to_string()));
                        }
                        if serde_yml::from_slice::<serde_yml::Mapping>(&buf).is_err() {
                            return (
                                name,
                                url,
                                path,
                                false,
                                Some("Invalid YAML format".to_string()),
                            );
                        }
                        if let Some(parent) = path.parent()
                            && let Err(e) = std::fs::create_dir_all(parent)
                        {
                            return (name, url, path, false, Some(e.to_string()));
                        }
                        match std::fs::write(&path, &buf) {
                            Ok(()) => (name, url, path, true, None),
                            Err(e) => (name, url, path, false, Some(e.to_string())),
                        }
                    }
                    Err(e) => {
                        if path.exists()
                            && std::fs::read(&path).is_ok_and(|buf| {
                                serde_yml::from_slice::<serde_yml::Mapping>(&buf).is_ok()
                            })
                        {
                            (name, url, path, true, None)
                        } else {
                            (name, url, path, false, Some(e.to_string()))
                        }
                    }
                }
            }));
        }

        let mut all_ok = true;
        for handle in download_handles {
            let (name, url, path, ok, error) = handle.await?;
            if !ok {
                all_ok = false;
            }
            statuses.push(NetResourceUpdate {
                name,
                url,
                path: path.display().to_string(),
                section: ResourceSection::ProxyProvider,
                ok,
                error,
            });
        }

        if !all_ok {
            let failures: Vec<String> = statuses
                .iter()
                .filter(|s| !s.ok)
                .map(|s| {
                    format!(
                        "  {}: {} — {}",
                        s.name,
                        extract_domain(&s.url).unwrap_or(&s.url),
                        s.error.as_deref().unwrap_or("unknown error")
                    )
                })
                .collect();
            anyhow::bail!(
                "Failed to download proxy providers:\n{}",
                failures.join("\n")
            );
        }
    }

    Ok(UpdateResult {
        name: profile.name,
        net_updates: statuses,
        selection: None,
    })
}

pub async fn select(profile: Profile) -> anyhow::Result<()> {
    select_with_check(profile, || true).await.map(|_| ())
}

#[derive(Debug, PartialEq, Eq)]
pub enum SelectionOutcome {
    Reloaded,
    Saved,
}

/// Local configuration can be repaired offline. Recheck permission only before reload.
pub async fn select_with_check(
    profile: Profile,
    allowed: impl Fn() -> bool + Send,
) -> anyhow::Result<SelectionOutcome> {
    let is_singbox = matches!(profile.dtype, ProfileType::Singbox)
        || crate::config::CONFIG.core_type() == crate::config::CoreType::Singbox;
    let out_path = save_selection(profile).await?;
    if !allowed() {
        return Ok(SelectionOutcome::Saved);
    }
    if is_singbox {
        let reloaded = crate::functions::service::reload_singbox_cli()?;
        return Ok(if reloaded {
            SelectionOutcome::Reloaded
        } else {
            SelectionOutcome::Saved
        });
    }
    crate::functions::restful::config::reload(out_path.display().to_string())
        .map_err(|e| anyhow::anyhow!("Config saved but reload failed: {e}"))?;
    Ok(SelectionOutcome::Reloaded)
}

async fn save_selection(profile: Profile) -> anyhow::Result<std::path::PathBuf> {
    use super::template::{
        check_template_ppg_availability, fetch_net_resource_statuses, update_profile_without_pp,
    };

    if matches!(profile.dtype, ProfileType::Singbox)
        || crate::config::CONFIG.core_type() == crate::config::CoreType::Singbox
    {
        return save_singbox_selection(profile);
    }

    // For Template profiles, verify proxy-provider files exist before selection
    if matches!(profile.dtype, ProfileType::Template { .. }) {
        check_template_ppg_availability(&profile)?;
    }

    let cfg = &crate::config::CONFIG.cfg_file.mihomo.core;
    let mut lprofile = profile.clone().load_local_profile()?;
    anyhow::ensure!(
        lprofile.content.is_some(),
        "Profile {} is empty or not yet downloaded. Run update first.",
        profile.name
    );

    if profile.no_pp {
        let content = lprofile.content.take().unwrap_or_default();
        let (new_content, _) = update_profile_without_pp(content, false).await?;
        lprofile.content = Some(new_content);
    } else if let Some(ref content) = lprofile.content {
        fetch_net_resource_statuses(content, false).await;
    }

    rewrite_provider_paths(lprofile.content.as_mut());

    lprofile.merge(&crate::config::load_basic()?)?;
    // Strip clashtui metadata before writing to core config
    if let Some(ref mut content) = lprofile.content {
        content.remove("clashtui");
    }
    let out_path = std::path::absolute(std::path::PathBuf::from(&cfg.config_path))
        .map_err(|e| anyhow::anyhow!("Failed to resolve config path: {e}"))?;
    lprofile.path = out_path.clone();
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    lprofile.sync_to_disk()?;
    db::set_current(profile)?;
    Ok(out_path)
}

fn rewrite_provider_paths(_content: Option<&mut serde_yml::Mapping>) {
    // Paths are kept as-is (relative to mihomo's -d working directory).
    // Mihomo resolves relative proxy-provider/rule-provider paths against
    // its config directory, avoiding hard-coded absolute paths that break
    // when config_dir changes (e.g. switching between user/system mode).
}

fn deep_merge(base: &mut serde_json::Value, overlay: &serde_json::Value) {
    let serde_json::Value::Object(base_map) = base else {
        *base = overlay.clone();
        return;
    };
    let serde_json::Value::Object(overlay_map) = overlay else {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SingboxCheckMode {
    IfConfigured,
    Required,
}

pub(crate) fn render_singbox_config(profile_path: &std::path::Path) -> anyhow::Result<String> {
    anyhow::ensure!(
        profile_path.exists(),
        "Profile file not found: {}. Download it first.",
        profile_path.display()
    );

    let override_path = crate::config::singbox_core_override_path();
    let profile_content = std::fs::read_to_string(profile_path)
        .map_err(|e| anyhow::anyhow!("Failed to read profile {}: {e}", profile_path.display()))?;
    let mut config: serde_json::Value = serde_json::from_str(&profile_content)
        .map_err(|e| anyhow::anyhow!("Failed to parse profile {}: {e}", profile_path.display()))?;

    // Strip clashtui metadata before merging into core config
    if let Some(obj) = config.as_object_mut() {
        obj.remove("clashtui");
    }

    if override_path.exists() {
        let override_content = std::fs::read_to_string(&override_path)
            .map_err(|e| anyhow::anyhow!("Failed to read core_override_config.json: {e}"))?;
        let overlay: serde_json::Value = serde_json::from_str(&override_content)
            .map_err(|e| anyhow::anyhow!("Failed to parse core_override_config.json: {e}"))?;
        deep_merge(&mut config, &overlay);
    } else {
        log::warn!(
            "core_override_config.json not found at {}, using profile as-is",
            override_path.display()
        );
    }

    serde_json::to_string_pretty(&config)
        .map_err(|e| anyhow::anyhow!("Failed to serialize merged config: {e}"))
}

fn atomic_write_preserving_permissions(
    path: &std::path::Path,
    content: &[u8],
) -> anyhow::Result<()> {
    use anyhow::Context;
    use std::io::Write;

    let resolved;
    let target = if std::fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        resolved = std::fs::canonicalize(path)
            .with_context(|| format!("Failed to resolve {}", path.display()))?;
        resolved.as_path()
    } else {
        path
    };

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create {}", parent.display()))?;
    }

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let mut created = None;
    for _ in 0..8 {
        let candidate = target.with_file_name(format!(".{file_name}.{}.tmp", fastrand::u64(..)));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to create {}", candidate.display()));
            }
        }
    }
    let (temp, mut file) = created.ok_or_else(|| {
        anyhow::anyhow!("Failed to allocate temporary file for {}", target.display())
    })?;
    let result = (|| -> anyhow::Result<()> {
        if let Ok(metadata) = std::fs::metadata(target) {
            file.set_permissions(metadata.permissions())?;
        }
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, target)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.with_context(|| format!("Failed to write config to {}", target.display()))
}

pub(crate) fn save_singbox_selection_with_check(
    profile: Profile,
    check_mode: SingboxCheckMode,
    cancel: &std::sync::atomic::AtomicBool,
) -> anyhow::Result<std::path::PathBuf> {
    use std::sync::atomic::Ordering;

    if matches!(profile.dtype, ProfileType::Template { .. }) {
        super::template::check_template_ppg_availability(&profile)?;
    }

    let profile_path = super::PROFILE_JSONS_PATH.join(format!("{}.json", profile.name));
    anyhow::ensure!(
        profile_path.exists(),
        "Profile {} file not found: {}. Download it first.",
        profile.name,
        profile_path.display()
    );

    let merged_content = render_singbox_config(&profile_path)?;

    if cancel.load(Ordering::Acquire) {
        return Err(crate::command::CommandError::cancelled().into());
    }

    let cfg = &crate::config::CONFIG.cfg_file.singbox.core;
    match check_mode {
        SingboxCheckMode::Required => {
            crate::functions::command::check_singbox_config_content(&merged_content, cancel)?;
        }
        SingboxCheckMode::IfConfigured => {
            if !cfg.bin_path.is_empty() {
                crate::functions::command::check_singbox_config_content(&merged_content, cancel)?;
            }
        }
    }

    if cancel.load(Ordering::Acquire) {
        return Err(crate::command::CommandError::cancelled().into());
    }

    let out_path = std::path::absolute(std::path::PathBuf::from(&cfg.config_path))
        .map_err(|e| anyhow::anyhow!("Failed to resolve singbox config path: {e}"))?;
    atomic_write_preserving_permissions(&out_path, merged_content.as_bytes())?;

    db::set_current(profile)?;
    Ok(out_path)
}

fn save_singbox_selection(profile: Profile) -> anyhow::Result<std::path::PathBuf> {
    save_singbox_selection_with_check(
        profile,
        SingboxCheckMode::IfConfigured,
        &std::sync::atomic::AtomicBool::new(false),
    )
}

pub fn extract_domain(url: &str) -> Option<&str> {
    if let Some(protocol_end) = url.find("://") {
        let rest = &url[(protocol_end + 3)..];
        let rest = if let Some(at_pos) = rest.find('@') {
            if let Some(slash_pos) = rest.find('/') {
                if at_pos < slash_pos {
                    &rest[(at_pos + 1)..]
                } else {
                    rest
                }
            } else {
                &rest[(at_pos + 1)..]
            }
        } else {
            rest
        };
        return if let Some(path_start) = rest.find('/') {
            Some(&rest[..path_start])
        } else {
            Some(rest)
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_selection_and_current_profile_update_save_both_cores() {
        const CHILD: &str = "CLASHTUI_TEST_OFFLINE_SELECTION";
        // CONFIG is process-global. Isolate real file/database operations from other tests.
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "functions::file::profile::tests::offline_selection_and_current_profile_update_save_both_cores",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let root = std::env::temp_dir().join(format!("clashtui-offline-{}", fastrand::u64(..)));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        std::fs::create_dir_all(&root).unwrap();
        let config = serde_json::json!({
            "mihomo": {"core": {"config_dir": root.join("mihomo-runtime"),
                "config_path": root.join("mihomo-runtime/config.yaml")}},
            "singbox": {"core": {"config_dir": root.join("singbox-runtime"),
                "config_path": root.join("singbox-runtime/config.json")}}
        });
        std::fs::write(root.join("config.yaml"), config.to_string()).unwrap();
        crate::config::init(Some(root)).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            for core in [
                crate::config::CoreType::Mihomo,
                crate::config::CoreType::Singbox,
            ] {
                let (source, target, mut content, dtype) = match core {
                    crate::config::CoreType::Mihomo => (
                        PROFILE_YAMLS_PATH.join("repair.yaml"),
                        std::path::PathBuf::from(
                            &crate::config::CONFIG.cfg_file.mihomo.core.config_path,
                        ),
                        serde_json::json!({"rules": ["MATCH,DIRECT"], "clashtui": {"test": true}}),
                        ProfileType::File,
                    ),
                    crate::config::CoreType::Singbox => (
                        PROFILE_JSONS_PATH.join("repair.json"),
                        std::path::PathBuf::from(
                            &crate::config::CONFIG.cfg_file.singbox.core.config_path,
                        ),
                        serde_json::json!({"outbounds": [{"type": "direct", "tag": "direct"}],
                            "route": {"final": "direct"}, "clashtui": {"test": true}}),
                        ProfileType::Singbox,
                    ),
                };
                {
                    let mut data = crate::config::CONFIG.data.lock().unwrap();
                    data.core_type = core;
                    data.insert("repair", dtype);
                }
                let profile = db::get("repair").unwrap();
                std::fs::create_dir_all(source.parent().unwrap()).unwrap();
                std::fs::write(&source, content.to_string()).unwrap();
                // No API permit: missing runtime config and current selection must still be repaired.
                assert!(!target.exists());
                let result = select_with_check(profile.clone(), || {
                    assert!(target.exists());
                    assert_eq!(db::get_current().name, "repair");
                    false
                })
                .await
                .unwrap();
                assert_eq!(result, SelectionOutcome::Saved);
                let saved: serde_json::Value =
                    serde_yml::from_slice(&std::fs::read(&target).unwrap()).unwrap();
                assert!(saved.get("clashtui").is_none());
                assert!(
                    saved
                        .get(if core == crate::config::CoreType::Mihomo {
                            "external-controller"
                        } else {
                            "experimental"
                        })
                        .is_some()
                );

                if core == crate::config::CoreType::Mihomo {
                    content["rules"] = serde_json::json!(["MATCH,REJECT"]);
                } else {
                    content["outbounds"][0]["tag"] = "updated".into();
                    content["route"]["final"] = "updated".into();
                }
                std::fs::write(&source, content.to_string()).unwrap();
                let updated = update_profile_with_check(profile.clone(), false, || false)
                    .await
                    .unwrap();
                assert_eq!(updated.selection.unwrap().unwrap(), SelectionOutcome::Saved);
                let saved: serde_json::Value =
                    serde_yml::from_slice(&std::fs::read(&target).unwrap()).unwrap();
                if core == crate::config::CoreType::Mihomo {
                    assert_eq!(saved["rules"], content["rules"]);
                } else {
                    assert_eq!(saved["outbounds"], content["outbounds"]);
                    assert_eq!(saved["route"], content["route"]);
                }

                let before = std::fs::read(&target).unwrap();
                std::fs::write(&source, "{invalid").unwrap();
                assert!(select_with_check(profile, || false).await.is_err());
                assert_eq!(std::fs::read(&target).unwrap(), before);
            }
        });
    }

    fn merge(base_json: &str, overlay_json: &str) -> serde_json::Value {
        let mut base: serde_json::Value = serde_json::from_str(base_json).unwrap();
        let overlay: serde_json::Value = serde_json::from_str(overlay_json).unwrap();
        deep_merge(&mut base, &overlay);
        base
    }

    #[test]
    fn scalar_overwrite() {
        let result = merge(r#"{"port": 7890}"#, r#"{"port": 20122}"#);
        assert_eq!(result["port"], 20122);
    }

    #[test]
    fn object_recursive_merge() {
        let result = merge(
            r#"{"experimental": {"clash_api": {"external_controller": "0.0.0.0:9090"}}}"#,
            r#"{"experimental": {"clash_api": {"secret": "abc"}}}"#,
        );
        assert_eq!(
            result["experimental"]["clash_api"]["external_controller"],
            "0.0.0.0:9090"
        );
        assert_eq!(result["experimental"]["clash_api"]["secret"], "abc");
    }

    #[test]
    fn array_replaced_entirely() {
        let result = merge(
            r#"{"inbounds": [{"type": "mixed", "port": 7890}, {"type": "http", "port": 8080}]}"#,
            r#"{"inbounds": [{"type": "tun", "stack": "gvisor"}]}"#,
        );
        let inbounds = result["inbounds"].as_array().unwrap();
        assert_eq!(inbounds.len(), 1);
        assert_eq!(inbounds[0]["type"], "tun");
    }

    #[test]
    fn overlay_adds_new_top_level_key() {
        let result = merge(
            r#"{"route": {"final": "proxy"}}"#,
            r#"{"log": {"level": "debug"}}"#,
        );
        assert_eq!(result["route"]["final"], "proxy");
        assert_eq!(result["log"]["level"], "debug");
    }

    #[test]
    fn base_only_keys_preserved() {
        let result = merge(
            r#"{"route": {"rules": [], "final": "proxy"}, "dns": {}}"#,
            r#"{"log": {"level": "info"}}"#,
        );
        assert!(result["route"]["rules"].is_array());
        assert_eq!(result["route"]["final"], "proxy");
        assert!(!result["dns"].is_null()); // empty object preserved
        assert_eq!(result["log"]["level"], "info");
    }

    #[test]
    fn overlay_object_overwrites_base_scalar() {
        let result = merge(r#"{"log": "info"}"#, r#"{"log": {"level": "debug"}}"#);
        assert_eq!(result["log"]["level"], "debug");
    }

    #[test]
    fn overlay_scalar_overwrites_base_object() {
        let result = merge(
            r#"{"experimental": {"clash_api": {"port": 9090}}}"#,
            r#"{"experimental": "disabled"}"#,
        );
        assert_eq!(result["experimental"], "disabled");
    }

    #[test]
    fn empty_overlay_is_noop() {
        let result = merge(r#"{"port": 7890, "tun": {"stack": "system"}}"#, r#"{}"#);
        assert_eq!(result["port"], 7890);
        assert_eq!(result["tun"]["stack"], "system");
    }

    #[test]
    fn deep_nested_merge() {
        let result = merge(
            r#"{"a": {"b": {"c": 1, "d": 2}}}"#,
            r#"{"a": {"b": {"c": 10, "e": 3}}}"#,
        );
        assert_eq!(result["a"]["b"]["c"], 10); // overwritten
        assert_eq!(result["a"]["b"]["d"], 2); // preserved
        assert_eq!(result["a"]["b"]["e"], 3); // added
    }

    #[test]
    fn array_in_nested_object_is_replaced() {
        let result = merge(
            r#"{"a": {"b": [1, 2, 3], "c": "keep"}}"#,
            r#"{"a": {"b": [4, 5]}}"#,
        );
        let b = result["a"]["b"].as_array().unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b[0], 4);
        assert_eq!(b[1], 5);
        assert_eq!(result["a"]["c"], "keep");
    }

    #[cfg(unix)]
    #[test]
    fn singbox_select_validates_merged_config_writes_atomically_and_reloads_only_when_active() {
        use std::os::unix::fs::PermissionsExt;

        const CHILD: &str = "CLASHTUI_TEST_SINGBOX_SELECT";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "functions::file::profile::tests::singbox_select_validates_merged_config_writes_atomically_and_reloads_only_when_active",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let root = std::env::temp_dir().join(format!("clashtui-sb-select-{}", fastrand::u64(..)));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let runtime_dir = root.join("singbox-runtime");
        let bin_path = root.join("fake-sing-box.sh");
        let check_dump = root.join("checked-config.json");
        let status_file = root.join("service-status.txt");
        let reload_log = root.join("reload.log");
        let service_script = root.join("service.sh");
        std::fs::create_dir_all(&runtime_dir).unwrap();

        // Fake sing-box: checks that merged JSON has no `clashtui` field, has `experimental`,
        // and rejects any config whose `route.final == "bad"`.
        let fake_sb = format!(
            r#"#!/bin/sh
set -eu
cfg=""
while [ "$#" -gt 0 ]; do
    if [ "$1" = "-c" ]; then
        shift
        cfg="$1"
    fi
    shift
done
cp "$cfg" "{}"
if grep -q '"clashtui"' "$cfg"; then
    echo "unexpected clashtui field" >&2
    exit 1
fi
if ! grep -q '"clash_api"' "$cfg"; then
    echo "missing merged override" >&2
    exit 1
fi
if grep -q '"bad"' "$cfg"; then
    echo "invalid route target" >&2
    exit 1
fi
exit 0
"#,
            check_dump.display()
        );
        std::fs::write(&bin_path, fake_sb).unwrap();
        std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755)).unwrap();

        let fake_service = format!(
            r#"#!/bin/sh
set -eu
case "$1" in
    status) cat "{}" ;;
    reload) printf '%s\n' "reloaded" >> "{}" ;;
    *) exit 1 ;;
esac
"#,
            status_file.display(),
            reload_log.display()
        );
        std::fs::write(&service_script, fake_service).unwrap();
        std::fs::set_permissions(&service_script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let target = runtime_dir.join("config.json");
        std::fs::write(&target, r#"{"old": true}"#).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();

        let config = serde_json::json!({
            "singbox": {
                "core": {
                    "bin_path": bin_path,
                    "config_dir": runtime_dir,
                    "config_path": target,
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
                        "args": ["service.sh", "status"],
                        "interactive": false,
                        "output": "silent"
                    }
                },
                {
                    "id": "reload_core",
                    "cores": ["singbox"],
                    "cmd": {
                        "program": "/bin/sh",
                        "args": ["service.sh", "reload"],
                        "interactive": false,
                        "output": "silent"
                    }
                }
            ]
        });
        std::fs::write(root.join("scripts.json"), scripts.to_string()).unwrap();

        crate::config::init(Some(root.clone())).unwrap();
        let good_path = PROFILE_JSONS_PATH.join("good.json");
        let bad_path = PROFILE_JSONS_PATH.join("bad.json");
        std::fs::create_dir_all(good_path.parent().unwrap()).unwrap();
        std::fs::write(
            &good_path,
            serde_json::json!({
                "outbounds": [{"type": "direct", "tag": "direct"}],
                "route": {"final": "direct"},
                "clashtui": {"meta": true}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            &bad_path,
            serde_json::json!({
                "outbounds": [{"type": "direct", "tag": "direct"}],
                "route": {"final": "bad"}
            })
            .to_string(),
        )
        .unwrap();
        {
            let mut data = crate::config::CONFIG.data.lock().unwrap();
            data.core_type = crate::config::CoreType::Singbox;
            data.insert("good", ProfileType::Singbox);
            data.insert("bad", ProfileType::Singbox);
            data.to_file().unwrap();
        }

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            // 1. Failing sing-box check must leave config.json and current profile untouched.
            std::fs::write(&status_file, "active\n").unwrap();
            let err = select_with_check(db::get("bad").unwrap(), || true)
                .await
                .unwrap_err();
            assert!(format!("{err:#}").contains("invalid route target"));
            assert_eq!(
                std::fs::read_to_string(&target).unwrap(),
                r#"{"old": true}"#
            );
            assert_eq!(db::get_current().name, "Unknown");
            assert!(!reload_log.exists());

            // 2. Inactive service: validates merged config, atomically writes (preserving 0o640),
            //    and does NOT run reload_core.
            std::fs::write(&status_file, "inactive\n").unwrap();
            let outcome = select_with_check(db::get("good").unwrap(), || true)
                .await
                .unwrap();
            assert_eq!(outcome, SelectionOutcome::Saved);
            assert_eq!(db::get_current().name, "good");
            assert!(!reload_log.exists());
            let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o640, "atomic replace must preserve file permissions");
            let saved: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
            assert!(saved.get("clashtui").is_none());
            assert!(saved["experimental"]["clash_api"].is_object());
            // Ensure no temporary files remain in runtime_dir.
            let entries: Vec<_> = std::fs::read_dir(&runtime_dir)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(entries, [std::ffi::OsStr::new("config.json")]);

            // 3. Active service: validates, writes, and invokes reload_core.
            std::fs::write(&status_file, "active\n").unwrap();
            let outcome = select_with_check(db::get("good").unwrap(), || true)
                .await
                .unwrap();
            assert_eq!(outcome, SelectionOutcome::Reloaded);
            assert_eq!(std::fs::read_to_string(&reload_log).unwrap(), "reloaded\n");
        });
    }

    #[test]
    fn base_empty_with_overlay() {
        let result = merge(
            r#"{}"#,
            r#"{"inbounds": [{"type": "mixed", "port": 20122}], "log": {"level": "info"}}"#,
        );
        assert_eq!(result["inbounds"].as_array().unwrap().len(), 1);
        assert_eq!(result["log"]["level"], "info");
    }
}
