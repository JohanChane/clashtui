use anyhow::Context;
use ratatui::style::{Color, Modifier, Style};
use std::sync::OnceLock;

// ---- Deserialization types ----

#[derive(serde::Deserialize, Default, Debug, Clone, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
struct StyleDef {
    fg: Option<Color>,
    bg: Option<Color>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    reversed: bool,
}

impl From<StyleDef> for Style {
    fn from(def: StyleDef) -> Self {
        let mut style = Style::new();
        if let Some(fg) = def.fg {
            style = style.fg(fg);
        }
        if let Some(bg) = def.bg {
            style = style.bg(bg);
        }
        let mut mods = Modifier::empty();
        if def.bold {
            mods |= Modifier::BOLD;
        }
        if def.dim {
            mods |= Modifier::DIM;
        }
        if def.italic {
            mods |= Modifier::ITALIC;
        }
        if def.underline {
            mods |= Modifier::UNDERLINED;
        }
        if def.reversed {
            mods |= Modifier::REVERSED;
        }
        if !mods.is_empty() {
            style = style.add_modifier(mods);
        }
        style
    }
}

#[derive(serde::Deserialize, Default, Debug, Clone, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
struct ThemeFile {
    text: Option<StyleDef>,
    muted: Option<StyleDef>,
    accent: Option<StyleDef>,
    border: Option<StyleDef>,
    selection: Option<StyleDef>,
    ok: Option<StyleDef>,
    warn: Option<StyleDef>,
    error: Option<StyleDef>,
    info: Option<StyleDef>,
}

// ---- Resolved runtime theme ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct Theme {
    pub text: Style,
    pub muted: Style,
    pub accent: Style,
    pub border: Style,
    pub selection: Style,
    pub ok: Style,
    pub warn: Style,
    pub error: Style,
    pub info: Style,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            text: Style::new(),
            muted: Style::new().fg(Color::Rgb(0x6e, 0x73, 0x8d)),
            accent: Style::new()
                .fg(Color::Rgb(0x89, 0xb4, 0xfa))
                .add_modifier(Modifier::BOLD),
            border: Style::new().fg(Color::Rgb(0x5f, 0x7d, 0xab)),
            selection: Style::new()
                .bg(Color::Rgb(0x2b, 0x30, 0x45))
                .add_modifier(Modifier::BOLD),
            ok: Style::new().fg(Color::Rgb(0x63, 0xb0, 0xb8)),
            warn: Style::new().fg(Color::Rgb(0xd8, 0xb1, 0x70)),
            error: Style::new().fg(Color::Rgb(0xd9, 0x71, 0x78)),
            info: Style::new().fg(Color::Rgb(0x6c, 0xb6, 0xd9)),
        }
    }
}

impl Theme {
    fn from_file(file: ThemeFile) -> Self {
        let builtin = Self::default();
        Self {
            text: file.text.map_or(builtin.text, Style::from),
            muted: file.muted.map_or(builtin.muted, Style::from),
            accent: file.accent.map_or(builtin.accent, Style::from),
            border: file.border.map_or(builtin.border, Style::from),
            selection: file.selection.map_or(builtin.selection, Style::from),
            ok: file.ok.map_or(builtin.ok, Style::from),
            warn: file.warn.map_or(builtin.warn, Style::from),
            error: file.error.map_or(builtin.error, Style::from),
            info: file.info.map_or(builtin.info, Style::from),
        }
    }

    pub fn delay_style(&self, delay_ms: u64) -> Style {
        match delay_ms {
            1..=250 => self.ok,
            251..=600 => self.warn,
            0 | 601.. => self.error,
        }
    }

    pub fn log_level_style(&self, level: &str) -> Style {
        if level.eq_ignore_ascii_case("error")
            || level.eq_ignore_ascii_case("err")
            || level.eq_ignore_ascii_case("fatal")
            || level.eq_ignore_ascii_case("panic")
        {
            self.error
        } else if level.eq_ignore_ascii_case("warning") || level.eq_ignore_ascii_case("warn") {
            self.warn
        } else if level.eq_ignore_ascii_case("info") {
            self.info
        } else if level.eq_ignore_ascii_case("debug") || level.eq_ignore_ascii_case("trace") {
            self.muted
        } else {
            self.text
        }
    }
}

static GLOBAL_THEME: OnceLock<Theme> = OnceLock::new();

fn parse_theme(raw: &str) -> anyhow::Result<Theme> {
    let file = serde_yml::from_str::<Option<ThemeFile>>(raw)?.unwrap_or_default();
    Ok(Theme::from_file(file))
}

fn load_theme(path: &std::path::Path) -> anyhow::Result<Theme> {
    let raw = std::fs::read_to_string(path)?;
    parse_theme(&raw)
}

