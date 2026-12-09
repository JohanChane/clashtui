use super::dev::*;
use ratatui::{
    style::Stylize as _,
    text::{Line, Span},
    widgets::Paragraph,
};
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub struct Input {
    pub buffer: String,
    cursor: usize,
}

impl Msg for Input {
    type Result = String;

    fn match_key_event(&mut self, kv: &Key) -> Route {
        use ratatui::crossterm::event::KeyModifiers;
        if kv
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return Route::Keep;
        }
        match kv.code {
            KeyCode::Enter => return Route::Send,
            KeyCode::Esc => return Route::Drop,

            KeyCode::Char(ch) => self.enter_char(ch),
            KeyCode::Backspace => self.delete_char(),
            KeyCode::Delete => self.delete_char_inplace(),
            KeyCode::Left => self.move_cursor_left(),
            KeyCode::Right => self.move_cursor_right(),
            _ => {}
        }
        Route::Keep
    }

    fn handle_paste(&mut self, text: &str) {
        self.enter_str(text);
    }

    fn send(self, tx: Sender<Self::Result>) {
        let _ = tx.send(self.buffer);
    }

    fn render(&mut self, f: &mut Frame, area: Rect, block: Block, is_focused: bool) {
        let widget = {
            let byte_pos = self.byte_offset();
            let mut before = format!("{} ", self.buffer);
            let mut after = before.split_off(byte_pos);
            let cursor = after.remove(0);
            let prefix_width =
                UnicodeWidthStr::width(&self.buffer[..byte_pos]).min(u16::MAX as usize) as u16;
            Paragraph::new(Line::from_iter([
                Span::raw("> "),
                Span::raw(before),
                if is_focused {
                    Span::raw(cursor.to_string()).reversed()
                } else {
                    Span::raw(cursor.to_string())
                },
                Span::raw(after),
            ]))
            .block(block)
            .scroll((0, prefix_width.saturating_sub(area.width.saturating_sub(8))))
        };
        f.render_widget(widget, area);
    }

    fn size(&self) -> (u16, u16) {
        let width =
            UnicodeWidthStr::width(self.buffer.as_str()).clamp(10, u16::MAX as usize - 4) as u16;
        (width + 2, 1)
    }
}

impl Input {
    pub fn new() -> Self {
        Default::default()
    }
    pub fn with_title(self, title: String) -> MsgBuilder<Self> {
        MsgBuilder::new(self, title)
    }
    pub(in crate::tui) async fn prompt_filter(
        ui: &UiTx,
    ) -> Result<crate::tui::widget::filter::Filter, tokio::sync::oneshot::error::RecvError> {
        Self::new()
            .with_title("Filter".to_owned())
            .send(ui)
            .await
            .map(crate::tui::widget::filter::Filter::new)
    }
}

impl Input {
    fn byte_offset(&self) -> usize {
        self.buffer
            .char_indices()
            .nth(self.cursor)
            .map(|(i, _)| i)
            .unwrap_or(self.buffer.len())
    }

