use crate::tui::key::{BindingView, Key, Keymaps, Scope};
use crate::tui::theme::Theme;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

#[derive(Default)]
pub(in crate::tui) struct HelpPanel {
    visible: bool,
    scroll: usize,
    max_scroll: usize,
    page_height: usize,
}

impl HelpPanel {
    pub fn is_active(&self) -> bool {
        self.visible
    }

    pub fn toggle(&mut self) {
        self.visible ^= true;
        self.scroll = 0;
    }

    pub fn dismiss(&mut self) {
        self.visible = false;
        self.scroll = 0;
    }

    pub fn handle_key_event(&mut self, key: &Key) {
        if !key.modifiers.is_empty() {
            self.dismiss();
            return;
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.scroll += 1,
            KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::PageDown => self.scroll += self.page_height.max(1),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(self.page_height.max(1)),
            KeyCode::Home => self.scroll = 0,
            KeyCode::End => self.scroll = self.max_scroll,
            _ => self.dismiss(),
        }
        self.scroll = self.scroll.min(self.max_scroll);
    }

    pub fn render<A>(
        &mut self,
        f: &mut ratatui::Frame,
        title: &str,
        maps: &Keymaps<A>,
        scope: Scope,
    ) {
        self.render_content(f, title, maps.page_bindings(scope), maps.global_bindings());
    }

    fn render_content<A>(
        &mut self,
        f: &mut ratatui::Frame,
        tab_title: &str,
        shortcuts: BindingView<'_, A>,
        global_shortcuts: BindingView<'_, A>,
    ) {
        let area = f.area();
        let width = area.width.min(HELP_WIDTH);
        let columns = |count| if count > 4 && width >= 70 { 2 } else { 1 };
        let tab_cols = columns(shortcuts.len());
        let global_cols = columns(global_shortcuts.len());
        let tab_rows = shortcuts.len().div_ceil(tab_cols).max(1);
        let global_rows = global_shortcuts.len().div_ceil(global_cols).max(1);
        let content_height = 1 // tab section header
            + tab_rows
            + 1 // blank separator
            + 1 // global section header
            + global_rows;
        let total_height = content_height + 2; // borders
        let height = total_height.min(usize::from(area.height)) as u16;
        let popup_area = Rect {
            x: area.x + (area.width - width) / 2,
            y: area.y + (area.height - height) / 2,
            width,
            height,
        };
        let theme = Theme::get();
        let mut block = Block::bordered()
            .title(" Help ")
            .title_alignment(Alignment::Left)
            .style(theme.text)
            .border_style(theme.border);
        let inner = block.inner(popup_area);
        self.page_height = usize::from(inner.height);
        self.max_scroll = content_height.saturating_sub(self.page_height);
        self.scroll = self.scroll.min(self.max_scroll);
        let footer = if self.max_scroll > 0 {
            format!(
                "↑↓/PgUp/PgDn scroll | Esc close | {}/{}",
                self.scroll + 1,
                self.max_scroll + 1
            )
        } else {
            "Esc close".to_owned()
        };
        block = super::footer::Footer::new()
            .right_text(footer)
            .apply(block, false);
        f.render_widget(Clear, popup_area);
        f.render_widget(block, popup_area);

        render_shortcut_section(
            f,
            inner,
            &format!("Tab Shortcuts — {tab_title}"),
            shortcuts,
            tab_cols,
            -(self.scroll as isize),
        );
        let global_start = 1 + tab_rows + 1;
        render_shortcut_section(
            f,
            inner,
            "Global Shortcuts",
            global_shortcuts,
            global_cols,
            global_start as isize - self.scroll as isize,
        );
    }
}

const HELP_WIDTH: u16 = 80;

