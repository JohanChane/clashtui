//! Resolve variables lazily for one action; only proxy_port is cached.
use super::config::ScriptConfig;
use crate::config::{CoreSection, CoreType};
use anyhow::{Context, Result, bail, ensure};
use std::path::Path;

const VARIABLES: [&str; 9] = [
    "root",
    "config_root",
    "core_type",
    "service_name",
    "core_bin",
    "core_config_dir",
    "core_config_path",
    "proxy_port",
    "path",
];

#[derive(Clone, Copy)]
pub struct ScriptEnv<'a> {
    pub core: CoreType,
    pub section: &'a CoreSection,
}

pub(super) struct ScriptContext<'a, F> {
    pub config: &'a ScriptConfig,
    pub env: ScriptEnv<'a>,
    pub path: Option<&'a Path>,
    pub proxy_port: Option<u16>,
    pub resolve_proxy_port: Option<F>,
}

impl<F: FnOnce() -> Result<u16>> ScriptContext<'_, F> {
    pub fn expand(&mut self, template: &str) -> Result<String> {
        expand(template, &mut |name| {
            let value = self
                .value(name)
                .with_context(|| format!("Failed to resolve ${{{name}}}"))?;
            ensure!(!value.is_empty(), "${{{name}}}: required value is empty");
            ensure!(!value.contains('\0'), "${{{name}}}: NUL is not allowed");
            Ok(
                if cfg!(windows)
                    && matches!(
                        name,
                        "root"
                            | "config_root"
                            | "core_bin"
                            | "core_config_dir"
                            | "core_config_path"
                            | "path"
                    )
                {
                    sanitize_windows_path(&value)
                } else {
                    value
                },
            )
        })
    }

    fn value(&mut self, name: &str) -> Result<String> {
        match name {
            "root" => return path_text(&self.config.root),
            "config_root" => return path_text(&self.config.config_root),
            "core_type" => return Ok(self.env.core.id().into()),
            "path" => {
                return path_text(&std::path::absolute(
                    self.path.context("This action has no target path")?,
                )?);
            }
            "proxy_port" => {
                if self.proxy_port.is_none() {
                    let resolve = self
                        .resolve_proxy_port
                        .take()
                        .context("proxy_port resolver unavailable")?;
                    self.proxy_port = Some(resolve()?);
                }
                return Ok(self.proxy_port.unwrap().to_string());
            }
            _ => (),
        }
        let paths = &self.env.section.core;
        let service = &self.env.section.core_service;
        let raw = match name {
            "service_name" => &service.service_name,
            "core_bin" => &paths.bin_path,
            "core_config_dir" => &paths.config_dir,
            "core_config_path" => &paths.config_path,
            _ => bail!("Unknown script variable: {name}"),
        };
        ensure!(
            !raw.is_empty(),
            "{}: missing ${{{name}}}",
            self.env.core.id()
        );
        if name == "service_name" {
            return Ok(raw.clone());
        }
        let path = Path::new(raw);
        if name == "core_bin" && !path.is_absolute() && path.components().count() == 1 {
            let search = std::env::var_os("PATH").context("PATH is missing for core_bin lookup")?;
            let mut names = vec![raw.clone()];
            #[cfg(windows)]
            if path.extension().is_none() {
                names.extend(
                    std::env::var("PATHEXT")
                        .unwrap_or_else(|_| ".EXE;.COM;.BAT;.CMD".into())
                        .split(';')
                        .map(|extension| format!("{raw}{extension}")),
                );
            }
            #[cfg(not(windows))]
            let _ = &mut names;
            for directory in std::env::split_paths(&search) {
                for name in &names {
                    let candidate = directory.join(name);
                    if candidate.is_file() {
                        return Ok(std::path::absolute(candidate)?
                            .to_str()
                            .context("Core path is not UTF-8")?
                            .to_owned());
                    }
                }
            }
            bail!("core_bin {raw:?} was not found in PATH");
        }
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.config.config_root.join(path)
        };
        Ok(std::path::absolute(path)?
            .to_str()
            .context("Core path is not UTF-8")?
            .to_owned())
    }
}

fn path_text(path: &Path) -> Result<String> {
    Ok(path.to_str().context("Path is not valid UTF-8")?.to_owned())
}

