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

/// Initialize scripts, keymaps, and theme, then run the TUI event loop.
pub fn run() -> anyhow::Result<()> {
    let scripts = std::sync::Arc::new(crate::scripts::config::load(crate::config::root())?);
    key::load()?;
    theme::Theme::load()?;
    app::App::serve(scripts)
}
