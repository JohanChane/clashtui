mod handoff;
mod sync;
#[cfg(test)]
mod tests;

use anyhow::Result;
use ratatui::crossterm;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::watch;

pub(in crate::tui) use handoff::{Coordinator, TerminalClient};
pub(in crate::tui) use sync::{FrameSink, SyncTerminal};

pub(super) mod raw_mode {
    use super::crossterm;
    #[cfg(unix)]
    use ratatui::crossterm::event::{
        DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    };
    use ratatui::crossterm::terminal::{
        EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
    };
    use std::io::Write;
    #[cfg(unix)]
    use std::sync::atomic::{AtomicBool, Ordering};

    #[cfg(unix)]
    static KITTY_KEYBOARD_ENABLED: AtomicBool = AtomicBool::new(false);

    #[cfg(any(unix, test))]
    pub(super) fn should_enable_kitty_keyboard_with(
        get_env: impl Fn(&str) -> Option<std::ffi::OsString>,
    ) -> bool {
        // 1. Do not emit extended CSI sequences on dumb terminals.
        if get_env("TERM").is_some_and(|t| t == "dumb") {
            return false;
        }
        // 2. herdr already manages the host Kitty keyboard protocol (31u) and IME text
        //    translation; pushing 1u from an inner pane flips the outer terminal between 31u and 1u.
        if get_env("HERDR_PANE_ID").is_some()
            || get_env("HERDR_SESSION").is_some()
            || get_env("HERDR_SOCKET_PATH").is_some()
        {
            return false;
        }
        true
    }

    #[cfg(unix)]
    fn should_enable_kitty_keyboard() -> bool {
        should_enable_kitty_keyboard_with(|key| std::env::var_os(key))
    }

    pub fn setup() -> Result<(), std::io::Error> {
        enable_raw_mode()?;
        let res = (|| -> std::io::Result<()> {
            let mut out = std::io::stdout().lock();
            crossterm::queue!(out, EnterAlternateScreen, crossterm::cursor::Hide)?;
            // Crossterm's Windows backend rejects keyboard enhancement commands and does not parse
            // bracketed paste events from Win32 console input records.
            #[cfg(unix)]
            {
                if should_enable_kitty_keyboard() {
                    crossterm::queue!(
                        out,
                        PushKeyboardEnhancementFlags(
                            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                        )
                    )?;
                    KITTY_KEYBOARD_ENABLED.store(true, Ordering::Release);
                } else {
                    KITTY_KEYBOARD_ENABLED.store(false, Ordering::Release);
                }
                crossterm::queue!(out, EnableBracketedPaste)?;
            }
            out.flush()
        })();
        if res.is_err() {
            #[cfg(unix)]
            KITTY_KEYBOARD_ENABLED.store(false, Ordering::Release);
            let _ = disable_raw_mode();
        }
        res
    }

    pub fn restore() -> Result<(), std::io::Error> {
        let flush_res = (|| -> std::io::Result<()> {
            let mut out = std::io::stdout().lock();
            #[cfg(unix)]
            {
                crossterm::queue!(out, DisableBracketedPaste)?;
                if KITTY_KEYBOARD_ENABLED.swap(false, Ordering::AcqRel) {
                    crossterm::queue!(out, PopKeyboardEnhancementFlags)?;
                }
            }
            crossterm::queue!(out, LeaveAlternateScreen, crossterm::cursor::Show)?;
            out.flush()
        })();
        let raw_res = disable_raw_mode();
        flush_res.and(raw_res)
    }

    pub fn set_panic_hook() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let original_hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |panic| {
                let _ = restore();
                log::error!("TUI panicked: {panic}");
                original_hook(panic);
            }));
        });
    }
}

pub(in crate::tui) fn is_io_terminal_disconnected(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::BrokenPipe
    ) {
        return true;
    }
    #[cfg(unix)]
    if let Some(code) = err.raw_os_error()
        && matches!(
            code,
            libc::EIO | libc::ENXIO | libc::ENODEV | libc::ENOTTY | libc::EBADF
        )
    {
        return true;
    }
    #[cfg(windows)]
    if let Some(code) = err.raw_os_error()
        && matches!(code, 6 | 109 | 233)
    {
        return true;
    }
    false
}

fn is_io_startup_terminal_disconnected(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::BrokenPipe
    ) {
        return true;
    }
    #[cfg(unix)]
    if let Some(code) = err.raw_os_error() {
        if matches!(code, libc::EIO | libc::ENODEV) {
            return true;
        }
        if matches!(code, libc::ENXIO | libc::ENOTTY | libc::EBADF) {
            return stdin_was_tty();
        }
    }
    #[cfg(windows)]
    if let Some(code) = err.raw_os_error()
        && matches!(code, 109 | 233)
    {
        return true;
    }
    false
}

#[cfg(unix)]
fn stdin_was_tty() -> bool {
    use nix::errno::Errno;
    match nix::sys::termios::tcgetattr(std::io::stdin()) {
        Ok(_) | Err(Errno::EIO | Errno::ENXIO | Errno::ENODEV) => true,
        Err(_) => false,
    }
}

fn any_io_cause(err: &anyhow::Error, pred: fn(&std::io::Error) -> bool) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .or_else(|| {
                cause
                    .downcast_ref::<crate::stdio::StdoutError>()
                    .map(|e| &e.0)
            })
            .is_some_and(pred)
    })
}

pub(in crate::tui) fn is_startup_terminal_disconnected(err: &anyhow::Error) -> bool {
    any_io_cause(err, is_io_startup_terminal_disconnected)
}

pub(in crate::tui) fn is_terminal_disconnected(err: &anyhow::Error) -> bool {
    any_io_cause(err, is_io_terminal_disconnected)
}

/// RAII guard for the TUI raw-mode + alternate-screen session.
/// Guarantees terminal restoration on normal exit, `Err` return, or panic.
pub(in crate::tui) struct TerminalSession {
    restored: bool,
}

impl TerminalSession {
    pub fn enter() -> Result<Self> {
        raw_mode::setup()?;
        raw_mode::set_panic_hook();
        Ok(Self { restored: false })
    }

    pub fn restore(&mut self) -> Result<()> {
        if !self.restored {
            self.restored = true;
            raw_mode::restore()?;
        }
        Ok(())
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        if !self.restored {
            self.restored = true;
            let _ = raw_mode::restore();
        }
    }
}

struct CancelInner {
    flag: Arc<AtomicBool>,
    watch: watch::Sender<bool>,
}

/// Shared cancellation token used across `Commands`, `Signals`, and terminal handoffs.
#[derive(Clone)]
pub(in crate::tui) struct CancelToken(Arc<CancelInner>);

impl CancelToken {
    pub fn new() -> Self {
        let (watch, _) = watch::channel(false);
        Self(Arc::new(CancelInner {
            flag: Arc::new(AtomicBool::new(false)),
            watch,
        }))
    }

    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0.flag)
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.flag.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.0.flag.store(true, Ordering::Release);
        self.notify();
    }

    /// Propagate an external update to `flag()` (e.g., from the signal router) to async waiters.
    pub fn notify(&self) {
        self.0.watch.send_replace(self.is_cancelled());
    }

    pub fn reset(&self) {
        let shutdown = crate::command::shutdown_requested();
        self.0.flag.store(shutdown, Ordering::Release);
        self.0.watch.send_replace(shutdown);
    }

    pub async fn cancelled(&self) {
        let mut rx = self.0.watch.subscribe();
        let _ = rx.wait_for(|&cancelled| cancelled).await;
    }
}
