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
pub struct Footer<'a> {
    left: Option<Line<'a>>,
    right_groups: Vec<Vec<Span<'a>>>,
}

impl<'a> Footer<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn left(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.left = Some(Line::raw(format!(" {text} ")));
        }
        self
    }

    pub fn right_text(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.right_groups.push(vec![Span::raw(text)]);
        }
        self
    }

    pub fn right_spans(mut self, spans: Vec<Span<'a>>) -> Self {
        if !spans.is_empty() {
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
pub fn render_notice(f: &mut Frame, area: Rect, message: &str) {
    if area.height == 0 || area.width <= 2 || message.is_empty() {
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
    use ratatui::{Terminal, backend::TestBackend};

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
                    .right_text("3/10 conns")
                    .filter(&filter)
                    .paused(true)
                    .apply(Block::bordered().title("Connections"), true);
                f.render_widget(block, area);
                render_notice(f, area, "Copied");
            })
            .unwrap();

        let bottom: String = (0..60)
            .map(|x| terminal.backend().buffer()[(x, 4)].symbol())
            .collect();
        assert!(bottom.starts_with("└ Copied ─"));
        assert!(bottom.ends_with(" ┘"));
        assert!(!bottom.contains("Testing all"));
        assert!(bottom.contains("3/10 conns"));
        assert!(bottom.contains(" / hk "));
        assert!(bottom.contains(" PAUSED "));
    }

    #[test]
    fn render_notice_measures_unicode_width_without_touching_right_border() {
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
    }
}
