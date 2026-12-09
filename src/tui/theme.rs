use anyhow::Context;
use ratatui::style::{Color, Modifier, Style};
use std::sync::OnceLock;

// ---- Deserialization types ----

#[derive(serde::Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct StyleDef {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    #[serde(default)]
    pub bold: bool,
}

impl From<StyleDef> for Style {
    fn from(def: StyleDef) -> Self {
        let mut s = Style::new();
        if let Some(fg) = def.fg {
            s = s.fg(fg);
        }
        if let Some(bg) = def.bg {
            s = s.bg(bg);
        }
        if def.bold {
            s = s.add_modifier(Modifier::BOLD);
        }
        s
    }
}

#[derive(serde::Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SectionPaletteDef {
    pub border: Option<StyleDef>,
    pub highlight: Option<StyleDef>,
    pub text: Option<StyleDef>,
    pub muted: Option<StyleDef>,
    pub node_link: Option<StyleDef>,
    pub node_file: Option<StyleDef>,
    pub node_tcp: Option<StyleDef>,
    pub node_udp: Option<StyleDef>,
}

#[derive(serde::Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TabbarDef {
    pub text: Option<StyleDef>,
    pub highlight: Option<StyleDef>,
}

#[derive(serde::Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct PopupDef {
    pub border: Option<StyleDef>,
    pub text: Option<StyleDef>,
}

#[derive(serde::Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ThemeFile {
    pub tabbar: TabbarDef,
    pub popup: PopupDef,
    pub finder: SectionPaletteDef,
    pub default: SectionPaletteDef,
    pub status: Option<SectionPaletteDef>,
    pub file: Option<SectionPaletteDef>,
    pub proxies: Option<SectionPaletteDef>,
    pub connections: Option<SectionPaletteDef>,
    pub logs: Option<SectionPaletteDef>,
    pub settings: Option<SectionPaletteDef>,
    pub srvctl: Option<SectionPaletteDef>,
}

// ---- Resolved runtime types ----

