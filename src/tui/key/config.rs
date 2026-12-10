//! Parse, validate and resolve configuration before building runtime lookup tables.

use super::{DefaultBindings, Document, KeySequence, Scope};
use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde_yml::{Mapping, Value};
use std::collections::{HashMap, HashSet};

struct Binding<A> {
    on: KeySequence,
    action: Option<A>,
    desc: Option<String>,
}

pub(in crate::tui) struct ResolvedBinding<A> {
    pub on: KeySequence,
    // Keep explicit unbindings so input fallbacks cannot revive them.
    pub action: Option<A>,
    pub desc: String,
}

impl<A> ResolvedBinding<A> {
    pub fn map_action<B>(self, map: impl FnOnce(A) -> B) -> ResolvedBinding<B> {
        ResolvedBinding {
            on: self.on,
            action: self.action.map(map),
            desc: self.desc,
        }
    }
}

fn deserialize_required_action<'de, D, A>(
    deserializer: D,
) -> std::result::Result<Option<A>, D::Error>
where
    D: serde::Deserializer<'de>,
    A: serde::Deserialize<'de>,
{
    <Option<A> as serde::Deserialize>::deserialize(deserializer)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "A: serde::Deserialize<'de>"))]
struct Entry<A> {
    on: Value,
    #[serde(deserialize_with = "deserialize_required_action")]
    action: Option<A>,
    #[serde(default)]
    desc: Option<String>,
}

fn parse_on(value: Value) -> Result<KeySequence> {
    let keys = match value {
        Value::String(s) => vec![s],
        Value::Sequence(seq) => seq
            .into_iter()
            .map(serde_yml::from_value::<String>)
            .collect::<Result<Vec<_>, _>>()?,
        _ => bail!("`on` must be a key string or a list of key strings"),
    };
    match keys.as_slice() {
        [key] => Ok(KeySequence::Single(key.parse()?)),
        [first, second] => Ok(KeySequence::Chord([first.parse()?, second.parse()?])),
        _ => bail!("`on` must contain 1 or 2 keys; modifiers count as part of one key"),
    }
}

fn parse_entries<A: DeserializeOwned>(value: Value) -> Result<Vec<Binding<A>>> {
    match value {
        Value::Null => Ok(Vec::new()),
        Value::Sequence(entries) => entries
            .into_iter()
            .enumerate()
            .map(|(i, value)| {
                let parse = || -> Result<Binding<A>> {
                    let entry: Entry<A> = serde_yml::from_value(value)?;
                    Ok(Binding {
                        on: parse_on(entry.on)?,
                        action: entry.action,
                        desc: entry.desc,
                    })
                };
                parse().with_context(|| format!("entry #{}", i + 1))
            })
            .collect(),
        _ => bail!("expected a list of {{on, action, desc}} bindings"),
    }
}

/// Reject duplicate `on` sequences in user overrides before replacing built-in defaults.
/// Prefix conflicts and `Esc` chord rules are checked once during `Keymaps::from_bindings`.
fn validate_unique_overrides<A>(bindings: &[Binding<A>]) -> Result<()> {
    let mut seen = HashMap::new();
    for (i, binding) in bindings.iter().enumerate() {
        if let Some(previous) = seen.insert(binding.on, i) {
            bail!(
                "duplicate key binding `{}` in entries #{} and #{}",
                super::notation::format_sequence(binding.on.as_slice()),
                previous + 1,
                i + 1
            );
        }
    }
    Ok(())
}

/// Apply overrides, retaining unbound keys as fallback guards.
pub(in crate::tui) fn resolve<A>(
    defaults: DefaultBindings<A>,
    overrides: Value,
) -> Result<Vec<ResolvedBinding<A>>>
where
    A: DeserializeOwned + Document,
{
    let mut bindings = parse_entries(overrides)?;
    validate_unique_overrides(&bindings)?;

    let replaced: HashSet<_> = bindings.iter().map(|b| b.on).collect();
    bindings.extend(
        defaults
            .bindings
            .into_iter()
            .filter(|(on, _)| !replaced.contains(on))
            .map(|(on, action)| Binding {
                on,
                action: Some(action),
                desc: None,
            }),
    );

    Ok(bindings
        .into_iter()
        .map(|binding| ResolvedBinding {
            desc: binding.desc.unwrap_or_else(|| {
                binding
                    .action
                    .as_ref()
                    .map_or("", Document::get_doc)
                    .to_owned()
            }),
            on: binding.on,
            action: binding.action,
        })
        .collect())
}

/// Select core-specific overrides and resolve nested file scopes to typed scopes.
pub(in crate::tui) fn sections(mut map: Mapping, core: &str) -> Result<HashMap<Scope, Value>> {
    let mut selected = None;
    for name in ["mihomo", "sing-box"] {
        if let Some(value) = map.remove(name) {
            let Value::Mapping(value) = value else {
                bail!("`{name}` must contain keymap sections")
            };
            if name == core {
                selected = Some(value);
            }
        }
    }
    let mut common = parse_sections(map)?;
    if let Some(selected) = selected {
        // A core-specific scope replaces the common scope before defaults are merged.
        common.extend(parse_sections(selected)?);
    }
    Ok(common)
}

fn parse_sections(map: Mapping) -> Result<HashMap<Scope, Value>> {
    let mut sections = HashMap::new();
    for (name, value) in map {
        let name = name.as_str().context("scope name must be a string")?;
        let scope = match name {
            "app" => Scope::App,
            "connections" => Scope::Connections,
            "proxies" => Scope::Proxies,
            "srvctl" => Scope::Srvctl,
            "settings" => Scope::Settings,
            "logs" => Scope::Logs,
            "file" => {
                let Value::Mapping(file) = value else {
                    bail!("`file` must contain profile/template sections")
                };
                for (name, value) in file {
                    let name = name.as_str().context("file scope must be a string")?;
                    let scope = match name {
                        "profile" => Scope::Profile,
                        "template" => Scope::Template,
                        _ => bail!("unknown file scope `{name}`"),
                    };
                    sections.insert(scope, value);
                }
                continue;
            }
            _ => bail!("unknown keymap scope `{name}`"),
        };
        sections.insert(scope, value);
    }
    Ok(sections)
}
