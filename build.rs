use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn git_build_info() -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let short_hash = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if short_hash.is_empty() {
        return None;
    }

    let dirty = match Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=no"])
        .output()
    {
        Ok(v) if v.status.success() && !v.stdout.is_empty() => " dirty",
        _ => "",
    };

    Some(format!("{short_hash}{dirty}"))
}

/// Fallback for `cargo install` / crates.io tarballs where `.git` is absent
/// but Cargo packaged `.cargo_vcs_info.json`.
fn cargo_vcs_build_info() -> Option<String> {
    let content = fs::read_to_string(".cargo_vcs_info.json").ok()?;
    let sha1_key = content.find("\"sha1\"")?;
    let after_colon = content[sha1_key + 6..].find(':')?;
    let rest = &content[sha1_key + 6 + after_colon + 1..];
    let first_quote = rest.find('"')?;
    let after_quote = &rest[first_quote + 1..];
    let end_quote = after_quote.find('"')?;
    let sha = after_quote[..end_quote].trim();
    if sha.len() < 7 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let short_hash = &sha[..sha.len().min(9)];
    let dirty = if content.contains("\"dirty\": true") || content.contains("\"dirty\":true") {
        " dirty"
    } else {
        ""
    };
    Some(format!("{short_hash}{dirty}"))
}

fn compute_version() -> String {
    let pkg_version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION must be set");
    let build_info = non_empty_env("CLASHTUI_BUILD_INFO")
        .or_else(git_build_info)
        .or_else(cargo_vcs_build_info);

    match build_info {
        Some(info) => format!("{pkg_version} ({info})"),
        None => pkg_version,
    }
}

/// Returns `(git_dir, common_dir)` supporting both standard `.git/` directories and worktrees.
fn resolve_git_dirs() -> Option<(PathBuf, PathBuf)> {
    let dot_git = Path::new(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git.to_path_buf()
    } else if dot_git.is_file() {
        let content = fs::read_to_string(dot_git).ok()?;
        let raw = content.trim().strip_prefix("gitdir:")?.trim();
        let path = PathBuf::from(raw);
        let resolved = if path.is_relative() {
            dot_git
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(path)
        } else {
            path
        };
        if !resolved.is_dir() {
            return None;
        }
        resolved
    } else {
        return None;
    };

    let common_dir = fs::read_to_string(git_dir.join("commondir"))
        .ok()
        .map(|rel| {
            let p = PathBuf::from(rel.trim());
            if p.is_relative() { git_dir.join(p) } else { p }
        })
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| git_dir.clone());

    Some((git_dir, common_dir))
}

fn emit_git_rerun_hints() {
    if Path::new(".cargo_vcs_info.json").is_file() {
        println!("cargo:rerun-if-changed=.cargo_vcs_info.json");
    }
    let Some((git_dir, common_dir)) = resolve_git_dirs() else {
        return;
    };

    let head_path = git_dir.join("HEAD");
    if head_path.is_file() {
        println!("cargo:rerun-if-changed={}", head_path.display());
    }
    let index_path = git_dir.join("index");
    if index_path.is_file() {
        println!("cargo:rerun-if-changed={}", index_path.display());
    }

    if let Ok(head) = fs::read_to_string(&head_path)
        && let Some(rel) = head.trim().strip_prefix("ref:")
    {
        let rel = rel.trim();
        if !rel.is_empty() {
            let ref_path = common_dir.join(rel);
            if ref_path.exists() {
                println!("cargo:rerun-if-changed={}", ref_path.display());
            }
            let packed_refs = common_dir.join("packed-refs");
            if packed_refs.exists() {
                println!("cargo:rerun-if-changed={}", packed_refs.display());
            }
        }
    }
}

fn emit_rerun_tree(dir: &Path) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            emit_rerun_tree(&path);
        } else {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    emit_rerun_tree(Path::new("src"));
    emit_rerun_tree(Path::new("contrib/default_configs"));
    emit_rerun_tree(Path::new("contrib/themes"));
    println!("cargo:rerun-if-env-changed=CLASHTUI_VERSION");
    println!("cargo:rerun-if-env-changed=CLASHTUI_BUILD_INFO");
    emit_git_rerun_hints();

    let version = non_empty_env("CLASHTUI_VERSION").unwrap_or_else(compute_version);
    println!("cargo:rustc-env=CLASHTUI_VERSION={version}");
}