pub(crate) fn sanitize_windows_path(path: &str) -> String {
    if let Some(path) = path.strip_prefix(r"\\?\UNC\") {
        return format!("//{}", path.replace('\\', "/"));
    }
    path.strip_prefix(r"\\?\")
        .unwrap_or(path)
        .replace('\\', "/")
}

pub(super) fn validate_template(text: &str) -> Result<()> {
    expand(text, &mut |_| Ok(String::new())).map(|_| ())
}

fn expand(text: &str, lookup: &mut impl FnMut(&str) -> Result<String>) -> Result<String> {
    ensure!(!text.contains('\0'), "NUL is not allowed");
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('$') {
        output.push_str(&rest[..index]);
        rest = &rest[index..];
        if let Some(next) = rest.strip_prefix("$${") {
            output.push_str("${");
            rest = next;
        } else if let Some(next) = rest.strip_prefix("${") {
            let end = next.find('}').context("Unclosed ${variable}")?;
            let name = &next[..end];
            ensure!(VARIABLES.contains(&name), "Unknown variable ${{{name}}}");
            output.push_str(&lookup(name)?);
            rest = &next[end + 1..];
        } else {
            output.push('$');
            rest = &rest[1..];
        }
    }
    output.push_str(rest);
    Ok(output)
}

pub(crate) fn validate_host_path(path: &str) -> Result<()> {
    if cfg!(windows) {
        validate_windows_path(path)?;
    }
    Ok(())
}

fn validate_windows_path(path: &str) -> Result<()> {
    let bytes = path.as_bytes();
    let drive_relative = bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && !matches!(bytes.get(2), Some(b'/' | b'\\'));
    let rooted_without_drive = (path.starts_with('\\') && !path.starts_with("\\\\"))
        || (path.starts_with('/') && !path.starts_with("//"));
    ensure!(
        !drive_relative && !rooted_without_drive,
        "Path depends on the current Windows drive: {path}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_is_single_pass_and_literal_escape_does_not_lookup() {
        let mut queried = Vec::new();
        let text = expand("${path} $${root} ${core_type}", &mut |name| {
            queried.push(name.to_owned());
            Ok(match name {
                "path" => "中文 'quote' $(data) ${root}",
                _ => "mihomo",
            }
            .into())
        })
        .unwrap();
        assert_eq!(text, "中文 'quote' $(data) ${root} ${root} mihomo");
        assert_eq!(queried, ["path", "core_type"]);
        assert!(expand("${unknown}", &mut |_| panic!("must validate first")).is_err());
    }

    #[test]
    fn context_paths_are_lazy_and_cache_proxy_port() {
        let root = std::env::temp_dir();
        let config = super::super::config::parse(&root, r#"{"root":".","actions":[]}"#).unwrap();
        let section = CoreSection::default();
        let path = root.join("中文 'quote' ${root}");
        let calls = std::cell::Cell::new(0usize);
        let mut context = ScriptContext {
            config: &config,
            env: ScriptEnv {
                core: CoreType::Singbox,
                section: &section,
            },
            path: Some(&path),
            proxy_port: None,
            resolve_proxy_port: Some(|| {
                calls.set(calls.get() + 1);
                Ok(2080)
            }),
        };
        let expected = if cfg!(windows) {
            sanitize_windows_path(path.to_str().unwrap())
        } else {
            path.to_str().unwrap().to_owned()
        };
        assert_eq!(context.expand("${path}").unwrap(), expected);
        assert_eq!(context.expand("${core_type}").unwrap(), "singbox");
        assert!(context.proxy_port.is_none());
        assert_eq!(
            context.expand("${proxy_port}:${proxy_port}").unwrap(),
            "2080:2080"
        );
        assert_eq!(calls.get(), 1);
        context.path = None;
        assert!(context.expand("${path}").is_err());
    }

    #[test]
    fn windows_path_sanitization_and_validation() {
        assert_eq!(
            sanitize_windows_path(r"\\?\UNC\server\share\中文 file"),
            "//server/share/中文 file"
        );
        assert_eq!(sanitize_windows_path(r"\\?\C:\space name"), "C:/space name");
        for path in [r"C:relative", r"\rooted", "/rooted"] {
            assert!(validate_windows_path(path).is_err());
        }
        assert!(validate_windows_path(r"C:\absolute").is_ok());
    }
}
