use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn get_version() -> String {
    let cargo_pkg_version = env::var("CARGO_PKG_VERSION").unwrap();

    let git_short_hash = match Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
    {
        Ok(v) if v.status.success() => {
            let s = String::from_utf8_lossy(&v.stdout).trim().to_string();
            if s.is_empty() {
                "unknown".to_string()
            } else {
                s
            }
        }
        Ok(v) => {
            eprintln!("`git rev-parse` failed with status: {}", v.status);
            "unknown".to_string()
        }
        Err(err) => {
            eprintln!("`git rev-parse` err: {err}");
            "unknown".to_string()
        }
    };

    let dirty = match Command::new("git").args(["status", "--short"]).output() {
        Ok(v) if v.status.success() && !v.stdout.is_empty() => "-dirty",
        Ok(_) => "",
        Err(e) => {
            eprintln!("`git status --short` err: {e}");
            ""
        }
    };

    format!("{cargo_pkg_version}-{git_short_hash}{dirty}")
}

fn resolve_git_dir() -> Option<PathBuf> {
    let dot_git = Path::new(".git");
    if dot_git.is_dir() {
        return Some(dot_git.to_path_buf());
    }
    if dot_git.is_file()
        && let Ok(content) = fs::read_to_string(dot_git)
        && let Some(gitdir) = content.trim().strip_prefix("gitdir:")
    {
        let path = PathBuf::from(gitdir.trim());
        if path.is_dir() {
            return Some(path);
        }
    }
    None
}

fn emit_git_rerun_hints() {
    let Some(git_dir) = resolve_git_dir() else {
        return;
    };
    let head_path = git_dir.join("HEAD");
    if !head_path.is_file() {
        return;
    }
    println!("cargo:rerun-if-changed={}", head_path.display());

    if let Ok(head) = fs::read_to_string(&head_path)
        && let Some(rel) = head.trim().strip_prefix("ref:")
    {
        let rel = rel.trim();
        if !rel.is_empty() {
            let ref_path = git_dir.join(rel);
            if ref_path.exists() {
                println!("cargo:rerun-if-changed={}", ref_path.display());
            }
            let packed_refs = git_dir.join("packed-refs");
            if packed_refs.exists() {
                println!("cargo:rerun-if-changed={}", packed_refs.display());
            }
        }
    }
}

fn main() {
    emit_git_rerun_hints();
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CLASHTUI_VERSION").is_err() {
        println!("cargo:rustc-env=CLASHTUI_VERSION={}", get_version());
    }
}
