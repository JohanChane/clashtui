use crate::tui::Key;
use crate::tui::event::{PopupView, UiTx, WrappedPopup};
use crate::tui::theme::Theme;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout};
use ratatui::prelude::{Frame, Rect};
use ratatui::widgets::{Block, Clear, Paragraph};
use tokio::sync::oneshot::{Receiver, Sender, channel};
use unicode_width::UnicodeWidthStr;

mod confirm;
mod fzf;
pub(in crate::tui) mod input;
mod select;

pub(in crate::tui) use crate::tui::event::Route;
pub(in crate::tui) use confirm::Confirm;

mod dev {
    pub(super) use super::{Msg, MsgBuilder, PopupLayout, Route};
    pub(super) use crate::tui::Key;
    pub(in crate::tui) use crate::tui::event::UiTx;
    pub use ratatui::crossterm::event::KeyCode;
    pub use ratatui::prelude::{Frame, Rect};
    pub use ratatui::widgets::Block;
    pub use tokio::sync::oneshot::Sender;
}

pub(in crate::tui) mod prelude {
    pub(in crate::tui) use super::confirm::Confirm;
    pub(in crate::tui) use super::fzf::FzfFinder;
    pub(in crate::tui) use super::input::Input;
    pub(in crate::tui) use super::select::SelectPopup;
}

#[derive(Clone, Copy)]
pub(in crate::tui) enum PopupLayout {
    Centered,
    Fullscreen,
}

pub(in crate::tui) trait Msg {
    type Result;

    fn match_key_event(&mut self, kv: &Key) -> Route;
    fn handle_paste(&mut self, _text: &str) {}
    fn send(self, tx: Sender<Self::Result>);
    fn render(&mut self, f: &mut Frame, area: Rect, block: Block, is_focused: bool);
    fn layout(&self) -> PopupLayout {
        PopupLayout::Centered
    }
    /// `(Width, Height)` preferred by centered popups; fullscreen content uses the frame area.
    fn size(&self) -> (u16, u16) {
        (0, 0)
    }
    /// When true, any key immediately reaches `match_key_event` without wrapper `Tab` interception.
    fn dismiss_on_any_key(&self) -> bool {
        false
    }
    /// When true, render the centered modal border with the semantic error color.
    fn is_error(&self) -> bool {
        false
    }
}

pub(in crate::tui) struct MsgBuilder<C> {
    content: C,
    title: String,
    prompt: Option<String>,
}

impl<C: Msg<Result = R> + Send + 'static, R: Send + 'static> MsgBuilder<C> {
    pub fn new(content: C, title: String) -> Self {
        Self {
            content,
            title,
            prompt: None,
        }
    }

    pub fn with_prompt(self, prompt: String) -> Self {
        Self {
            prompt: Some(prompt),
            ..self
        }
    }

    pub fn send(self, ui: &UiTx) -> Receiver<R> {
        let (tx, rx) = channel();
        let cell = Instance {
            content: self.content,
            title: self.title,
            prompt: self.prompt.map(Prompt::new),
            is_focus_prompt: false,
            tx,
        };
        ui.popup(Box::new(cell));
        rx
    }
}

#[derive(Default)]
pub(in crate::tui) struct PopUp {
    content: Vec<WrappedPopup>,
}

impl PopUp {
    pub fn check(&self) -> bool {
        !self.content.is_empty()
    }

    pub fn len(&self) -> usize {
        self.content.len()
    }

    pub fn push(&mut self, wrapped: WrappedPopup) {
        self.content.push(wrapped);
    }

    pub fn handle_key_event(&mut self, kv: &Key) {
        if let Some(instance) = self.content.last_mut() {
            match instance.handle_key_event(kv) {
                Route::Keep => {}
                Route::Send => {
                    self.content.pop().unwrap().send();
                }
                Route::Drop => {
                    let _ = self.content.pop();
                }
            }
        }
    }

    pub fn handle_paste(&mut self, text: &str) {
        if let Some(instance) = self.content.last_mut() {
            instance.handle_paste(text);
        }
    }

    pub fn render(&mut self, f: &mut Frame) {
        let start = self
            .content
            .iter()
            .rposition(|c| c.is_fullscreen())
            .unwrap_or(0);
        for popup in &mut self.content[start..] {
            popup.render(f);
        }
    }
}

struct Instance<C: Msg> {
    content: C,
    title: String,
    prompt: Option<Prompt>,
    is_focus_prompt: bool,
    tx: Sender<C::Result>,
}

impl<C: Msg> PopupView for Instance<C> {
    fn handle_key_event(&mut self, kv: &Key) -> Route {
        if self.content.dismiss_on_any_key() {
            return self.content.match_key_event(kv);
        }
        if kv.is_ctrl_c() {
            return Route::Drop;
        }
        if matches!(kv.code, KeyCode::Tab) {
            self.is_focus_prompt = (!self.is_focus_prompt) && self.prompt.is_some();
            return Route::Keep;
        }
        if let Some(prompt) = self.prompt.as_mut()
            && self.is_focus_prompt
        {
            prompt.handle_key_event(kv)
        } else {
            self.content.match_key_event(kv)
        }
    }

