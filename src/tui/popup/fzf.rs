use super::dev::*;
use crate::tui::theme::Theme;
use ratatui::{
    layout::{Constraint, Layout, Margin},
    text::Line,
    widgets::{Borders, List, ListDirection, ListItem, ListState, Paragraph},
};

const SCORE_MATCH: i32 = 16;
const SCORE_BOUNDARY_START: i32 = 10;
const SCORE_BOUNDARY_DELIMITER: i32 = 9;
const SCORE_BOUNDARY_CAMEL: i32 = 7;
const SCORE_CONSECUTIVE: i32 = 8;
const PENALTY_GAP_START: i32 = -3;
const PENALTY_GAP_EXTENSION: i32 = -1;
const NEG_INF: i32 = i32::MIN / 4;

#[derive(Clone, Copy)]
struct AlignCell {
    score: i32,
    consec: i32,
    start: usize,
}

impl Default for AlignCell {
    fn default() -> Self {
        Self {
            score: NEG_INF,
            consec: 0,
            start: 0,
        }
    }
}

struct IndexedItem {
    lower: Vec<char>,
    bonus: Vec<i32>,
}

fn fold_char(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

impl IndexedItem {
    fn new(text: &str) -> Self {
        let mut lower = Vec::with_capacity(text.len());
        let mut bonus = Vec::with_capacity(text.len());
        let mut prev: Option<char> = None;
        for (idx, ch) in text.chars().enumerate() {
            let b = if idx == 0 {
                SCORE_BOUNDARY_START
            } else if let Some(p) = prev {
                if !p.is_alphanumeric() && ch.is_alphanumeric() {
                    SCORE_BOUNDARY_DELIMITER
                } else if (p.is_lowercase() && ch.is_uppercase())
                    || (p.is_alphabetic() != ch.is_alphabetic() && ch.is_alphanumeric())
                {
                    SCORE_BOUNDARY_CAMEL
                } else {
                    0
                }
            } else {
                0
            };
            lower.push(fold_char(ch));
            bonus.push(b);
            prev = Some(ch);
        }
        Self { lower, bonus }
    }

    fn score_term(
        &self,
        term: &[char],
        prev_row: &mut Vec<AlignCell>,
        curr_row: &mut Vec<AlignCell>,
    ) -> Option<(i32, usize)> {
        let m = term.len();
        let n = self.lower.len();
        if m == 0 {
            return Some((0, 0));
        }
        if m > n {
            return None;
        }

        let mut t_idx = 0;
        let mut first_pos = 0;
        let mut forward_end = 0;
        for (j, &ch) in self.lower.iter().enumerate() {
            if ch == term[t_idx] {
                if t_idx == 0 {
                    first_pos = j;
                }
                t_idx += 1;
                if t_idx == m {
                    forward_end = j;
                    break;
                }
            }
        }
        if t_idx < m {
            return None;
        }

        let last_pos = self
            .lower
            .iter()
            .rposition(|&ch| ch == term[m - 1])
            .unwrap_or(forward_end);

        let len = last_pos - first_pos + 1;
        prev_row.clear();
        prev_row.resize(len, AlignCell::default());

        let first_ch = term[0];
        for (k, cell) in prev_row.iter_mut().enumerate() {
            let j = first_pos + k;
            if self.lower[j] == first_ch {
                let b = self.bonus[j];
                *cell = AlignCell {
                    score: SCORE_MATCH + b,
                    consec: b.max(SCORE_CONSECUTIVE),
                    start: j,
                };
            }
        }

        for &tch in &term[1..] {
            curr_row.clear();
            curr_row.resize(len, AlignCell::default());
            let mut gap_score = NEG_INF;
            let mut gap_start = 0;

            for k in 1..len {
                let j = first_pos + k;
                if k >= 2 {
                    let ext = if gap_score > NEG_INF {
                        gap_score + PENALTY_GAP_EXTENSION
                    } else {
                        NEG_INF
                    };
                    let open = if prev_row[k - 2].score > NEG_INF {
                        prev_row[k - 2].score + PENALTY_GAP_START
                    } else {
                        NEG_INF
                    };
                    if open > ext || (open == ext && prev_row[k - 2].start > gap_start) {
                        gap_score = open;
                        gap_start = prev_row[k - 2].start;
                    } else {
                        gap_score = ext;
                    }
                }

                if self.lower[j] != tch {
                    continue;
                }

                let consec_cell = if prev_row[k - 1].score > NEG_INF {
                    AlignCell {
                        score: prev_row[k - 1].score + SCORE_MATCH + prev_row[k - 1].consec,
                        consec: prev_row[k - 1].consec,
                        start: prev_row[k - 1].start,
                    }
                } else {
                    AlignCell::default()
                };

                let gap_cell = if gap_score > NEG_INF {
                    let b = self.bonus[j];
                    AlignCell {
                        score: gap_score + SCORE_MATCH + b,
                        consec: b.max(SCORE_CONSECUTIVE),
                        start: gap_start,
                    }
                } else {
                    AlignCell::default()
                };

                curr_row[k] = if consec_cell.score >= gap_cell.score {
                    consec_cell
                } else {
                    gap_cell
                };
            }

            std::mem::swap(prev_row, curr_row);
        }

        let best = prev_row
            .iter()
            .filter(|c| c.score > 0)
            .max_by(|a, b| a.score.cmp(&b.score).then_with(|| b.start.cmp(&a.start)))?;
        Some((best.score, best.start))
    }
}

pub(in crate::tui) struct FzfFinder {
    items: Vec<String>,
    indexed: Vec<IndexedItem>,
    input: super::input::Input,
    matches: Vec<usize>,
    state: ListState,
}

impl FzfFinder {
    pub fn new(items: Vec<String>) -> Self {
        let indexed = items.iter().map(|s| IndexedItem::new(s)).collect();
        Self {
            matches: (0..items.len()).collect(),
            state: ListState::default().with_selected((!items.is_empty()).then_some(0)),
            items,
            indexed,
            input: Default::default(),
        }
    }

    pub fn with_title(self, title: impl Into<String>) -> MsgBuilder<Self> {
        MsgBuilder::new(self, title.into())
    }

    fn selected(&self) -> Option<usize> {
        self.state
            .selected()
            .and_then(|selected| self.matches.get(selected).copied())
    }

    fn search(&mut self) {
        self.matches = if self.input.buffer.is_empty() {
            (0..self.items.len()).collect()
        } else {
            let terms: Vec<Vec<char>> = self
                .input
                .buffer
                .split_whitespace()
                .map(|t| t.chars().map(fold_char).collect())
                .collect();
            if terms.is_empty() {
                self.items
                    .iter()
                    .enumerate()
                    .filter_map(|(id, item)| item.contains(&self.input.buffer).then_some(id))
                    .collect()
            } else {
                let mut prev_row = Vec::new();
                let mut curr_row = Vec::new();
                let mut hits: Vec<(i32, usize, usize, usize)> = self
                    .indexed
                    .iter()
                    .enumerate()
                    .filter_map(|(id, entry)| {
                        let mut total_score = 0i32;
                        let mut min_start = usize::MAX;
                        for term in &terms {
                            let (score, start) =
                                entry.score_term(term, &mut prev_row, &mut curr_row)?;
                            total_score = total_score.saturating_add(score);
                            min_start = min_start.min(start);
                        }
                        Some((total_score, min_start, entry.lower.len(), id))
                    })
                    .collect();
                hits.sort_by(|a, b| {
                    b.0.cmp(&a.0)
                        .then_with(|| a.1.cmp(&b.1))
                        .then_with(|| a.2.cmp(&b.2))
                        .then_with(|| a.3.cmp(&b.3))
                });
                hits.into_iter().map(|(_, _, _, id)| id).collect()
            }
        };
        self.state = ListState::default().with_selected((!self.matches.is_empty()).then_some(0));
    }
}

impl Msg for FzfFinder {
    type Result = Option<usize>;

    fn match_key_event(&mut self, kv: &Key) -> Route {
        match kv.code {
            KeyCode::Up | KeyCode::Down => {
                if let Some(selected) = self.state.selected() {
                    // The first match is at the bottom, next to the input.
                    let selected = if kv.code == KeyCode::Up {
                        selected.saturating_add(1).min(self.matches.len() - 1)
                    } else {
                        selected.saturating_sub(1)
                    };
                    self.state.select(Some(selected));
                }
                Route::Keep
            }
            KeyCode::Enter => {
                if self.selected().is_some() {
                    Route::Send
                } else {
                    Route::Keep
                }
            }
            _ => {
                let previous = self.input.buffer.clone();
                let route = self.input.match_key_event(kv);
                if self.input.buffer != previous {
                    self.search();
                }
                route
            }
        }
    }

    fn handle_paste(&mut self, text: &str) {
        let prev_len = self.input.buffer.len();
        self.input.handle_paste(text);
        if self.input.buffer.len() != prev_len {
            self.search();
        }
    }

    fn send(self, tx: Sender<Self::Result>) {
        let _ = tx.send(self.selected());
    }

    fn layout(&self) -> PopupLayout {
        PopupLayout::Fullscreen
    }

    fn render(&mut self, f: &mut Frame, area: Rect, block: Block, is_focused: bool) {
        let theme = Theme::get();
        let palette = &theme.finder;
        f.render_widget(Block::default().style(palette.text), area);
        let area = area.inner(Margin::new(1, 0));
        let [results, footer] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(2)]).areas(area);

        if self.matches.is_empty() {
            let message = if self.items.is_empty() {
                "No items"
            } else {
                "No matches"
            };
            let empty = Rect {
                y: results.bottom().saturating_sub(1).max(results.y),
                height: results.height.min(1),
                ..results
            };
            f.render_widget(Paragraph::new(message).style(palette.muted), empty);
        } else {
            let items = self
                .matches
                .iter()
                .map(|&id| ListItem::new(Line::raw(self.items[id].as_str())));
            let list = List::new(items)
                .direction(ListDirection::BottomToTop)
                .highlight_symbol("> ")
                .style(palette.text)
                .highlight_style(palette.highlight);
            f.render_stateful_widget(list, results, &mut self.state);
        }

        let footer_block = block
            .style(palette.text)
            .border_style(palette.border)
            .title_style(palette.muted)
            .borders(Borders::TOP)
            .title_top(
                Line::from(format!(" {}/{} ", self.matches.len(), self.items.len()))
                    .right_aligned(),
            );
        self.input.render(f, footer, footer_block, is_focused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    fn finder(items: &[&str]) -> FzfFinder {
        FzfFinder::new(items.iter().map(|item| (*item).to_owned()).collect())
    }

    fn press(finder: &mut FzfFinder, code: KeyCode) -> Route {
        finder.match_key_event(&code.into())
    }

    fn confirm(mut finder: FzfFinder) -> Option<usize> {
        assert!(matches!(press(&mut finder, KeyCode::Enter), Route::Send));
        let (tx, mut rx) = oneshot::channel();
        finder.send(tx);
        rx.try_recv().unwrap()
    }

    #[test]
    fn navigation_confirms_the_highlighted_item_without_a_query() {
        let mut finder = finder(&["Paris", "Singapore", "Tokyo"]);
        press(&mut finder, KeyCode::Down);
        assert_eq!(finder.selected(), Some(0));
        for _ in 0..4 {
            press(&mut finder, KeyCode::Up);
        }
        assert_eq!(finder.selected(), Some(2));
        press(&mut finder, KeyCode::Down);
        assert_eq!(confirm(finder), Some(1));
    }

    #[test]
    fn filtering_resets_selection_and_returns_the_original_index() {
        let mut finder = finder(&["Paris", "Singapore", "Tokyo", "Singapore"]);
        press(&mut finder, KeyCode::Up);
        for ch in "Singapore".chars() {
            press(&mut finder, KeyCode::Char(ch));
        }
        assert_eq!(finder.selected(), Some(1));
        press(&mut finder, KeyCode::Up);
        // Moving the text cursor must not reset the selected result.
        press(&mut finder, KeyCode::Left);
        assert_eq!(confirm(finder), Some(3));
    }

    #[test]
    fn log_ports_and_domain_tokens_match_the_original_items() {
        let log = "26-11-08 17:25:50 info [TCP] 198.18.0.1:50180 --> api2.cursor.sh:443 match GeoSite(geolocation-!cn) using Entry[ba]";
        for query in ["443", "cursor", "CURSOR", "api2.cursor.sh:443"] {
            let mut finder = finder(&["unrelated", log, log]);
            for ch in query.chars() {
                press(&mut finder, KeyCode::Char(ch));
            }
            assert_eq!(finder.matches, vec![1, 2], "query: {query}");
            press(&mut finder, KeyCode::Up);
            assert_eq!(confirm(finder), Some(2));
        }
    }

    #[test]
    fn hidden_indices_do_not_match_and_clearing_restores_all_items() {
        let mut finder = finder(&["Paris", "Singapore"]);
        press(&mut finder, KeyCode::Char('0'));
        assert!(finder.matches.is_empty());
        press(&mut finder, KeyCode::Up);
        assert!(matches!(press(&mut finder, KeyCode::Enter), Route::Keep));
        press(&mut finder, KeyCode::Backspace);
        assert_eq!(confirm(finder), Some(0));
    }

    #[test]
    fn empty_finder_cannot_confirm_but_can_cancel() {
        let mut finder = finder(&[]);
        press(&mut finder, KeyCode::Up);
        press(&mut finder, KeyCode::Down);
        assert!(matches!(press(&mut finder, KeyCode::Enter), Route::Keep));
        assert!(matches!(press(&mut finder, KeyCode::Esc), Route::Drop));
    }

    #[test]
    fn pasting_query_filters_matches_and_strips_control_chars() {
        let mut finder = finder(&["Paris", "Singapore", "Tokyo"]);
        press(&mut finder, KeyCode::Up);
        assert_eq!(finder.selected(), Some(1));

        // Control-only paste must not alter the query or reset selection.
        finder.handle_paste("\r\n\t");
        assert_eq!(finder.selected(), Some(1));

        finder.handle_paste("Tokyo\r\n");
        assert_eq!(finder.input.buffer, "Tokyo");
        assert_eq!(confirm(finder), Some(2));
    }

    #[test]
    fn hyphenated_subsequence_cjk_and_multi_term_queries_match_and_rank_cleanly() {
        let items = [
            "Direct",
            "Backup-Sl-claude-01",
            "Sl-claude  [Selector] TCP",
            "myclaudeproxy",
            "香港专线01",
        ];

        for query in [
            "claude",
            "CLAUDE",
            "slcld",
            "sl claude",
            "tcp claude",
            "selector claude",
        ] {
            let mut f = finder(&items);
            f.handle_paste(query);
            assert!(
                f.matches.contains(&2),
                "expected 'Sl-claude' (idx 2) to match query {query:?}, got {:?}",
                f.matches
            );
            assert!(
                !f.matches.contains(&0),
                "'Direct' must not match {query:?}: {:?}",
                f.matches
            );
        }

        // Shorter / earlier word-boundary match ("Sl-claude ...") ranks ahead of "Backup-Sl-claude-01"
        // and unseparated "myclaudeproxy".
        let mut f = finder(&items);
        f.handle_paste("claude");
        assert_eq!(f.matches, vec![2, 1, 3]);

        // Unseparated CJK substrings and multi-token CJK + digit queries match without external fzf.
        for query in ["专线", "香港 01"] {
            let mut f = finder(&items);
            f.handle_paste(query);
            assert_eq!(f.matches, vec![4], "query: {query}");
        }
    }
}
