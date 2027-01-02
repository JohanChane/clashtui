use ratatui::crossterm::event::{KeyCode, KeyEvent as _KeyEvent, KeyModifiers};

pub(in crate::tui) mod config;
mod matcher;
pub(in crate::tui) mod notation;
mod runtime;

pub(in crate::tui) use matcher::{Match, Matcher};
pub(in crate::tui) use runtime::{BindingView, ChordView, Keymaps};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(in crate::tui) use tests::hint_rows;

pub(in crate::tui) trait Document {
    fn get_doc(&self) -> &'static str;
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::tui) enum Scope {
    App,
    Connections,
    Proxies,
    Srvctl,
    Settings,
    Logs,
    Profile,
    Template,
}

impl Scope {
    pub const ALL: [Self; 8] = [
        Self::App,
        Self::Connections,
        Self::Proxies,
        Self::Srvctl,
        Self::Settings,
        Self::Logs,
        Self::Profile,
        Self::Template,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Connections => "connections",
            Self::Proxies => "proxies",
            Self::Srvctl => "srvctl",
            Self::Settings => "settings",
            Self::Logs => "logs",
            Self::Profile => "file.profile",
            Self::Template => "file.template",
        }
    }
}

pub(in crate::tui) trait ScopedAction:
    Copy + Document + std::fmt::Debug + PartialEq + Eq
{
    fn scope(self) -> Scope;
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(in crate::tui) struct Key {
    /// The key itself.
    pub code: KeyCode,
    /// Additional key modifiers.
    pub modifiers: KeyModifiers,
}

impl Key {
    fn normalize(mut self) -> Self {
        let c = match self.code {
            KeyCode::Char(c) => c,
            KeyCode::BackTab => {
                self.code = KeyCode::Tab;
                self.modifiers.insert(KeyModifiers::SHIFT);
                return self;
            }
            _ => return self,
        };
        if c.is_ascii_uppercase() {
            self.modifiers.insert(KeyModifiers::SHIFT);
        } else if c.is_ascii_lowercase() && self.modifiers.contains(KeyModifiers::SHIFT) {
            self.code = KeyCode::Char(c.to_ascii_uppercase());
        } else if self.modifiers == KeyModifiers::SHIFT && !c.is_whitespace() && !c.is_control() {
            // Printable non-letter characters already reflect any layout-specific Shift
            // (e.g. `?` on US or `/` on German), whereas Windows Console and some enhanced
            // terminal protocols attach a redundant `SHIFT` flag alongside the character.
            self.modifiers = KeyModifiers::NONE;
        }
        self
    }

    pub fn from_code(code: KeyCode) -> Self {
        Self {
            code,
            modifiers: KeyModifiers::empty(),
        }
        .normalize()
    }

    pub fn is_ctrl_c(&self) -> bool {
        self.code == KeyCode::Char('c') && self.modifiers == KeyModifiers::CONTROL
    }
}

impl From<_KeyEvent> for Key {
    fn from(value: _KeyEvent) -> Self {
        Self {
            code: value.code,
            modifiers: value.modifiers,
        }
        .normalize()
    }
}

impl From<KeyCode> for Key {
    fn from(value: KeyCode) -> Self {
        Self::from_code(value)
    }
}

/// A shortcut is one key or a two-key chord in every stage of keymap loading.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::tui) enum KeySequence {
    Single(Key),
    Chord([Key; 2]),
}

impl KeySequence {
    pub fn as_slice(&self) -> &[Key] {
        match self {
            Self::Single(key) => std::slice::from_ref(key),
            Self::Chord(keys) => keys,
        }
    }

    pub(super) fn validate_action(self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !matches!(self, Self::Chord([_, second]) if second == Key::from_code(KeyCode::Esc)),
            "Esc is reserved for cancelling a pending chord; choose another second key"
        );
        Ok(())
    }
}

/// Built-in bindings in declaration order; no configuration serialization needed.
pub(in crate::tui) struct DefaultBindings<A> {
    pub(super) bindings: Vec<(KeySequence, A)>,
}

impl<A> DefaultBindings<A> {
    pub fn new() -> Self {
        Self {
            bindings: Vec::new(),
        }
    }

    pub fn with_keys(mut self, bindings: impl IntoIterator<Item = (impl Into<Key>, A)>) -> Self {
        self.bindings.extend(
            bindings
                .into_iter()
                .map(|(key, action)| (KeySequence::Single(key.into().normalize()), action)),
        );
        self
    }

    pub fn with_chords(
        mut self,
        prefix: impl Into<Key>,
        bindings: impl IntoIterator<Item = (impl Into<Key>, A)>,
    ) -> Self {
        let prefix = prefix.into().normalize();
        self.bindings.extend(
            bindings.into_iter().map(|(key, action)| {
                (KeySequence::Chord([prefix, key.into().normalize()]), action)
            }),
        );
        self
    }
}

pub(in crate::tui) fn read_keymap(path: &std::path::Path) -> anyhow::Result<serde_yml::Mapping> {
    match std::fs::File::open(path) {
        Ok(file) => serde_yml::from_reader::<_, Option<serde_yml::Mapping>>(file)
            .map(Option::unwrap_or_default)
            .map_err(|e| anyhow::anyhow!("failed to parse keymap file at {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_yml::Mapping::new()),
        Err(e) => Err(anyhow::anyhow!(
            "failed to open keymap file at {}: {e}",
            path.display()
        )),
    }
}

pub(in crate::tui) mod consts {
    pub const MOVE_UP: &str = "Move Up";
    pub const MOVE_DOWN: &str = "Move Down";
    pub const GO_TOP: &str = "Go to top";
    pub const GO_BOTTOM: &str = "Go to bottom";
    pub const FILTER: &str = "Search/Filter";
    pub const PAUSE: &str = "Pause/Resume";
}
