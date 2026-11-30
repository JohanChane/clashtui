#[allow(clippy::module_inception)]
mod profile;

use super::PROFILE_JSONS_PATH;
use super::PROFILE_YAMLS_PATH;
use crate::config::{
    CoreType,
    database::{Profile, ProfileType},
};
use crate::functions::file::net_resource::NetResourceUpdate;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) fn profile_core(profile: &Profile) -> CoreType {
    if matches!(profile.dtype, ProfileType::Singbox)
        || crate::config::CONFIG.core_type() == CoreType::Singbox
    {
        CoreType::Singbox
    } else {
        CoreType::Mihomo
    }
}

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
                log::warn!("Failed to remove profile file {}: {e}", path.display());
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
    let source = Path::new(source_path);
    anyhow::ensure!(source.exists(), "Source file not found: {source_path}");
    anyhow::ensure!(source.is_file(), "Source path is not a file: {source_path}");

    if source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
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
        anyhow::bail!("Profile '{profile_name}' already exists in profiles/");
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

fn import_singbox_profile(source: &Path, profile_name: &str) -> anyhow::Result<Profile> {
    let file = std::fs::File::open(source)?;
    let content: serde_json::Value = serde_json::from_reader(file)
        .map_err(|e| anyhow::anyhow!("Invalid JSON in source file: {e}"))?;

    anyhow::ensure!(
        content.get("outbounds").is_some_and(|v| v.is_array()),
        "Not a valid sing-box JSON profile (missing 'outbounds' array)"
    );

    std::fs::create_dir_all(&*PROFILE_JSONS_PATH)?;
    let dest = PROFILE_JSONS_PATH.join(format!("{profile_name}.json"));
    if dest.exists() {
        anyhow::bail!("Profile '{profile_name}' already exists in profiles/");
    }
    std::fs::copy(source, &dest)?;

    let mut pm = pm!();
    pm.insert(profile_name, ProfileType::Singbox);
    pm.to_file()?;
    Ok(pm.get(profile_name).unwrap())
}

pub struct UpdateResult {
    pub name: String,
    pub net_updates: Vec<NetResourceUpdate>,
    pub selection: Option<anyhow::Result<SelectionOutcome>>,
}

/// Update local profile & provider files on disk without touching runtime config or reloading.
pub async fn update_profile_files(
    profile: &Profile,
    with_proxy: bool,
) -> anyhow::Result<Vec<NetResourceUpdate>> {
    if matches!(profile.dtype, ProfileType::Template { .. }) {
        return update_template_profile(profile, with_proxy).await;
    }
    if profile_core(profile) == CoreType::Singbox {
        return update_singbox_profile(profile, with_proxy).await;
    }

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

    let content: serde_yml::Mapping = serde_yml::from_reader(std::fs::File::open(&path)?)
        .map_err(|e| anyhow::anyhow!("Failed to read profile YAML: {e}"))?;
    Ok(super::template::fetch_net_resource_statuses(&content, with_proxy).await)
}

/// Update a profile (CLI path): refreshes local files and re-applies if it is currently active.
pub async fn update_profile(profile: Profile, with_proxy: bool) -> anyhow::Result<UpdateResult> {
    let net_updates = update_profile_files(&profile, with_proxy).await?;
    let name = profile.name.clone();
    let selection = if db::get_current().name == name {
        Some(select_profile(profile).await)
    } else {
        None
    };
    Ok(UpdateResult {
        name,
        net_updates,
        selection,
    })
}

async fn update_singbox_profile(
    profile: &Profile,
    with_proxy: bool,
) -> anyhow::Result<Vec<NetResourceUpdate>> {
    let path = PROFILE_JSONS_PATH.join(format!("{}.json", profile.name));

    if let ProfileType::Url(ref url) = profile.dtype {
        let mut response = crate::functions::restful::download::profile(url, with_proxy)?;
        let content: serde_json::Value = serde_json::from_reader(&mut response)
            .map_err(|e| anyhow::anyhow!("Failed to parse downloaded profile JSON: {e}"))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        serde_json::to_writer_pretty(std::fs::File::create(&path)?, &content)?;
    }

    anyhow::ensure!(
        path.exists(),
        "Profile file not found: {}. Download it first.",
        path.display()
    );

    let content: serde_json::Value = serde_json::from_reader(std::fs::File::open(&path)?)
        .map_err(|e| anyhow::anyhow!("Failed to read profile JSON: {e}"))?;
    let net_resources =
        crate::functions::file::net_resource::extract_singbox_net_resources(&content);
    let base_dir = Path::new(&crate::config::CONFIG.cfg_file.singbox.core.config_dir);
    Ok(
        crate::functions::file::template::fetch_net_resource_statuses_from_resources(
            &net_resources,
            base_dir,
            with_proxy,
        )
        .await,
    )
}

