#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::tui) struct Filter {
    raw: Option<String>,
    lower: String,
}

impl Filter {
    pub fn new(raw: impl Into<String>) -> Self {
        let raw = raw.into();
        if raw.is_empty() {
            Self::default()
        } else {
            let lower = raw.to_lowercase();
            Self {
                raw: Some(raw),
                lower,
            }
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        self.raw.as_deref()
    }

    pub fn is_active(&self) -> bool {
        self.raw.is_some()
    }

    pub fn matches(&self, text: &str) -> bool {
        if !self.is_active() {
            return true;
        }
        let pat = self.lower.as_str();
        if pat.is_ascii() && text.is_ascii() {
            return pat.is_empty()
                || text
                    .as_bytes()
                    .windows(pat.len())
                    .any(|window| window.eq_ignore_ascii_case(pat.as_bytes()));
        }
        text.to_lowercase().contains(pat)
    }

    pub fn matches_any<S: AsRef<str>>(&self, fields: impl IntoIterator<Item = S>) -> bool {
        !self.is_active() || fields.into_iter().any(|field| self.matches(field.as_ref()))
    }
}

pub(in crate::tui) fn human_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit_idx = 0;
    while size >= 1024.0 && unit_idx < UNITS.len() - 1 {
        size /= 1024.0;
        unit_idx += 1;
    }
    if unit_idx == 0 {
        format!("{size:.0} {}", UNITS[unit_idx])
    } else {
        format!("{size:.1} {}", UNITS[unit_idx])
    }
}

#[cfg(test)]
mod tests {
    use super::Filter;

    #[test]
    fn filter_preserves_display_text_and_matches_case_insensitively() {
        let empty = Filter::new("");
        assert!(!empty.is_active());
        assert_eq!(empty.as_str(), None);
        assert!(empty.matches("anything"));

        let spaced = Filter::new(" HK ");
        assert!(spaced.is_active());
        assert_eq!(spaced.as_str(), Some(" HK "));
        assert!(spaced.matches("node hk 01"));
        assert!(spaced.matches("NODE HK 01"));
        assert!(!spaced.matches("node hk01"));

        let unicode = Filter::new("日本");
        assert!(unicode.matches("Select /日本 [TCP]"));
        assert!(!unicode.matches("Select /新加坡"));

        let ascii_on_unicode = Filter::new("tcp");
        assert!(ascii_on_unicode.matches("Select /日本 [TCP]"));
        assert!(!ascii_on_unicode.matches_any(["miss", "DIRECT"]));
        assert!(Filter::new("direct").matches_any(["miss", "DIRECT"]));
    }
}
