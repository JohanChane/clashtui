#[macro_use]
mod key;
mod app;
mod bus;
pub(crate) mod commands;
mod event;
mod input;
mod monitor;
mod ops;
mod page;
mod popup;
mod signals;
mod tab;
mod term;
mod theme;
mod utils;
mod widget;

use key::Key;

/// Initialize keymaps, theme, and terminal session, then run the TUI event loop.
/// `TerminalSession` guarantees terminal restoration on normal exit, `Err`, or panic.
pub fn run() -> anyhow::Result<()> {
    key::load()?;
    theme::Theme::load();
    let mut session = term::TerminalSession::enter()?;
    let serve_res = app::App::serve();
    let restore_res = session.restore();
    serve_res?;
    restore_res
}
