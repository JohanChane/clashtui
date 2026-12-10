//! Shared case-insensitive list/table filter, visible-index cursor helpers, and `FilteredList`.

use ratatui::widgets::{ListState, TableState};

use crate::tui::page::ActionCx;
use crate::tui::popup::prelude::{FzfFinder, Input};

/// Case-insensitive substring filter storing both original text (for display) and pre-lowercased
/// text (for fast matching).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::tui) struct Filter {
    raw: String,
    lower: String,
}

impl Filter {
    pub fn new(query: impl Into<String>) -> Self {
        let mut filter = Self::default();
        filter.set(query);
        filter
    }

    pub fn set(&mut self, query: impl Into<String>) {
        let raw = query.into();
        if raw.is_empty() {
            self.clear();
        } else {
            self.lower = raw.to_lowercase();
            self.raw = raw;
        }
    }

    pub fn clear(&mut self) {
        self.raw.clear();
        self.lower.clear();
    }

    pub fn is_active(&self) -> bool {
        !self.raw.is_empty()
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    pub fn matches(&self, text: &str) -> bool {
        if self.lower.is_empty() {
            return true;
        }
        if self.lower.is_ascii() && text.is_ascii() {
            contains_ascii_ignore_case(text.as_bytes(), self.lower.as_bytes())
        } else {
            text.to_lowercase().contains(&self.lower)
        }
    }

    pub fn matches_any<'a>(&self, texts: impl IntoIterator<Item = &'a str>) -> bool {
        if self.lower.is_empty() {
            return true;
        }
        texts.into_iter().any(|text| self.matches(text))
    }
}

fn contains_ascii_ignore_case(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    haystack
        .windows(needle_lower.len())
        .any(|window| window.eq_ignore_ascii_case(needle_lower))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::tui) enum CursorMove {
    Up,
    Down,
    First,
    Last,
}

/// Shared filter + `FzfFinder` jump state across all filterable list/table tabs.
#[derive(Clone, Debug)]
pub(in crate::tui) struct FilteredList<K = String> {
    pub filter: Filter,
    pub jump_target: Option<K>,
}

impl<K> Default for FilteredList<K> {
    fn default() -> Self {
        Self {
            filter: Filter::default(),
            jump_target: None,
        }
    }
}

impl<K> FilteredList<K> {
    pub fn visible_indices<T>(
        &self,
        items: &[T],
        matches: impl Fn(&Filter, &T) -> bool,
    ) -> Vec<usize> {
        visible_indices(items, |item| matches(&self.filter, item))
    }

    pub fn resolve_list_jump<T>(
        &mut self,
        items: &[T],
        visible: &[usize],
        state: &mut ListState,
        key_eq: impl Fn(&T, &K) -> bool,
    ) {
        if let Some(target) = self.jump_target.take()
            && let Some(src_idx) = items.iter().position(|item| key_eq(item, &target))
            && let Some(vis_idx) = visible_position(visible, src_idx)
        {
            state.select(Some(vis_idx));
        }
        clamp_list_state(state, visible.len());
    }

    pub fn resolve_table_jump<T>(
        &mut self,
        items: &[T],
        visible: &[usize],
        state: &mut TableState,
        key_eq: impl Fn(&T, &K) -> bool,
    ) {
        if let Some(target) = self.jump_target.take() {
            let found = items
                .iter()
                .position(|item| key_eq(item, &target))
                .and_then(|src_idx| visible_position(visible, src_idx));
            state.select(found);
        }
    }

    /// Open the modal `"Filter"` input prompt and apply the entered filter query if confirmed.
    pub fn prompt_search<P: 'static>(cx: &mut ActionCx<'_, P>, slot: fn(&mut P) -> &mut Self)
    where
        K: 'static,
    {
        let ui = cx.ui().clone();
        cx.spawn_opt(async move {
            let text = Input::new()
                .with_title("Filter".to_owned())
                .send(&ui)
                .await
                .ok()?;
            let filter = Filter::new(text);
            Some(move |page: &mut P| slot(page).filter = filter)
        });
    }

    /// Open `FzfFinder` over `(display_text, identity_key)` pairs and store the selected `K` in `jump_target`.
    pub fn prompt_fzf<P: 'static>(
        cx: &mut ActionCx<'_, P>,
        title: impl Into<String>,
        candidates: Vec<(String, K)>,
        slot: fn(&mut P) -> &mut Self,
    ) where
        K: Send + 'static,
    {
        let title = title.into();
        let (names, keys): (Vec<String>, Vec<K>) = candidates.into_iter().unzip();
        let ui = cx.ui().clone();
        cx.spawn(async move {
            let selected = FzfFinder::new(names)
                .with_title(title)
                .send(&ui)
                .await
                .unwrap_or_default();
            let target = selected.and_then(|pos| keys.into_iter().nth(pos));
            move |page: &mut P| slot(page).jump_target = target
        });
    }
}

/// Collect source indices of items matching `predicate`.
pub(in crate::tui) fn visible_indices<T>(
    items: &[T],
    mut predicate: impl FnMut(&T) -> bool,
) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| predicate(item).then_some(index))
        .collect()
}

