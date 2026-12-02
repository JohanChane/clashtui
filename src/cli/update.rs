use anyhow::{Result, bail};

use super::Target;

pub(super) fn handle_update(ci: bool, target: Target) -> Result<()> {
    match target {
        Target::Clashtui => update_clashtui(ci),
        Target::Mihomo => update_mihomo(ci),
    }
}

fn update_clashtui(ci: bool) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let repo = "JohanChane/clashtui";
    let release = fetch_latest_release(repo, ci)?;
    let latest = release.tag_name.trim_start_matches('v');

    if latest == current {
        println!("Already up to date (v{current}).");
        return Ok(());
    }

    println!("New version available: v{latest} (current: v{current})");

    let asset = find_linux_asset(&release.assets)?;
    println!("Downloading {}...", asset.name);
    download_and_replace(&asset.browser_download_url)?;
    println!("Updated to v{latest}.");
    Ok(())
}

fn update_mihomo(ci: bool) -> Result<()> {
    let current = crate::functions::restful::control::version()
        .map_err(|e| anyhow::anyhow!("Failed to fetch core version: {e}"))?;
    let current = current.trim().trim_matches('"');

    let repo = "MetaCubeX/mihomo";
    let release = fetch_latest_release(repo, ci)?;
    let latest = release.tag_name.trim_start_matches('v');

    if latest == current.trim_start_matches('v') {
        println!("Already up to date (v{latest}).");
        return Ok(());
    }

    println!("New version available: v{latest} (current: {current})");

    let mihomo_path = {
        let path = &crate::config::CONFIG.cfg_file.mihomo.core.config_path;
        if path.is_empty() {
            std::env::current_dir()?.join("mihomo")
        } else {
            std::path::PathBuf::from(path)
                .parent()
                .unwrap_or(std::path::Path::new("."))
                .join("mihomo")
        }
    };

    let asset = find_linux_asset(&release.assets)?;
    println!("Downloading {}...", asset.name);
    download_to_path(&asset.browser_download_url, &mihomo_path)?;
    println!("Updated mihomo to v{latest}.");
    Ok(())
}

#[derive(serde::Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(serde::Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

fn fetch_latest_release(repo: &str, ci: bool) -> Result<GhRelease> {
    let url = if ci {
        format!("https://api.github.com/repos/{repo}/releases?per_page=1")
    } else {
        format!("https://api.github.com/repos/{repo}/releases/latest")
    };

    let mut releases: Vec<GhRelease> = if ci {
        minreq::get(url)
            .with_header("User-Agent", "clashtui")
            .with_timeout(10)
            .send()
            .map_err(|e| anyhow::anyhow!("Failed to fetch releases: {e}"))?
            .json()
            .map_err(|e| anyhow::anyhow!("Failed to parse releases: {e}"))?
    } else {
        vec![
            minreq::get(url)
                .with_header("User-Agent", "clashtui")
                .with_timeout(10)
                .send()
                .map_err(|e| anyhow::anyhow!("Failed to fetch latest release: {e}"))?
                .json()
                .map_err(|e| anyhow::anyhow!("Failed to parse release: {e}"))?,
        ]
    };

    if releases.is_empty() {
        bail!("No releases found");
    }
    Ok(releases.remove(0))
}

fn find_linux_asset(assets: &[GhAsset]) -> Result<&GhAsset> {
    assets
        .iter()
        .find(|a| {
            let n = a.name.to_lowercase();
            n.contains("linux") && !n.contains("musl") && !n.contains("aarch")
        })
        .or_else(|| assets.first())
        .ok_or_else(|| anyhow::anyhow!("No suitable asset found"))
}

fn download_and_replace(url: &str) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut new_path = exe.clone();
    let mut new_ext = std::ffi::OsString::from("new");
    if let Some(ext) = new_path.extension() {
        new_ext.push(".");
        new_ext.push(ext);
    }
    new_path.set_extension(new_ext);

    download_to_path(url, &new_path)?;

    self_replace::self_replace(&new_path)?;
    let _ = std::fs::remove_file(&new_path);
    Ok(())
}

fn download_to_path(url: &str, dest: &std::path::Path) -> Result<()> {
    let response = minreq::get(url)
        .with_header("User-Agent", "clashtui")
        .with_timeout(300)
        .send()
        .map_err(|e| anyhow::anyhow!("Download failed: {e}"))?;

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(dest, response.as_bytes())?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(dest)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(dest, perms)?;
    }
    Ok(())
}