fn resolve_style(
    primary: &Option<StyleDef>,
    secondary: &Option<StyleDef>,
    builtin: &Option<StyleDef>,
) -> Style {
    primary
        .as_ref()
        .or(secondary.as_ref())
        .or(builtin.as_ref())
        .cloned()
        .map(Style::from)
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ComputedSectionTheme {
    pub border: Style,
    pub highlight: Style,
    pub text: Style,
    pub muted: Style,
    pub node_link: Style,
    pub node_file: Style,
    pub node_tcp: Style,
    pub node_udp: Style,
}

impl ComputedSectionTheme {
    fn resolve(
        palette: Option<&SectionPaletteDef>,
        default: &SectionPaletteDef,
        builtin: &SectionPaletteDef,
    ) -> Self {
        let empty = SectionPaletteDef::default();
        let palette = palette.unwrap_or(&empty);
        Self {
            border: resolve_style(&palette.border, &default.border, &builtin.border),
            highlight: resolve_style(&palette.highlight, &default.highlight, &builtin.highlight),
            text: resolve_style(&palette.text, &default.text, &builtin.text),
            muted: resolve_style(&palette.muted, &default.muted, &builtin.muted),
            node_link: resolve_style(&palette.node_link, &default.node_link, &builtin.node_link),
            node_file: resolve_style(&palette.node_file, &default.node_file, &builtin.node_file),
            node_tcp: resolve_style(&palette.node_tcp, &default.node_tcp, &builtin.node_tcp),
            node_udp: resolve_style(&palette.node_udp, &default.node_udp, &builtin.node_udp),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Tabbar {
    pub text: Style,
    pub highlight: Style,
}

impl Tabbar {
    fn default_builtin() -> Self {
        Self {
            text: Style::new().fg(Color::Rgb(0, 153, 153)),
            highlight: Style::new().fg(Color::Rgb(46, 204, 113)),
        }
    }

    fn resolve(def: TabbarDef) -> Self {
        let builtin = Self::default_builtin();
        Self {
            text: def.text.map(Style::from).unwrap_or(builtin.text),
            highlight: def.highlight.map(Style::from).unwrap_or(builtin.highlight),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Popup {
    pub border: Style,
    pub text: Style,
}

impl Popup {
    fn default_builtin() -> Self {
        Self {
            border: Style::new().fg(Color::Rgb(0, 102, 102)),
            text: Style::new().fg(Color::Rgb(46, 204, 113)),
        }
    }

    fn resolve(def: PopupDef) -> Self {
        let builtin = Self::default_builtin();
        Self {
            border: def.border.map(Style::from).unwrap_or(builtin.border),
            text: def.text.map(Style::from).unwrap_or(builtin.text),
        }
    }
}

// ---- Global theme ----

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Theme {
    pub tabbar: Tabbar,
    pub popup: Popup,
    pub finder: ComputedSectionTheme,
    pub status: ComputedSectionTheme,
    pub file: ComputedSectionTheme,
    pub proxies: ComputedSectionTheme,
    pub connections: ComputedSectionTheme,
    pub logs: ComputedSectionTheme,
    pub settings: ComputedSectionTheme,
    pub srvctl: ComputedSectionTheme,
}

fn make_default_palette() -> SectionPaletteDef {
    SectionPaletteDef {
        border: Some(StyleDef {
            fg: Some(Color::Rgb(0, 204, 153)),
            bg: None,
            bold: false,
        }),
        highlight: Some(StyleDef {
            fg: None,
            bg: Some(Color::Rgb(64, 64, 64)),
            bold: true,
        }),
        text: None,
        muted: Some(StyleDef {
            fg: Some(Color::Rgb(128, 128, 128)),
            bg: None,
            bold: false,
        }),
        node_link: Some(StyleDef {
            fg: Some(Color::Rgb(100, 180, 150)),
            bg: None,
            bold: false,
        }),
        node_file: Some(StyleDef {
            fg: Some(Color::Rgb(220, 220, 220)),
            bg: None,
            bold: false,
        }),
        node_tcp: Some(StyleDef {
            fg: Some(Color::Cyan),
            bg: None,
            bold: false,
        }),
        node_udp: Some(StyleDef {
            fg: Some(Color::Yellow),
            bg: None,
            bold: false,
        }),
    }
}

// Finder has its own fallback so existing dialog and tab palettes do not change its appearance.
fn make_finder_palette() -> SectionPaletteDef {
    SectionPaletteDef {
        text: Some(StyleDef {
            fg: Some(Color::Rgb(198, 204, 213)),
            bg: Some(Color::Reset),
            ..Default::default()
        }),
        highlight: Some(StyleDef {
            fg: Some(Color::Rgb(230, 233, 239)),
            bg: Some(Color::Rgb(59, 65, 77)),
            ..Default::default()
        }),
        border: Some(StyleDef {
            fg: Some(Color::Rgb(96, 103, 115)),
            ..Default::default()
        }),
        muted: Some(StyleDef {
            fg: Some(Color::Rgb(139, 146, 158)),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn build_default_theme() -> Theme {
    Theme::from(ThemeFile::default())
}

impl From<ThemeFile> for Theme {
    fn from(file: ThemeFile) -> Self {
        let builtin = make_default_palette();
        let finder_builtin = make_finder_palette();
        let empty = SectionPaletteDef::default();
        Self {
            tabbar: Tabbar::resolve(file.tabbar),
            popup: Popup::resolve(file.popup),
            finder: ComputedSectionTheme::resolve(Some(&file.finder), &empty, &finder_builtin),
            status: ComputedSectionTheme::resolve(file.status.as_ref(), &file.default, &builtin),
            file: ComputedSectionTheme::resolve(file.file.as_ref(), &file.default, &builtin),
            proxies: ComputedSectionTheme::resolve(file.proxies.as_ref(), &file.default, &builtin),
            connections: ComputedSectionTheme::resolve(
                file.connections.as_ref(),
                &file.default,
                &builtin,
            ),
            logs: ComputedSectionTheme::resolve(file.logs.as_ref(), &file.default, &builtin),
            settings: ComputedSectionTheme::resolve(
                file.settings.as_ref(),
                &file.default,
                &builtin,
            ),
            srvctl: ComputedSectionTheme::resolve(file.srvctl.as_ref(), &file.default, &builtin),
        }
    }
}

static GLOBAL_THEME: OnceLock<Theme> = OnceLock::new();

pub(crate) fn parse_theme_for_core(
    mut value: serde_yml::Mapping,
    core: crate::config::CoreType,
) -> anyhow::Result<Theme> {
    use crate::config::CoreType;

    let other = CoreType::ALL[1 - core.index()];
    value.remove(other.as_str());
    if let Some(core_section) = value.remove(core.as_str()) {
        let serde_yml::Value::Mapping(core_map) = core_section else {
            anyhow::bail!("theme section '{}' must be a YAML mapping", core.as_str());
        };
        for (k, v) in core_map {
            value.insert(k, v);
        }
    }

    let theme_file: ThemeFile = serde_yml::from_value(serde_yml::Value::Mapping(value))?;
    Ok(Theme::from(theme_file))
}

pub(crate) fn load_theme(path: &std::path::Path) -> anyhow::Result<Theme> {
    let file = std::fs::File::open(path)?;
    let value = serde_yml::from_reader::<_, Option<serde_yml::Mapping>>(file)?.unwrap_or_default();
    parse_theme_for_core(value, crate::config::CONFIG.current_core())
}

impl Theme {
    pub fn get() -> &'static Theme {
        GLOBAL_THEME.get_or_init(build_default_theme)
    }

    pub fn load() -> anyhow::Result<()> {
        let path = crate::config::CONFIG.theme_path();
        if !path.exists() {
            return Ok(());
        }
        let theme = load_theme(&path)
            .with_context(|| format!("failed to load theme at {}", path.display()))?;
        let _ = GLOBAL_THEME.set(theme);
        Ok(())
    }
}

// ---- Tests ----

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CoreType;

    #[test]
    fn style_def_to_style_converts() {
        let def = StyleDef {
            fg: Some(Color::Red),
            bg: Some(Color::Blue),
            bold: true,
        };
        let style: Style = def.into();
        assert_eq!(style.fg, Some(Color::Red));
        assert_eq!(style.bg, Some(Color::Blue));
        assert!(style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn partial_theme_file_preserves_builtin_defaults_and_applies_overrides() {
        let yaml = r##"
connections:
  border: { fg: "#00ff00" }
file:
  border: { fg: "#112233" }
proxies:
  node_link: { fg: "#123456" }
"##;
        let file: ThemeFile = serde_yml::from_str(yaml).unwrap();
        let theme = Theme::from(file);
        let builtin = build_default_theme();

        // Omitted tabbar, popup, finder, and untouched fields retain built-in defaults!
        assert_eq!(theme.tabbar, builtin.tabbar);
        assert_eq!(theme.popup, builtin.popup);
        assert_eq!(theme.finder, builtin.finder);
        assert_eq!(theme.logs, builtin.logs);

        assert_eq!(theme.connections.border.fg, Some(Color::Rgb(0, 255, 0)));
        assert_eq!(theme.connections.highlight, builtin.connections.highlight);

        assert_eq!(theme.file.border.fg, Some(Color::Rgb(0x11, 0x22, 0x33)));
        assert_eq!(
            theme.proxies.node_link.fg,
            Some(Color::Rgb(0x12, 0x34, 0x56))
        );
        assert_eq!(theme.proxies.node_file, builtin.proxies.node_file);
        assert_eq!(theme.proxies.node_tcp, builtin.proxies.node_tcp);
        assert_eq!(theme.proxies.node_udp, builtin.proxies.node_udp);
    }

    #[test]
    fn rejects_unknown_fields_and_non_mapping_core_sections() {
        assert!(serde_yml::from_str::<ThemeFile>("unknown_section: {}").is_err());
        assert!(serde_yml::from_str::<ThemeFile>("default:\n  title: { fg: red }\n").is_err());
        assert!(
            serde_yml::from_str::<ThemeFile>("default:\n  bogus_style: { fg: red }\n").is_err()
        );

        let bad_core: serde_yml::Mapping = serde_yml::from_str("mihomo: 123\n").unwrap();
        assert!(parse_theme_for_core(bad_core, CoreType::Mihomo).is_err());
    }

    #[test]
    fn reference_default_theme_yaml_matches_builtin_default_theme() {
        let raw = include_str!("../../contrib/default_configs/default_theme.yaml");
        let mapping: serde_yml::Mapping = serde_yml::from_str(raw).unwrap();
        let parsed = parse_theme_for_core(mapping, CoreType::Mihomo).unwrap();
        assert_eq!(parsed, build_default_theme());
    }
}
