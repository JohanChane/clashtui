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

pub(in crate::tui) use ratatui::crossterm;

use key::Key;

/// Initialize scripts, keymaps, and theme, then run the TUI event loop.
pub fn run() -> anyhow::Result<()> {
    let scripts = std::sync::Arc::new(crate::scripts::config::load(crate::config::CONFIG.root())?);
    key::load()?;
    theme::Theme::load()?;
    app::App::serve(scripts)
}

#[cfg(test)]
pub(in crate::tui) fn buffer_text(
    terminal: &ratatui::Terminal<ratatui::backend::TestBackend>,
) -> String {
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
pub(in crate::tui) fn buffer_row(
    terminal: &ratatui::Terminal<ratatui::backend::TestBackend>,
    y: u16,
) -> String {
    let buffer = terminal.backend().buffer();
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol())
        .collect()
}
