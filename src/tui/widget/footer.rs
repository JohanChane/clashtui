//! Unified block bottom-border footer badges and localized bottom-left notices.

use ratatui::{
    Frame,
    layout::Rect,
    style::Stylize as _,
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::filter::Filter;
use crate::tui::theme::Theme;

/// Builder for consistent bottom-border titles on bordered `Block` widgets.
///
/// - Bottom-left carries page-local in-progress or inline-error status and is suppressed while an
///   `App` bottom-left notice is active so short notices never leave stale text behind.
/// - Bottom-right carries plain/semantic-colored metadata plus inverted `" / {raw} "` filter and
///   `" PAUSED "` badges, with a 1-cell space margin on both ends.
#[derive(Default)]
pub(in crate::tui) struct Footer<'a> {
    left: Option<Line<'a>>,
    right_groups: Vec<Vec<Span<'a>>>,
}

impl<'a> Footer<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn left(mut self, text: impl AsRef<str>) -> Self {
        let text = text.as_ref().trim();
        if !text.is_empty() {
            self.left = Some(Line::raw(format!(" {text} ")));
        }
        self
    }

    pub fn right_text(mut self, text: impl AsRef<str>) -> Self {
        let text = text.as_ref().trim();
        if !text.is_empty() {
            self.right_groups.push(vec![Span::raw(text.to_owned())]);
        }
        self
    }

    pub fn right_spans(mut self, spans: impl IntoIterator<Item = Span<'a>>) -> Self {
        let spans: Vec<Span<'a>> = spans.into_iter().collect();
        if spans.iter().any(|span| !span.content.is_empty()) {
            self.right_groups.push(spans);
        }
        self
    }

    pub fn filter(mut self, filter: &Filter) -> Self {
        if filter.is_active() {
            self.right_groups
                .push(vec![Span::raw(format!(" / {} ", filter.raw())).reversed()]);
        }
        self
    }

    pub fn paused(mut self, paused: bool) -> Self {
        if paused {
            self.right_groups
                .push(vec![Span::raw(" PAUSED ").reversed()]);
        }
        self
    }

    pub fn apply(self, mut block: Block<'a>, notice_active: bool) -> Block<'a> {
        if !notice_active && let Some(left) = self.left {
            block = block.title_bottom(left.left_aligned());
        }
        if !self.right_groups.is_empty() {
            let mut spans = Vec::new();
            spans.push(Span::raw(" "));
            for (idx, group) in self.right_groups.into_iter().enumerate() {
                if idx > 0 {
                    spans.push(Span::raw(" "));
                }
                spans.extend(group);
            }
            spans.push(Span::raw(" "));
            block = block.title_bottom(Line::from(spans).right_aligned());
        }
        block
    }
}

/// Locally erase and draw a bottom-left transient notice `" {message} "` starting at `area.x + 1`
/// on `area`'s bottom border row, preserving corner borders (`└`/`┘`), split borders (`┘└`), and
/// bottom-right badges.
pub(in crate::tui) fn render_notice(f: &mut Frame, area: Rect, message: &str) {
    let message = message.trim();
    if area.height == 0 || area.width < 4 || message.is_empty() {
        return;
    }
    let max_width = usize::from(area.width.saturating_sub(2));
    let text = truncate_to_width(&format!(" {message} "), max_width);
    let width = UnicodeWidthStr::width(text.as_str()) as u16;
    if width == 0 {
        return;
    }
    let notice_area = Rect::new(area.x + 1, area.bottom().saturating_sub(1), width, 1);
    f.render_widget(Clear, notice_area);
    f.render_widget(
        Paragraph::new(text).style(Theme::get().popup.text),
        notice_area,
    );
}