    fn handle_paste(&mut self, text: &str) {
        if !(self.prompt.is_some() && self.is_focus_prompt) {
            self.content.handle_paste(text);
        }
    }

    fn render(&mut self, f: &mut Frame) {
        use ratatui::symbols::merge::MergeStrategy;
        let theme = Theme::get();
        let border_style = if self.content.is_error() {
            theme.error
        } else {
            theme.border
        };
        let layout = self.content.layout();
        let content_block = match layout {
            PopupLayout::Centered => Block::bordered(),
            PopupLayout::Fullscreen => Block::default(),
        }
        .style(theme.text)
        .border_style(border_style)
        .merge_borders(MergeStrategy::Exact);
        let base_block = content_block.clone().title(self.title.as_str());

        if let Some(prompt) = self.prompt.as_mut() {
            use ratatui::layout::Spacing::Overlap;
            debug_assert!(matches!(layout, PopupLayout::Centered));
            let (content_width, content_height) = self.content.size();
            let prompt_height = prompt.height();
            let prompt_text_w = prompt
                .prompt
                .lines()
                .map(|l| UnicodeWidthStr::width(l) as u16)
                .max()
                .unwrap_or(0);
            let title_w = UnicodeWidthStr::width(self.title.as_str()) as u16;
            let w = content_width.max(prompt_text_w).max(title_w).max(20);
            let h = content_height + prompt_height + 1;
            let area = calc_area_from(w, h, f.area());
            f.render_widget(Clear, area);

            let areas: [Rect; 2] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(2 + content_height)])
                    .spacing(Overlap(1))
                    .areas(area);

            prompt.render(f, areas[0], base_block);
            self.content
                .render(f, areas[1], content_block, !self.is_focus_prompt);
        } else {
            let area = match layout {
                PopupLayout::Centered => {
                    let (width, height) = self.content.size();
                    let title_w = UnicodeWidthStr::width(self.title.as_str()) as u16;
                    calc_area_from(width.max(title_w).max(20), height, f.area())
                }
                PopupLayout::Fullscreen => f.area(),
            };
            f.render_widget(Clear, area);
            self.content.render(f, area, base_block, true);
        }
    }

    fn is_fullscreen(&self) -> bool {
        matches!(self.content.layout(), PopupLayout::Fullscreen)
    }

    fn send(self: Box<Self>) {
        self.content.send(self.tx);
    }
}

struct Prompt {
    prompt: String,
    offset: (u16, u16),
}

impl Prompt {
    fn new(prompt: String) -> Self {
        Self {
            prompt,
            offset: (0, 0),
        }
    }

    fn handle_key_event(&mut self, kv: &Key) -> Route {
        match kv.code {
            KeyCode::Up => self.offset.0 = self.offset.0.saturating_sub(1),
            KeyCode::Down => self.offset.0 += 1,
            KeyCode::Left => self.offset.1 = self.offset.1.saturating_sub(1),
            KeyCode::Right => self.offset.1 += 1,
            KeyCode::Esc => return Route::Drop,
            _ => {}
        }
        Route::Keep
    }

    fn render(&mut self, f: &mut Frame, area: Rect, block: Block) {
        let widget = Paragraph::new(self.prompt.as_str())
            .block(block)
            .scroll(self.offset);
        f.render_widget(&widget, area);
    }

    fn height(&self) -> u16 {
        self.prompt.lines().count() as u16
    }
}

