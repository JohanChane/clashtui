use crate::tui::Key;
use ratatui::prelude::{Frame, Rect};
use ratatui::widgets::Block;
use tokio::sync::oneshot::Sender;

mod builder;
mod confirm;
mod fzf;
pub(crate) mod input;
mod select;
mod wrapper;

pub use builder::MsgBuilder;
pub use confirm::Confirm;
use wrapper::Prompt;
pub(in crate::tui) use wrapper::Wrapped;

mod dev {
    pub(super) use super::{Msg, MsgBuilder, PopupLayout, Route};
    pub(super) use crate::tui::Key;
    pub(in crate::tui) use crate::tui::bus::UiTx;
    pub use ratatui::crossterm::event::KeyCode;
    pub use ratatui::prelude::{Frame, Rect};
    pub use ratatui::widgets::Block;
    pub use tokio::sync::oneshot::Sender;
}

pub mod prelude {
    pub use super::confirm::Confirm;
    pub use super::fzf::FzfFinder;
    pub use super::input::Input;
    pub use super::select::SelectPopup;
}

pub enum Route {
    Keep,
    Send,
    Drop,
}

#[derive(Clone, Copy)]
pub enum PopupLayout {
    Centered,
    Fullscreen,
}

pub trait Msg {
    type Result;

    fn match_key_event(&mut self, kv: &Key) -> Route;
    fn handle_paste(&mut self, _text: &str) {}
    fn send(self, tx: Sender<Self::Result>);
    fn render(&mut self, f: &mut Frame, area: Rect, block: Block, is_focused: bool);
    fn layout(&self) -> PopupLayout {
        PopupLayout::Centered
    }
    /// (Width, Height) preferred by centered popups; fullscreen content uses the frame area.
    fn size(&self) -> (u16, u16) {
        (0, 0)
    }
    /// When true, any key immediately reaches `match_key_event` without wrapper `Tab` interception.
    fn dismiss_on_any_key(&self) -> bool {
        false
    }
}

#[derive(Default)]
pub struct PopUp {
    content: Vec<Wrapped>,
}

impl PopUp {
    pub fn check(&self) -> bool {
        !self.content.is_empty()
    }

    pub(in crate::tui) fn len(&self) -> usize {
        self.content.len()
    }

    pub(in crate::tui) fn push(&mut self, wrapped: Wrapped) {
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
        self.content.iter_mut().for_each(|c| c.render(f));
    }
}

struct Instance<C: Msg> {
    content: C,

    title: String,
    prompt: Option<Prompt>,
    is_focus_prompt: bool,

    tx: Sender<C::Result>,
}
