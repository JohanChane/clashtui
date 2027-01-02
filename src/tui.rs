mod app;
mod commands;
mod event;
mod input;
mod key;
mod monitor;
mod page;
mod popup;
mod signals;
mod tab;
mod term;
mod theme;
mod widget {
    pub(in crate::tui) mod filter;
    pub(in crate::tui) mod footer;
    pub(in crate::tui) mod help;
    pub(in crate::tui) mod which;
}

pub(in crate::tui) use ratatui::crossterm;

use key::Key;

pub(in crate::tui) fn spinner_char(frame: u8) -> char {
    const FRAMES: [char; 4] = ['|', '/', '-', '\\'];
    FRAMES[(frame as usize) % FRAMES.len()]
}

/// Initialize scripts, keymaps, and theme, then run the TUI event loop.
pub fn run() -> anyhow::Result<()> {
    let scripts = std::sync::Arc::new(crate::scripts::config::load(crate::config::CONFIG.root())?);
    let keymaps = app::load_keymaps()?;
    theme::Theme::load()?;
    app::App::serve(scripts, &keymaps)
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

#[cfg(test)]
pub(in crate::tui) struct TestUi {
    pub tx: event::UiTx,
    pub rx: event::UiRx,
    pub commands: commands::Commands,
    _coord: term::Coordinator,
}

#[cfg(test)]
impl TestUi {
    pub fn new() -> Self {
        Self::with_scripts(crate::scripts::ScriptConfig::test_config())
    }

    pub fn with_scripts(scripts: std::sync::Arc<crate::scripts::ScriptConfig>) -> Self {
        let (tx, rx) = event::UiBus::channel();
        let (_coord, client) = term::Coordinator::new(tx.clone());
        let commands = commands::Commands::new_for_test(scripts, tx.clone(), client);
        Self {
            tx,
            rx,
            commands,
            _coord,
        }
    }
}