fn calc_area_from(dialog_width: u16, dialog_height: u16, area: Rect) -> Rect {
    let dialog_width = (dialog_width + 2).max(30).min(area.width.saturating_sub(4));
    let dialog_height = (dialog_height + 2)
        .max(3)
        .min(area.height.saturating_sub(6));

    let width = Constraint::Length(dialog_width);
    let height = Constraint::Length(dialog_height);

    let tmp = Layout::vertical([Constraint::Min(0), height, Constraint::Min(0)]).split(area);
    Layout::horizontal([Constraint::Min(0), width, Constraint::Min(0)]).split(tmp[1])[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::event::{UiBus, UiMsg};
    use crate::tui::popup::prelude::{FzfFinder, Input};
    use ratatui::{Terminal, backend::TestBackend};
    use tokio::sync::oneshot;

    fn instance<C: Msg>(content: C) -> Instance<C> {
        let (tx, _rx) = oneshot::channel();
        Instance {
            content,
            title: "Find Proxy".into(),
            prompt: None,
            is_focus_prompt: false,
            tx,
        }
    }

    fn draw<C: Msg>(popup: &mut Instance<C>, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                let area = frame.area();
                for y in area.y..area.bottom() {
                    frame.render_widget(
                        Paragraph::new("X".repeat(width as usize)),
                        Rect::new(0, y, width, 1),
                    );
                }
                popup.render(frame);
            })
            .unwrap();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn finder_covers_the_frame_and_anchors_results_above_the_input() {
        let mut popup = instance(FzfFinder::new(vec!["alpha".into(), "beta".into()]));
        let rows = draw(&mut popup, 40, 10);
        assert!(!rows.join("\n").contains('X'));
        assert_eq!(rows[6].trim(), "beta");
        assert_eq!(rows[7].trim(), "> alpha");
        assert!(rows[8].contains("Find Proxy"));
        assert!(rows[8].contains("2/2"));
        assert_eq!(rows[9].trim(), ">");

        let rows = draw(&mut popup, 24, 5);
        assert_eq!(rows[1].trim(), "beta");
        assert_eq!(rows[2].trim(), "> alpha");
        assert_eq!(rows[4].trim(), ">");

        popup.handle_key_event(&KeyCode::Char('0').into());
        let rows = draw(&mut popup, 40, 10);
        assert_eq!(rows[7].trim(), "No matches");
        assert!(rows[8].contains("0/2"));
        assert_eq!(rows[9].trim(), "> 0");
        assert!(!rows.join("\n").contains("alpha"));
    }

    #[test]
    fn finder_keeps_the_selection_visible_when_scrolling_and_resizing() {
        let mut popup = instance(FzfFinder::new(
            (0..20).map(|i| format!("node-{i:02}")).collect(),
        ));
        for _ in 0..15 {
            popup.handle_key_event(&KeyCode::Up.into());
        }
        for (width, height) in [(40, 10), (24, 5), (60, 20)] {
            let rows = draw(&mut popup, width, height);
            assert!(rows.iter().any(|row| row.trim() == "> node-15"));
            assert_eq!(rows.last().unwrap().trim(), ">");
        }
        for (width, height) in [(1, 1), (2, 2), (0, 0)] {
            draw(&mut popup, width, height);
        }
    }

    #[test]
    fn ordinary_input_stays_centered_with_its_prompt() {
        let mut popup = instance(Input::new());
        popup.prompt = Some(Prompt::new("Enter a value".into()));
        let rows = draw(&mut popup, 60, 20);
        assert!(rows[0].chars().all(|ch| ch == 'X'));
        assert!(rows[19].chars().all(|ch| ch == 'X'));
        assert!(rows.iter().any(|row| row.contains("Enter a value")));
        assert!(rows.iter().any(|row| row.contains("Find Proxy")));
    }

    #[test]
    fn dismiss_any_confirm_closes_on_tab_even_with_prompt() {
        let builder = Confirm::dismiss_any("Traffic".into()).with_prompt("Line 1\nLine 2".into());
        let (ui, mut rx) = UiBus::channel();
        let _recv = builder.send(&ui);
        let UiMsg::Popup(mut wrapped) = rx.try_recv().unwrap() else {
            panic!("expected popup message");
        };
        assert!(matches!(
            wrapped.handle_key_event(&KeyCode::Tab.into()),
            Route::Send
        ));
    }

    #[test]
    fn cjk_prompt_uses_display_width_instead_of_byte_length() {
        let mut popup = instance(Input::new());
        popup.title = "标题".into();
        // 15 CJK chars = 30 display columns (45 bytes).
        popup.prompt = Some(Prompt::new("中文测试文本提示内容共十五字".into()));
        let rows = draw(&mut popup, 80, 20);
        let top_border = rows
            .iter()
            .find(|r| r.contains('┌') && r.contains('┐'))
            .unwrap();
        let left = top_border.chars().position(|c| c == '┌').unwrap();
        let right = top_border.chars().position(|c| c == '┐').unwrap();
        let box_width = right - left + 1;
        assert!(
            box_width <= 34,
            "expected CJK box width <= 34, got {box_width}"
        );
    }

    #[test]
    fn paste_targets_input_unless_prompt_is_focused() {
        let mut popup = instance(Input::new());
        popup.prompt = Some(Prompt::new("Enter a value".into()));

        popup.handle_paste("https://a.test\n");
        assert_eq!(popup.content.buffer, "https://a.test");

        popup.handle_key_event(&KeyCode::Tab.into());
        popup.handle_paste("ignored");
        assert_eq!(popup.content.buffer, "https://a.test");
    }

    #[test]
    fn error_confirm_renders_with_semantic_error_border() {
        let border_fg_of = |mut wrapped: WrappedPopup| {
            let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();
            terminal.draw(|frame| wrapped.render(frame)).unwrap();
            let buf = terminal.backend().buffer();
            (0..10)
                .flat_map(|y| (0..40).map(move |x| (x, y)))
                .find(|&(x, y)| buf[(x, y)].symbol() == "┌")
                .and_then(|(x, y)| buf[(x, y)].fg.into())
        };

        let (ui, mut rx) = UiBus::channel();
        let _ok = Confirm::title("Notice".into())
            .with_prompt("Saved".into())
            .send(&ui);
        let UiMsg::Popup(normal_popup) = rx.try_recv().unwrap() else {
            panic!("expected normal popup");
        };
        Confirm::err(&ui, "boom");
        let UiMsg::Popup(err_popup) = rx.try_recv().unwrap() else {
            panic!("expected error popup");
        };

        let theme = Theme::get();
        assert_eq!(border_fg_of(normal_popup), theme.border.fg);
        assert_eq!(border_fg_of(err_popup), theme.error.fg);
    }
}
