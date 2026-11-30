use crate::tui::Key;
use ratatui::prelude::{Frame, Rect};
use ratatui::widgets::Block;
use std::sync::{LazyLock, Mutex, mpsc};
use tokio::sync::oneshot::Sender;

mod builder;
mod confirm;
mod fzf;
pub(crate) mod input;
mod wrapper;

pub use builder::MsgBuilder;
pub use confirm::Confirm;
use wrapper::{Prompt, Wrapped};

mod dev {
    pub(super) use super::{Msg, MsgBuilder, PopupLayout, Route};
    pub(super) use crate::tui::Key;
    pub use crossterm::event::KeyCode;
    pub use ratatui::prelude::{Frame, Rect};
    pub use ratatui::widgets::Block;
    pub use tokio::sync::oneshot::Sender;
}

pub mod prelude {
    pub use super::confirm::Confirm;
    pub use super::fzf::FzfFinder;
    pub use super::input::Input;
}

static PAIR: LazyLock<(mpsc::Sender<Wrapped>, Mutex<mpsc::Receiver<Wrapped>>)> =
    LazyLock::new(|| {
        let (tx, rx) = mpsc::channel();
        (tx, rx.into())
    });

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
    fn send(self, tx: Sender<Self::Result>);
    fn render(&mut self, f: &mut Frame, area: Rect, block: Block, is_focused: bool);
    fn layout(&self) -> PopupLayout {
        PopupLayout::Centered
    }
    /// (Width, Height) preferred by centered popups; fullscreen content uses the frame area.
    fn size(&self) -> (u16, u16) {
        (0, 0)
    }
}

#[derive(Default)]
pub struct PopUp {
    content: Vec<Wrapped>,
}

impl PopUp {
    pub fn check(&mut self) -> bool {
        !self.content.is_empty()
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

    pub fn render(&mut self, f: &mut Frame) {
        self.content.iter_mut().for_each(|c| c.render(f));
    }

    pub fn sync(&mut self) {
        while let Ok(content) = PAIR.1.lock().unwrap().try_recv() {
            self.content.push(content);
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
