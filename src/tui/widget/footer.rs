use std::cell::Cell;

use ratatui::{
    Frame,
    layout::Rect,
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
};
use unicode_width::UnicodeWidthStr;

thread_local! {
    static SUPPRESS_LEFT: Cell<bool> = const { Cell::new(false) };
}

struct NoticeGuard(bool);

impl Drop for NoticeGuard {
    fn drop(&mut self) {
        SUPPRESS_LEFT.with(|cell| cell.set(self.0));
    }
}

/// Builder for a unified block bottom footer with independent left and right slots.
#[derive(Default)]
pub struct Footer<'a> {
    left: Option<Line<'a>>,
    right: Vec<Span<'a>>,
}

impl<'a> Footer<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    fn push_right_sep(&mut self) {
        if !self.right.is_empty() {
            self.right.push(Span::raw(" "));
        }
    }

    /// Bottom-left plain text (trimmed and padded with 1 space on each side; empty ignored).
    pub fn left(mut self, text: impl AsRef<str>) -> Self {
        let text = text.as_ref().trim();
        if !text.is_empty() {
            self.left = Some(Line::raw(format!(" {text} ")).left_aligned());
        }
        self
    }

    /// Appends a reversed filter badge `" / {pat} "` to the right slot (preserves whitespace in `pat`).
    pub fn filter(mut self, filter: Option<&str>) -> Self {
        if let Some(pat) = filter.filter(|pat| !pat.is_empty()) {
            self.push_right_sep();
            self.right.push(Span::raw(format!(" / {pat} ")).reversed());
        }
        self
    }

    /// Appends a reversed `" PAUSED "` badge to the right slot when `paused` is true.
    pub fn paused(self, paused: bool) -> Self {
        if paused { self.badge("PAUSED") } else { self }
    }

    /// Appends a reversed `" {label} "` badge to the right slot (empty ignored).
    pub fn badge(mut self, label: impl AsRef<str>) -> Self {
        let label = label.as_ref().trim();
        if !label.is_empty() {
            self.push_right_sep();
            self.right.push(Span::raw(format!(" {label} ")).reversed());
        }
        self
    }

    /// Appends plain status text to the right slot (inherits block style; empty ignored).
    pub fn status(mut self, text: impl AsRef<str>) -> Self {
        let text = text.as_ref().trim();
        if !text.is_empty() {
            self.push_right_sep();
            self.right.push(Span::raw(text.to_owned()));
        }
        self
    }

    /// Appends styled spans to the right slot (e.g. dual-core service status).
    pub fn spans(mut self, spans: impl IntoIterator<Item = Span<'a>>) -> Self {
        let spans: Vec<Span<'a>> = spans.into_iter().collect();
        if spans.iter().any(|span| !span.content.is_empty()) {
            self.push_right_sep();
            self.right.extend(spans);
        }
        self
    }

    /// Attaches left and right slots to `block`, omitting the left slot while a global notice is active.
    pub fn apply(self, mut block: Block<'a>) -> Block<'a> {
        if let Some(left) = self.left
            && !SUPPRESS_LEFT.with(Cell::get)
        {
            block = block.title_bottom(left);
        }
        if !self.right.is_empty() {
            let mut spans = Vec::with_capacity(self.right.len() + 2);
            spans.push(Span::raw(" "));
            spans.extend(self.right);
            spans.push(Span::raw(" "));
            block = block.title_bottom(Line::from(spans).right_aligned());
        }
        block
    }
}

/// Marks a global notice active during `f` so page-level `Footer::left` yields cleanly.
pub fn with_notice_guard<R>(active: bool, f: impl FnOnce() -> R) -> R {
    let prev = SUPPRESS_LEFT.with(|cell| cell.replace(active));
    let _guard = NoticeGuard(prev);
    f()
}

