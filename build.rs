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
        Ok(v) => String::from_utf8(v.stdout)
            .expect("failed to read stdout")
            .trim_end()
            .to_string(),
        Err(err) => {
            eprintln!("`git rev-parse` err: {}", err);
            "unknown".to_string()
        }
    };

    let dirty = match Command::new("git").args(["status", "--short"]).output() {
        Ok(v) => {
            if v.stdout.is_empty() {
                String::new()
            } else {
                "-dirty".to_string()
            }
        }
        Err(e) => {
            eprintln!("`git status --short` err: {e}");
            String::new()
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