/// Locate a source index inside a sorted slice of visible indices.
pub(in crate::tui) fn visible_position(visible: &[usize], source_index: usize) -> Option<usize> {
    visible.iter().position(|&idx| idx == source_index)
}

/// Map a visible selection cursor back to its source index, clamping out-of-range selections to
/// match ratatui's widget clamping when a list shrinks under the cursor.
pub(in crate::tui) fn selected_visible_index(
    selected: Option<usize>,
    visible: &[usize],
) -> Option<usize> {
    let idx = selected?;
    if visible.is_empty() {
        return None;
    }
    visible.get(idx.min(visible.len() - 1)).copied()
}

/// Clamp a cursor selection to `0..visible_len`, auto-selecting `0` when non-empty.
pub(in crate::tui) fn clamp_selection(
    selected: Option<usize>,
    visible_len: usize,
) -> Option<usize> {
    if visible_len == 0 {
        None
    } else {
        Some(selected.map_or(0, |idx| idx.min(visible_len - 1)))
    }
}

/// Compute the next visible selection after a cursor movement.
pub(in crate::tui) fn move_selection(
    selected: Option<usize>,
    visible_len: usize,
    direction: CursorMove,
) -> Option<usize> {
    if visible_len == 0 {
        return None;
    }
    let last = visible_len - 1;
    Some(match direction {
        CursorMove::Up => selected.map_or(last, |idx| idx.min(last).saturating_sub(1)),
        CursorMove::Down => selected.map_or(0, |idx| (idx + 1).min(last)),
        CursorMove::First => 0,
        CursorMove::Last => last,
    })
}

pub(in crate::tui) fn clamp_list_state(state: &mut ListState, visible_len: usize) {
    state.select(clamp_selection(state.selected(), visible_len));
}

pub(in crate::tui) fn clamp_table_state(state: &mut TableState, visible_len: usize) {
    state.select(clamp_selection(state.selected(), visible_len));
}

pub(in crate::tui) fn move_list_cursor(
    state: &mut ListState,
    visible_len: usize,
    direction: CursorMove,
) {
    state.select(move_selection(state.selected(), visible_len, direction));
}

pub(in crate::tui) fn move_table_cursor(
    state: &mut TableState,
    visible_len: usize,
    direction: CursorMove,
) {
    state.select(move_selection(state.selected(), visible_len, direction));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_is_case_insensitive_for_ascii_and_unicode() {
        let mut filter = Filter::new("");
        assert!(!filter.is_active());
        assert_eq!(filter.raw(), "");
        assert!(filter.matches("anything"));

        let spaced = Filter::new(" HK ");
        assert!(spaced.is_active());
        assert_eq!(spaced.raw(), " HK ");
        assert!(spaced.matches("node hk 01"));
        assert!(spaced.matches("NODE HK 01"));
        assert!(!spaced.matches("node hk01"));

        filter.set("Proxy-JP");
        assert!(filter.is_active());
        assert_eq!(filter.raw(), "Proxy-JP");
        assert!(filter.matches("my-proxy-jp-01"));
        assert!(filter.matches("PROXY-JP"));
        assert!(!filter.matches("proxy-us"));

        filter.set("日本");
        assert!(filter.matches("东京日本节点"));
        assert!(!filter.matches("新加坡"));

        let ascii_on_unicode = Filter::new("tcp");
        assert!(ascii_on_unicode.matches("Select /日本 [TCP]"));
        assert!(!ascii_on_unicode.matches_any(["miss", "DIRECT"]));
        assert!(Filter::new("direct").matches_any(["miss", "DIRECT"]));

        filter.set("");
        assert!(!filter.is_active());
    }

    #[test]
    fn visible_index_mapping_and_cursor_moves_stay_in_bounds() {
        let items = ["alpha", "Beta", "gamma", "BETA-2"];
        let mut filter = Filter::default();
        filter.set("beta");
        let visible = visible_indices(&items, |item| filter.matches(item));
        assert_eq!(visible, vec![1, 3]);

        assert_eq!(selected_visible_index(None, &visible), None);
        assert_eq!(selected_visible_index(Some(0), &visible), Some(1));
        assert_eq!(selected_visible_index(Some(1), &visible), Some(3));
        assert_eq!(selected_visible_index(Some(99), &visible), Some(3));
        assert_eq!(visible_position(&visible, 3), Some(1));
        assert_eq!(visible_position(&visible, 0), None);

        let mut list = ListState::default();
        move_list_cursor(&mut list, visible.len(), CursorMove::Down);
        assert_eq!(list.selected(), Some(0));
        move_list_cursor(&mut list, visible.len(), CursorMove::Down);
        assert_eq!(list.selected(), Some(1));
        move_list_cursor(&mut list, visible.len(), CursorMove::Down);
        assert_eq!(list.selected(), Some(1));
        move_list_cursor(&mut list, visible.len(), CursorMove::Up);
        assert_eq!(list.selected(), Some(0));
        move_list_cursor(&mut list, visible.len(), CursorMove::Last);
        assert_eq!(list.selected(), Some(1));
        move_list_cursor(&mut list, visible.len(), CursorMove::First);
        assert_eq!(list.selected(), Some(0));

        clamp_list_state(&mut list, 0);
        assert_eq!(list.selected(), None);
    }
}