/// Renders a global transient notice into the bottom border of `area`, preserving corners and right state.
pub fn render_notice(f: &mut Frame, area: Rect, message: &str, style: Style) {
    let message = message.trim();
    if message.is_empty() || area.width < 4 || area.height == 0 {
        return;
    }
    let text = format!(" {message} ");
    let max_width = area.width.saturating_sub(2);
    let width = u16::try_from(text.width())
        .unwrap_or(u16::MAX)
        .min(max_width);
    let notice = Rect::new(area.x + 1, area.bottom() - 1, width, 1);
    f.render_widget(Clear, notice);
    f.render_widget(Paragraph::new(text).style(style), notice);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{
        Terminal,
        backend::TestBackend,
        style::{Color, Modifier},
    };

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
        let (row, mods) = render_bottom(60, 4, |f, area| {
            let block = Footer::new()
                .left("  | Testing...  ")
                .filter(Some("hk"))
                .paused(true)
                .status("delay")
                .apply(Block::bordered());
            f.render_widget(block, area);
        });

        assert!(row.starts_with("└ | Testing... ─"), "row: {row:?}");
        assert!(row.ends_with("─  / hk   PAUSED  delay ┘"), "row: {row:?}");

        let filter_start = col_of(&row, " / hk ");
        let filter_end = filter_start + " / hk ".chars().count();
        let paused_start = col_of(&row, " PAUSED ");
        let paused_end = paused_start + " PAUSED ".chars().count();
        let delay_start = col_of(&row, "delay");

        // Outer space before filter badge is not reversed.
        assert!(!mods[filter_start - 1].contains(Modifier::REVERSED));
        // Filter badge cells are reversed.
        for (i, m) in mods.iter().enumerate().take(filter_end).skip(filter_start) {
            assert!(
                m.contains(Modifier::REVERSED),
                "cell {i} should be reversed"
            );
        }
        // Single non-reversed separator between filter and PAUSED.
        assert_eq!(paused_start, filter_end + 1);
        assert!(!mods[filter_end].contains(Modifier::REVERSED));
        // PAUSED badge cells are reversed.
        for (i, m) in mods.iter().enumerate().take(paused_end).skip(paused_start) {
            assert!(
                m.contains(Modifier::REVERSED),
                "cell {i} should be reversed"
            );
        }
        // Separator and permanent status are not reversed.
        assert_eq!(delay_start, paused_end + 1);
        for (i, m) in mods.iter().enumerate().skip(paused_end) {
            assert!(
                !m.contains(Modifier::REVERSED),
                "cell {i} should not be reversed"
            );
        }
    }

    #[test]
    fn filter_preserves_leading_and_trailing_spaces_and_ignores_empty() {
        let (row, mods) = render_bottom(40, 4, |f, area| {
            let block = Footer::new()
                .left("   ")
                .filter(Some(" tcp "))
                .status("   ")
                .apply(Block::bordered());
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

        let (empty_row, _) = render_bottom(20, 4, |f, area| {
            let block = Footer::new()
                .filter(Some(""))
                .filter(None)
                .paused(false)
                .badge("   ")
                .spans([Span::raw("")])
                .apply(Block::bordered());
            f.render_widget(block, area);
        });
        assert_eq!(empty_row, format!("└{}┘", "─".repeat(18)));
    }

    #[test]
    fn spans_keep_custom_styles_and_outer_padding() {
        let mut terminal = Terminal::new(TestBackend::new(50, 4)).unwrap();
        terminal
            .draw(|f| {
                let block = Footer::new()
                    .spans([
                        Span::raw("► mihomo: active"),
                        Span::raw("   "),
                        Span::raw("sing-box: inactive").dark_gray(),
                    ])
                    .apply(Block::bordered());
                f.render_widget(block, f.area());
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let row: String = (0..50).map(|x| buf[(x, 3)].symbol()).collect();
        assert!(
            row.ends_with("─ ► mihomo: active   sing-box: inactive ┘"),
            "row: {row:?}"
        );
        // Trailing space before ┘ keeps default fg, while "inactive" keeps DarkGray.
        assert_eq!(buf[(48, 3)].fg, Color::Reset);
        assert_eq!(buf[(47, 3)].fg, Color::DarkGray);
    }

    #[test]
    fn notice_guard_suppresses_left_and_recovers_after_panic() {
        let (row, _) = render_bottom(50, 4, |f, area| {
            with_notice_guard(true, || {
                let block = Footer::new()
                    .left("very long error message from page")
                    .filter(Some("hk"))
                    .apply(Block::bordered());
                f.render_widget(block, area);
            });
            render_notice(f, area, "Copied", Style::new().fg(Color::Yellow));
        });

        assert!(row.starts_with("└ Copied ─"), "row: {row:?}");
        assert!(row.ends_with("─  / hk  ┘"), "row: {row:?}");
        assert!(
            !row.contains("error"),
            "suppressed left text must not leak residue: {row:?}"
        );

        let panicked = std::panic::catch_unwind(|| {
            with_notice_guard(true, || -> () {
                panic!("boom");
            });
        });
        assert!(panicked.is_err());

        // Guard must have reset SUPPRESS_LEFT even across a panic.
        let (after_panic, _) = render_bottom(30, 4, |f, area| {
            let block = Footer::new().left("recovered").apply(Block::bordered());
            f.render_widget(block, area);
        });
        assert!(
            after_panic.starts_with("└ recovered ─"),
            "row: {after_panic:?}"
        );
    }

    #[test]
    fn render_notice_handles_cjk_width_and_narrow_bounds() {
        let (row, _) = render_bottom(30, 4, |f, area| {
            f.render_widget(Block::bordered(), area);
            render_notice(f, area, "已复制", Style::new().fg(Color::Green));
        });
        // " 已复制 " occupies display width 8 (each CJK char spans 2 cells in Buffer),
        // leaving exactly 20 '─' cells and both corners intact.
        assert_eq!(row, format!("└ 已 复 制  {}┘", "─".repeat(20)));

        // Narrow terminal: clips within area.width - 2 and preserves both corners.
        let (narrow, _) = render_bottom(10, 4, |f, area| {
            f.render_widget(Block::bordered(), area);
            render_notice(f, area, "Profile saved (very long)", Style::default());
        });
        assert!(narrow.starts_with("└ Profile"));
        assert!(narrow.ends_with('┘'));

        // Tiny / zero areas skip without panicking or corrupting borders.
        for (w, h) in [(0, 0), (3, 3), (10, 0)] {
            let mut terminal = Terminal::new(TestBackend::new(w.max(1), h.max(1))).unwrap();
            terminal
                .draw(|f| {
                    render_notice(f, Rect::new(0, 0, w, h), "Copied", Style::default());
                })
                .unwrap();
        }
        let (tiny, _) = render_bottom(3, 3, |f, area| {
            f.render_widget(Block::bordered(), area);
            render_notice(f, area, "Copied", Style::default());
        });
        assert_eq!(tiny, "└─┘");
    }
}