async fn update_template_profile(
    profile: &Profile,
    with_proxy: bool,
) -> anyhow::Result<Vec<NetResourceUpdate>> {
    use crate::functions::file::net_resource::{ExtractNetResources, ResourceSection};

    anyhow::ensure!(
        matches!(profile.dtype, ProfileType::Template { .. }),
        "update_template_profile called on non-Template profile"
    );

    let groups = super::template::read_profile_ppg(&profile.name).unwrap_or_default();
    let is_singbox = crate::config::CONFIG.core_type() == CoreType::Singbox;
    let mut statuses: Vec<NetResourceUpdate> = Vec::new();

    if is_singbox {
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
        let cfg_dir = PathBuf::from(&crate::config::CONFIG.cfg_file.mihomo.core.config_dir);
        let mut download_urls: Vec<(String, String)> = groups
            .values()
            .flat_map(|providers| providers.iter().map(|(n, u)| (n.clone(), u.clone())))
            .collect();

        let profile_path = PROFILE_YAMLS_PATH.join(format!("{}.yaml", profile.name));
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

    Ok(statuses)
}

#[derive(Debug, PartialEq, Eq)]
pub enum SelectionOutcome {
    Reloaded,
    Saved,
}

/// Select a profile (CLI path): validates merged config if core binary is configured, writes
/// atomically to `config_path`, updates `clashtui.db`, and reloads only if the service is running.
pub async fn select_profile(profile: Profile) -> anyhow::Result<SelectionOutcome> {
    let (core, out_path) = save_profile_selection(profile, false, &AtomicBool::new(false)).await?;
    let reloaded = crate::functions::service::reload_core_cli(core, &out_path)?;
    Ok(if reloaded {
        SelectionOutcome::Reloaded
    } else {
        SelectionOutcome::Saved
    })
}

pub(crate) fn render_mihomo_config(profile_path: &Path) -> anyhow::Result<String> {
    anyhow::ensure!(
        profile_path.exists(),
        "Profile file not found: {}. Download it first.",
        profile_path.display()
    );
    let mut content: serde_yml::Mapping =
        serde_yml::from_reader(std::fs::File::open(profile_path)?).map_err(|e| {
            anyhow::anyhow!("Failed to parse profile {}: {e}", profile_path.display())
        })?;
    if let Ok(basic) = crate::config::load_basic() {
        for (key, value) in basic {
            content.insert(key, value);
        }
    }
    content.remove("clashtui");
    serde_yml::to_string(&content)
        .map_err(|e| anyhow::anyhow!("Failed to serialize merged config: {e}"))
}

async fn prepare_mihomo_config(profile: &Profile) -> anyhow::Result<String> {
    use super::template::{fetch_net_resource_statuses, update_profile_without_pp};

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

    lprofile.merge(&crate::config::load_basic()?)?;
    if let Some(ref mut content) = lprofile.content {
        content.remove("clashtui");
    }
    serde_yml::to_string(lprofile.content.as_ref().unwrap())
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

pub(crate) fn render_singbox_config(profile_path: &Path) -> anyhow::Result<String> {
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

pub async fn save_profile_selection(
    profile: Profile,
    require_check: bool,
    cancel: &AtomicBool,
) -> anyhow::Result<(CoreType, PathBuf)> {
    let core = profile_core(&profile);
    if matches!(profile.dtype, ProfileType::Template { .. }) {
        super::template::check_template_ppg_availability(&profile)?;
    }

    let merged_content = match core {
        CoreType::Mihomo => prepare_mihomo_config(&profile).await?,
        CoreType::Singbox => render_singbox_config(&profile.local_path())?,
    };

    if cancel.load(Ordering::Acquire) {
        return Err(crate::command::CommandError::cancelled().into());
    }

    let cfg = &crate::config::CONFIG.cfg_file.section(core).core;
    if require_check || !cfg.bin_path.is_empty() {
        crate::functions::command::check_rendered_config(core, &merged_content, cancel)?;
    }

    if cancel.load(Ordering::Acquire) {
        return Err(crate::command::CommandError::cancelled().into());
    }

    let out_path = std::path::absolute(PathBuf::from(&cfg.config_path))
        .map_err(|e| anyhow::anyhow!("Failed to resolve {core} config path: {e}"))?;
    crate::config::atomic_write(&out_path, merged_content.as_bytes())?;

    db::set_current(profile)?;
    Ok((core, out_path))
}

pub(crate) fn save_profile_selection_blocking(
    profile: Profile,
    require_check: bool,
    cancel: &AtomicBool,
    handle: Option<&tokio::runtime::Handle>,
) -> anyhow::Result<(CoreType, PathBuf)> {
    match handle {
        Some(handle) => handle.block_on(save_profile_selection(profile, require_check, cancel)),
        None => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(save_profile_selection(profile, require_check, cancel)),
    }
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
    fn deep_merge_semantics() {
        let cases = [
            // scalar overwrite
            (
                r#"{"port": 7890}"#,
                r#"{"port": 20122}"#,
                r#"{"port": 20122}"#,
            ),
            // nested recursive merge preserving base-only keys
            (
                r#"{"a": {"b": {"c": 1, "d": 2}}, "dns": {}}"#,
                r#"{"a": {"b": {"c": 10, "e": 3}}, "log": {"level": "info"}}"#,
                r#"{"a": {"b": {"c": 10, "d": 2, "e": 3}}, "dns": {}, "log": {"level": "info"}}"#,
            ),
            // arrays replaced rather than concatenated
            (
                r#"{"inbounds": [{"type": "mixed"}], "a": {"b": [1, 2, 3], "c": "keep"}}"#,
                r#"{"inbounds": [{"type": "tun"}], "a": {"b": [4, 5]}}"#,
                r#"{"inbounds": [{"type": "tun"}], "a": {"b": [4, 5], "c": "keep"}}"#,
            ),
            // object <-> scalar replacement and empty base/overlay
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
    fn offline_selection_and_current_profile_update_save_both_cores() {
        const CHILD: &str = "CLASHTUI_TEST_OFFLINE_SELECTION";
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
        struct Cleanup(PathBuf);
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
        let status_cmd = if cfg!(windows) {
            serde_json::json!({"program": "cmd.exe", "args": ["/c", "echo inactive"], "interactive": false})
        } else {
            serde_json::json!({"program": "/bin/sh", "args": ["-c", "printf 'inactive\\n'"], "interactive": false})
        };
        std::fs::write(
            root.join("scripts.json"),
            serde_json::json!({"root": ".", "actions": [{"id": "status_core", "cmd": status_cmd}]})
                .to_string(),
        )
        .unwrap();

        crate::config::init(Some(root)).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            for core in CoreType::ALL {
                let (source, target, mut content, dtype) = match core {
                    CoreType::Mihomo => (
                        PROFILE_YAMLS_PATH.join("repair.yaml"),
                        PathBuf::from(&crate::config::CONFIG.cfg_file.mihomo.core.config_path),
                        serde_json::json!({"rules": ["MATCH,DIRECT"], "clashtui": {"test": true}}),
                        ProfileType::File,
                    ),
                    CoreType::Singbox => (
                        PROFILE_JSONS_PATH.join("repair.json"),
                        PathBuf::from(&crate::config::CONFIG.cfg_file.singbox.core.config_path),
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
                assert!(!target.exists());
                let result = select_profile(profile.clone()).await.unwrap();
                assert_eq!(result, SelectionOutcome::Saved);
                assert!(target.exists());
                assert_eq!(db::get_current().name, "repair");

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
                let updated = update_profile(profile.clone(), false).await.unwrap();
                assert_eq!(updated.selection.unwrap().unwrap(), SelectionOutcome::Saved);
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
                assert!(select_profile(profile).await.is_err());
                assert_eq!(std::fs::read(&target).unwrap(), before);
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn select_validates_merged_config_writes_atomically_and_reloads_only_when_active() {
        use std::io::{Read, Write};
        use std::os::unix::fs::PermissionsExt;

        const CHILD: &str = "CLASHTUI_TEST_UNIFIED_SELECT";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "functions::file::profile::tests::select_validates_merged_config_writes_atomically_and_reloads_only_when_active",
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

        let root = std::env::temp_dir().join(format!("clashtui-select-{}", fastrand::u64(..)));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());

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

        // Mock Clash HTTP API for Mihomo reload verification
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let api_log = reload_log.clone();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("PUT /configs") {
                    let mut f = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&api_log)
                        .unwrap();
                    writeln!(f, "mihomo-reloaded").unwrap();
                }
                let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n");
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
            "singbox": {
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
                        "args": ["service.sh", "status"],
                        "interactive": false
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
        std::fs::create_dir_all(root.join("mihomo")).unwrap();
        std::fs::write(
            root.join("mihomo/core_override_config.yaml"),
            format!("mixed-port: 7890\nexternal-controller: '{addr}'\n"),
        )
        .unwrap();

        crate::config::init(Some(root)).unwrap();
        std::fs::create_dir_all(&*PROFILE_YAMLS_PATH).unwrap();
        std::fs::create_dir_all(&*PROFILE_JSONS_PATH).unwrap();
        std::fs::write(
            PROFILE_YAMLS_PATH.join("good.yaml"),
            "rules:\n  - MATCH,DIRECT\nclashtui:\n  meta: true\n",
        )
        .unwrap();
        std::fs::write(
            PROFILE_YAMLS_PATH.join("bad.yaml"),
            "rules:\n  - bad-marker\n",
        )
        .unwrap();
        std::fs::write(
            PROFILE_JSONS_PATH.join("good.json"),
            serde_json::json!({
                "outbounds": [{"type": "direct", "tag": "direct"}],
                "route": {"final": "direct"},
                "clashtui": {"meta": true}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            PROFILE_JSONS_PATH.join("bad.json"),
            serde_json::json!({
                "outbounds": [{"type": "direct", "tag": "direct"}],
                "route": {"final": "bad-marker"}
            })
            .to_string(),
        )
        .unwrap();

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            for (core, dtype, target, expected_old, expected_reload) in [
                (
                    CoreType::Mihomo,
                    ProfileType::File,
                    &mihomo_target,
                    "old: true\n",
                    "mihomo-reloaded\n",
                ),
                (
                    CoreType::Singbox,
                    ProfileType::Singbox,
                    &singbox_target,
                    r#"{"old": true}"#,
                    "mihomo-reloaded\nsingbox-reloaded\n",
                ),
            ] {
                {
                    let mut data = crate::config::CONFIG.data.lock().unwrap();
                    data.core_type = core;
                    data.insert("good", dtype.clone());
                    data.insert("bad", dtype);
                    data.to_file().unwrap();
                }

                // 1. Failing binary check leaves runtime config and clashtui.db untouched.
                std::fs::write(&status_file, "active\n").unwrap();
                let err = select_profile(db::get("bad").unwrap()).await.unwrap_err();
                assert!(format!("{err:#}").contains("invalid profile content"));
                assert_eq!(std::fs::read_to_string(target).unwrap(), expected_old);
                assert_eq!(db::get_current().name, "Unknown");

                // 2. Inactive service: validates, writes atomically preserving 0o640, skips reload.
                std::fs::write(&status_file, "inactive\n").unwrap();
                let outcome = select_profile(db::get("good").unwrap()).await.unwrap();
                assert_eq!(outcome, SelectionOutcome::Saved);
                assert_eq!(db::get_current().name, "good");
                let mode = std::fs::metadata(target).unwrap().permissions().mode() & 0o777;
                assert_eq!(
                    mode, 0o640,
                    "atomic replace must preserve permissions for {core}"
                );

                // 3. Active service: validates, writes, and reloads running core.
                std::fs::write(&status_file, "active\n").unwrap();
                let outcome = select_profile(db::get("good").unwrap()).await.unwrap();
                assert_eq!(outcome, SelectionOutcome::Reloaded);
                assert_eq!(
                    std::fs::read_to_string(&reload_log).unwrap(),
                    expected_reload
                );
            }
        });
    }
}
