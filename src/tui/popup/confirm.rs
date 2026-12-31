use super::dev::*;
use ratatui::{style::Stylize, text::Span, widgets::Paragraph};

/// Used to display message without reply
pub(in crate::tui) struct Confirm {
    dismiss_on_any_key: bool,
    is_error: bool,
}

impl Confirm {
    pub fn title(title: String) -> MsgBuilder<Self> {
        MsgBuilder::new(
            Self {
                dismiss_on_any_key: false,
                is_error: false,
            },
            title,
        )
    }
    pub fn dismiss_any(title: String) -> MsgBuilder<Self> {
        MsgBuilder::new(
            Self {
                dismiss_on_any_key: true,
                is_error: false,
            },
            title,
        )
    }
    pub(in crate::tui) fn err(ui: &UiTx, e: impl std::fmt::Display) {
        MsgBuilder::new(
            Self {
                dismiss_on_any_key: false,
                is_error: true,
            },
            "Error".to_owned(),
        )
        .with_prompt(e.to_string())
        .send(ui);
    }
}

impl Msg for Confirm {
    type Result = ();

    fn match_key_event(&mut self, kv: &Key) -> Route {
        if self.dismiss_on_any_key {
            return Route::Send;
        }
        if matches!(kv.code, KeyCode::Enter | KeyCode::Char(' ')) {
            Route::Send
        } else if matches!(kv.code, KeyCode::Esc) {
            Route::Drop
        } else {
            Route::Keep
        }
    }

    fn send(self, tx: Sender<Self::Result>) {
        let _ = tx.send(());
    }

    fn render(&mut self, f: &mut Frame, area: Rect, block: Block, is_focused: bool) {
        let widget = Paragraph::new(if is_focused {
            Span::raw("OK").reversed()
        } else {
            Span::raw("OK")
        })
        .centered()
        .block(block);
        f.render_widget(widget, area);
    }

    fn size(&self) -> (u16, u16) {
        (20, 1)
    }

    fn dismiss_on_any_key(&self) -> bool {
        self.dismiss_on_any_key
    }

    fn is_error(&self) -> bool {
        self.is_error
    }
}