    fn delete_char(&mut self) {
        if self.cursor != 0 {
            self.buffer = self
                .buffer
                .char_indices()
                .enumerate()
                .filter_map(|(pos, (_, ch))| (pos != self.cursor - 1).then_some(ch))
                .collect();
            self.cursor = self.cursor.saturating_sub(1);
        }
    }
    fn delete_char_inplace(&mut self) {
        self.buffer = self
            .buffer
            .char_indices()
            .enumerate()
            .filter_map(|(pos, (_, ch))| (pos != self.cursor).then_some(ch))
            .collect();
    }
    fn enter_char(&mut self, ch: char) {
        let pos = self.byte_offset();
        self.buffer.insert(pos, ch);
        self.cursor = self.cursor.saturating_add(1);
    }
    fn enter_str(&mut self, text: &str) {
        let sanitized: String = text.chars().filter(|ch| !ch.is_control()).collect();
        if sanitized.is_empty() {
            return;
        }
        let pos = self.byte_offset();
        self.buffer.insert_str(pos, &sanitized);
        self.cursor = self.cursor.saturating_add(sanitized.chars().count());
    }
    fn move_cursor_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }
    fn move_cursor_right(&mut self) {
        self.cursor = self
            .cursor
            .saturating_add(1)
            .min(self.buffer.chars().count());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_cjk_insert_between_chars() {
        let mut inp = Input {
            buffer: "你好".into(),
            cursor: 1,
        };
        inp.enter_char('中');
        assert_eq!(inp.buffer, "你中好");
        assert_eq!(inp.cursor, 2);
    }

    #[test]
    fn input_cjk_insert_at_beginning() {
        let mut inp = Input {
            buffer: "你好".into(),
            cursor: 0,
        };
        inp.enter_char('啊');
        assert_eq!(inp.buffer, "啊你好");
        assert_eq!(inp.cursor, 1);
    }

    #[test]
    fn input_cjk_insert_at_end() {
        let mut inp = Input {
            buffer: "你好".into(),
            cursor: 2,
        };
        inp.enter_char('啊');
        assert_eq!(inp.buffer, "你好啊");
        assert_eq!(inp.cursor, 3);
    }

    #[test]
    fn input_move_cursor_right_with_cjk() {
        let mut inp = Input {
            buffer: "你好".into(),
            cursor: 1,
        };
        inp.move_cursor_right();
        assert_eq!(inp.cursor, 2);
        inp.move_cursor_right();
        assert_eq!(inp.cursor, 2);
    }

    #[test]
    fn input_cjk_delete_char() {
        let mut inp = Input {
            buffer: "你中好".into(),
            cursor: 2,
        };
        inp.delete_char();
        assert_eq!(inp.buffer, "你好");
        assert_eq!(inp.cursor, 1);
    }

    #[test]
    fn delete_key_removes_char_under_cursor_without_moving_cursor_back() {
        let mut inp = Input {
            buffer: "a中b".into(),
            cursor: 1,
        };
        assert!(matches!(
            inp.match_key_event(&KeyCode::Delete.into()),
            Route::Keep
        ));
        assert_eq!(inp.buffer, "ab");
        assert_eq!(inp.cursor, 1);

        assert!(matches!(
            inp.match_key_event(&KeyCode::Delete.into()),
            Route::Keep
        ));
        assert_eq!(inp.buffer, "a");
        assert_eq!(inp.cursor, 1);

        // At end of buffer, Delete is a no-op and cursor stays at end.
        assert!(matches!(
            inp.match_key_event(&KeyCode::Delete.into()),
            Route::Keep
        ));
        assert_eq!(inp.buffer, "a");
        assert_eq!(inp.cursor, 1);
    }

    #[test]
    fn control_and_alt_modified_chars_are_not_inserted() {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        let mut inp = Input::new();
        let ctrl_g: Key = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL).into();
        let alt_x: Key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT).into();
        let shift_a: Key = KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT).into();
        assert!(matches!(inp.match_key_event(&ctrl_g), Route::Keep));
        assert!(matches!(inp.match_key_event(&alt_x), Route::Keep));
        assert_eq!(inp.buffer, "");
        assert!(matches!(inp.match_key_event(&shift_a), Route::Keep));
        assert_eq!(inp.buffer, "A");
    }

    #[test]
    fn input_paste_strips_control_chars_and_inserts_at_cursor() {
        let mut inp = Input::new();
        inp.handle_paste("https://example.com/sub?a=1&b=2\r\n");
        assert_eq!(inp.buffer, "https://example.com/sub?a=1&b=2");
        assert_eq!(
            inp.cursor,
            "https://example.com/sub?a=1&b=2".chars().count()
        );

        let mut cjk = Input {
            buffer: "你好".into(),
            cursor: 1,
        };
        cjk.handle_paste("中国\t\n");
        assert_eq!(cjk.buffer, "你中国好");
        assert_eq!(cjk.cursor, 3);

        cjk.handle_paste("\r\n\t\x1b");
        assert_eq!(cjk.buffer, "你中国好");
        assert_eq!(cjk.cursor, 3);
    }
}