impl Theme {
    pub fn get() -> &'static Theme {
        GLOBAL_THEME.get_or_init(Theme::default)
    }

    pub fn load() -> anyhow::Result<()> {
        let path = crate::config::CONFIG.theme_path();
        if !path.exists() {
            return Ok(());
        }
        let theme = load_theme(&path)
            .with_context(|| format!("failed to load theme at {}", path.display()))
            .map_err(crate::config::mark_config_error)?;
        let _ = GLOBAL_THEME.set(theme);
        Ok(())
    }
}

// ---- Tests ----

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_def_to_style_converts_colors_and_modifiers() {
        let def: StyleDef = serde_yml::from_str(
            r##"{ fg: "#ff5555", bg: "blue", bold: true, dim: true, italic: true, underline: true, reversed: true }"##,
        )
        .unwrap();
        let style: Style = def.into();
        assert_eq!(style.fg, Some(Color::Rgb(0xff, 0x55, 0x55)));
        assert_eq!(style.bg, Some(Color::Blue));
        assert!(style.add_modifier.contains(
            Modifier::BOLD
                | Modifier::DIM
                | Modifier::ITALIC
                | Modifier::UNDERLINED
                | Modifier::REVERSED
        ));
    }

    #[test]
    fn empty_or_partial_theme_file_preserves_builtin_defaults_and_applies_overrides() {
        assert_eq!(parse_theme("").unwrap(), Theme::default());
        assert_eq!(parse_theme("# comment only\n").unwrap(), Theme::default());

        let yaml = r##"
accent: { fg: "#ff79c6", bold: true }
border: { fg: "magenta" }
text: {}
"##;
        let theme = parse_theme(yaml).unwrap();
        let builtin = Theme::default();

        assert_eq!(
            theme.accent,
            Style::new()
                .fg(Color::Rgb(0xff, 0x79, 0xc6))
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(theme.border, Style::new().fg(Color::Magenta));
        assert_eq!(theme.text, Style::new());
        assert_eq!(theme.muted, builtin.muted);
        assert_eq!(theme.selection, builtin.selection);
        assert_eq!(theme.ok, builtin.ok);
        assert_eq!(theme.warn, builtin.warn);
        assert_eq!(theme.error, builtin.error);
        assert_eq!(theme.info, builtin.info);
    }

    #[test]
    fn rejects_unknown_and_legacy_section_fields() {
        for invalid in [
            "unknown_token: {}",
            "preset: ansi",
            "default:\n  border: { fg: cyan }\n",
            "tabbar:\n  text: { fg: cyan }\n",
            "popup:\n  border: { fg: cyan }\n",
            "finder:\n  text: { fg: white }\n",
            "proxies:\n  border: { fg: cyan }\n",
            "mihomo:\n  border: { fg: cyan }\n",
            "sing-box:\n  border: { fg: cyan }\n",
            "accent:\n  unknown_modifier: true\n",
        ] {
            assert!(
                parse_theme(invalid).is_err(),
                "expected error for: {invalid}"
            );
        }
    }

    #[test]
    fn delay_and_log_level_styles_map_to_semantic_tokens() {
        let theme = Theme::default();
        assert_eq!(theme.delay_style(0), theme.error);
        assert_eq!(theme.delay_style(1), theme.ok);
        assert_eq!(theme.delay_style(250), theme.ok);
        assert_eq!(theme.delay_style(251), theme.warn);
        assert_eq!(theme.delay_style(600), theme.warn);
        assert_eq!(theme.delay_style(601), theme.error);

        assert_eq!(theme.log_level_style("error"), theme.error);
        assert_eq!(theme.log_level_style("FATAL"), theme.error);
        assert_eq!(theme.log_level_style("warning"), theme.warn);
        assert_eq!(theme.log_level_style("WARN"), theme.warn);
        assert_eq!(theme.log_level_style("info"), theme.info);
        assert_eq!(theme.log_level_style("debug"), theme.muted);
        assert_eq!(theme.log_level_style("trace"), theme.muted);
        assert_eq!(theme.log_level_style("custom"), theme.text);
    }

    #[test]
    fn reference_default_theme_yaml_matches_builtin_default_theme() {
        let raw = include_str!("../../contrib/themes/default.yaml");
        let parsed = parse_theme(raw).unwrap();
        assert_eq!(parsed, Theme::default());
    }

    #[test]
    fn all_bundled_themes_in_contrib_parse_cleanly() {
        let themes_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("contrib/themes");
        let mut names = Vec::new();
        for entry in std::fs::read_dir(&themes_dir).unwrap() {
            let path = entry.unwrap().path();
            assert_eq!(
                path.extension().and_then(|s| s.to_str()),
                Some("yaml"),
                "unexpected non-yaml file in contrib/themes: {}",
                path.display()
            );
            load_theme(&path)
                .unwrap_or_else(|e| panic!("failed to parse {}: {e:#}", path.display()));
            names.push(path.file_name().unwrap().to_str().unwrap().to_owned());
        }
        names.sort();
        assert_eq!(
            names,
            vec![
                "ansi.yaml",
                "catppuccin_latte.yaml",
                "classic.yaml",
                "default.yaml",
                "dracula.yaml",
                "gruvbox_dark.yaml",
            ]
        );
    }
}