fn render_shortcut_section<A>(
    f: &mut ratatui::Frame,
    area: Rect,
    title: &str,
    shortcuts: BindingView<'_, A>,
    cols: usize,
    first_row: isize,
) {
    let theme = Theme::get();
    if first_row >= 0 && first_row < area.height as isize {
        let header = Line::raw(title).style(theme.text).bold();
        f.render_widget(
            Paragraph::new(header),
            Rect {
                y: area.y + first_row as u16,
                height: 1,
                ..area
            },
        );
    }

    if shortcuts.is_empty() {
        return;
    }

    let items_per_col = shortcuts.len().div_ceil(cols);
    let body_start = first_row + 1;
    let first_visible = body_start.saturating_neg().max(0) as usize;
    let last_visible = items_per_col.min((area.height as isize - body_start).max(0) as usize);
    if first_visible >= last_visible {
        return;
    }
    let body_area = Rect {
        y: area.y + body_start.max(0) as u16,
        height: (last_visible - first_visible) as u16,
        ..area
    };

    let col_widths: Vec<_> = (0..cols)
        .map(|_| Constraint::Ratio(1, cols as u32))
        .collect();
    let col_areas = Layout::horizontal(&col_widths).split(body_area);

    for (col_idx, col_area) in col_areas.iter().enumerate().take(cols) {
        let lines: Vec<Line> = shortcuts
            .iter()
            .skip(col_idx * items_per_col + first_visible)
            .take(last_visible - first_visible)
            .map(|binding| {
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(binding.key_text.as_str(), theme.accent),
                    Span::raw("  "),
                    Span::styled(binding.desc.as_str(), theme.text),
                ])
            })
            .collect();

        f.render_widget(Paragraph::new(lines), *col_area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::key::{Document, KeySequence, ScopedAction, config::ResolvedBinding};
    use ratatui::{Terminal, backend::TestBackend};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Stub {
        Global,
        Page,
    }

    impl Document for Stub {
        fn get_doc(&self) -> &'static str {
            "Stub"
        }
    }

    impl ScopedAction for Stub {
        fn scope(self) -> Scope {
            match self {
                Self::Global => Scope::App,
                Self::Page => Scope::Proxies,
            }
        }
    }

    fn sample_maps() -> Keymaps<Stub> {
        let page = ('a'..='z')
            .map(|ch| ResolvedBinding {
                on: KeySequence::Single(ch.to_string().parse().unwrap()),
                action: Some(Stub::Page),
                desc: format!("Page action {ch}"),
            })
            .collect();
        let globals = (1..=15)
            .map(|n| ResolvedBinding {
                on: KeySequence::Single(format!("<F{n}>").parse().unwrap()),
                action: Some(Stub::Global),
                desc: format!("Global action {n}"),
            })
            .collect();
        Keymaps::from_bindings([(Scope::Proxies, page), (Scope::App, globals)].into()).unwrap()
    }

    fn screen(
        panel: &mut HelpPanel,
        width: u16,
        height: u16,
        page: BindingView<'_, Stub>,
        globals: BindingView<'_, Stub>,
    ) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|f| panel.render_content(f, "Proxies", page, globals))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    #[test]
    fn default_help_can_reveal_every_binding_in_an_80_by_24_terminal() {
        let maps = sample_maps();
        let page = maps.page_bindings(Scope::Proxies);
        let globals = maps.global_bindings();
        let mut panel = HelpPanel::default();
        panel.toggle();
        let mut seen = screen(&mut panel, 80, 24, page, globals);
        assert!(panel.max_scroll > 0);
        assert!(seen.contains("─ ↑↓/PgUp/PgDn scroll | Esc close | 1/"));
        assert!(seen.contains(" ┘"));
        while panel.scroll < panel.max_scroll {
            panel.handle_key_event(&"<Down>".parse().unwrap());
            seen.push_str(&screen(&mut panel, 80, 24, page, globals));
        }
        for binding in page.iter().chain(globals.iter()) {
            let key = &binding.key_text;
            let desc = &binding.desc;
            assert!(
                seen.contains(&format!(" {key}  {desc}")),
                "missing {key}: {desc}"
            );
        }
        assert!(panel.is_active());
        panel.handle_key_event(&"<Esc>".parse().unwrap());
        assert!(!panel.is_active());
        panel.toggle();
        assert_eq!(panel.scroll, 0);
    }

    #[test]
    fn narrow_help_scrolls_both_sections_and_clamps_after_resize() {
        let maps = sample_maps();
        let page = maps.page_bindings(Scope::Proxies);
        let globals = maps.global_bindings();
        let mut panel = HelpPanel::default();
        panel.toggle();
        let mut seen = screen(&mut panel, 40, 8, page, globals);
        while panel.scroll < panel.max_scroll {
            panel.handle_key_event(&"j".parse().unwrap());
            seen.push_str(&screen(&mut panel, 40, 8, page, globals));
        }
        for binding in page.iter().chain(globals.iter()) {
            let key = &binding.key_text;
            let desc = &binding.desc;
            assert!(
                seen.contains(&format!(" {key}  {desc}")),
                "missing {key}: {desc}"
            );
        }
        panel.handle_key_event(&"<Home>".parse().unwrap());
        assert_eq!(panel.scroll, 0);
        panel.handle_key_event(&"<PageDown>".parse().unwrap());
        assert_eq!(panel.scroll, panel.page_height);
        panel.handle_key_event(&"<PageUp>".parse().unwrap());
        assert_eq!(panel.scroll, 0);
        panel.handle_key_event(&"<End>".parse().unwrap());
        assert_eq!(panel.scroll, panel.max_scroll);
        let wide = screen(&mut panel, 100, 100, page, globals);
        assert_eq!(panel.scroll, 0);
        assert_eq!(panel.max_scroll, 0);
        assert!(wide.contains("─ Esc close ┘"));
        for (width, height) in [(0, 0), (1, 1), (2, 2), (3, 3), (10, 4)] {
            screen(&mut panel, width, height, page, globals);
        }
    }
}