fn truncate_to_width(text: &str, max_width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > max_width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, style::Modifier};

    fn render_bottom(
        width: u16,
        height: u16,
        draw: impl FnOnce(&mut Frame, Rect),
    ) -> (String, Vec<Modifier>) {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw(f, f.area())).unwrap();
        let buf = terminal.backend().buffer();
        let y = height.saturating_sub(1);
        let row = (0..width).map(|x| buf[(x, y)].symbol()).collect();
        let mods = (0..width).map(|x| buf[(x, y)].modifier).collect();
        (row, mods)
    }

    fn col_of(row: &str, needle: &str) -> usize {
        let byte_idx = row
            .find(needle)
            .unwrap_or_else(|| panic!("{needle:?} not found in {row:?}"));
        row[..byte_idx].chars().count()
    }

    #[test]
    fn left_and_right_coexist_with_consistent_padding_and_reversed_badges() {
        let mut filter = Filter::default();
        filter.set("hk");
        let (row, mods) = render_bottom(64, 4, |f, area| {
            let block = Footer::new()
                .left("  | Testing...  ")
                .filter(&filter)
                .paused(true)
                .right_text("sort: delay")
                .apply(Block::bordered(), false);
            f.render_widget(block, area);
        });

        assert!(row.starts_with("└ | Testing... ─"), "row: {row:?}");
        assert!(
            row.ends_with("─  / hk   PAUSED  sort: delay ┘"),
            "row: {row:?}"
        );

        let filter_start = col_of(&row, " / hk ");
        let filter_end = filter_start + " / hk ".chars().count();
        let paused_start = col_of(&row, " PAUSED ");
        let paused_end = paused_start + " PAUSED ".chars().count();
        let status_start = col_of(&row, "sort: delay");

        assert!(!mods[filter_start - 1].contains(Modifier::REVERSED));
        for (i, m) in mods.iter().enumerate().take(filter_end).skip(filter_start) {
            assert!(
                m.contains(Modifier::REVERSED),
                "cell {i} should be reversed"
            );
        }
        assert_eq!(paused_start, filter_end + 1);
        assert!(!mods[filter_end].contains(Modifier::REVERSED));
        for (i, m) in mods.iter().enumerate().take(paused_end).skip(paused_start) {
            assert!(
                m.contains(Modifier::REVERSED),
                "cell {i} should be reversed"
            );
        }
        assert_eq!(status_start, paused_end + 1);
        for (i, m) in mods.iter().enumerate().skip(paused_end) {
            assert!(
                !m.contains(Modifier::REVERSED),
                "cell {i} should not be reversed"
            );
        }
    }

    #[test]
    fn filter_preserves_leading_and_trailing_spaces_and_ignores_empty_inputs() {
        let mut spaced = Filter::default();
        spaced.set(" tcp ");
        let (row, mods) = render_bottom(40, 4, |f, area| {
            let block = Footer::new()
                .left("   ")
                .filter(&spaced)
                .right_text("   ")
                .right_spans([Span::raw("")])
                .apply(Block::bordered(), false);
            f.render_widget(block, area);
        });

        assert!(row.starts_with("└─"), "empty left must be ignored: {row:?}");
        assert!(row.ends_with("─  /  tcp   ┘"), "row: {row:?}");
        let start = col_of(&row, " /  tcp  ");
        let end = start + " /  tcp  ".chars().count();
        assert!(!mods[start - 1].contains(Modifier::REVERSED));
        for m in &mods[start..end] {
            assert!(m.contains(Modifier::REVERSED));
        }
        assert!(!mods[end].contains(Modifier::REVERSED));
    }

    #[test]
    fn footer_suppresses_left_while_notice_active_and_notice_preserves_corners_and_right_badges() {
        let mut filter = Filter::default();
        filter.set("hk");

        let mut terminal = Terminal::new(TestBackend::new(60, 5)).unwrap();
        terminal
            .draw(|f| {
                let area = f.area();
                let block = Footer::new()
                    .left("Testing all (12 groups/nodes)...")
                    .filter(&filter)
                    .paused(true)
                    .right_text("3/10 conns")
                    .apply(Block::bordered().title("Connections"), true);
                f.render_widget(block, area);
                render_notice(f, area, "Copied");
            })
            .unwrap();

        let bottom = crate::tui::buffer_row(&terminal, 4);
        assert!(bottom.starts_with("└ Copied ─"));
        assert!(bottom.ends_with("─  / hk   PAUSED  3/10 conns ┘"));
        assert!(!bottom.contains("Testing all"));
    }

    #[test]
    fn render_notice_measures_unicode_width_and_skips_tiny_areas() {
        let mut terminal = Terminal::new(TestBackend::new(20, 3)).unwrap();
        terminal
            .draw(|f| {
                let area = f.area();
                f.render_widget(Block::bordered(), area);
                render_notice(f, area, "中文通知消息过长会被截断");
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        assert_eq!(buf[(0, 2)].symbol(), "└");
        assert_eq!(buf[(19, 2)].symbol(), "┘");

        for (w, h) in [(0, 0), (3, 3), (10, 0)] {
            let mut terminal = Terminal::new(TestBackend::new(w.max(1), h.max(1))).unwrap();
            terminal
                .draw(|f| {
                    render_notice(f, Rect::new(0, 0, w, h), "Copied");
                })
                .unwrap();
        }
        let (tiny, _) = render_bottom(3, 3, |f, area| {
            f.render_widget(Block::bordered(), area);
            render_notice(f, area, "Copied");
        });
        assert_eq!(tiny, "└─┘");
    }
}
