use super::event::{LeaseReply, LeaseRequest, UiTx};
use super::input::InputReader;
use crate::command::{CommandError, CommandResult};
use anyhow::{Context, Result};
use ratatui::crossterm;
use std::{
    io::Write,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::{oneshot, watch};

mod raw_mode {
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

pub(in crate::tui) fn is_startup_terminal_disconnected(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .or_else(|| {
                cause
                    .downcast_ref::<crate::stdio::StdoutError>()
                    .map(|e| &e.0)
            })
            .is_some_and(is_io_startup_terminal_disconnected)
    })
}

pub(in crate::tui) fn is_terminal_disconnected(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .or_else(|| {
                cause
                    .downcast_ref::<crate::stdio::StdoutError>()
                    .map(|e| &e.0)
            })
            .is_some_and(is_io_terminal_disconnected)
    })
}

const INITIAL_FRAME_CAPACITY: usize = 16 * 1024;

pub(in crate::tui) trait FrameSink {
    fn write_chunk(&mut self, data: &[u8]) -> std::io::Result<()>;
}

pub(in crate::tui) struct StdoutSink;

impl FrameSink for StdoutSink {
    fn write_chunk(&mut self, data: &[u8]) -> std::io::Result<()> {
        let mut out = std::io::stdout().lock();
        out.write_all(data)?;
        out.flush()
    }
}

struct FrameBuffer<S> {
    buf: Vec<u8>,
    syncing: bool,
    closed: bool,
    sink: S,
}

struct FrameWriter<S> {
    state: Arc<Mutex<FrameBuffer<S>>>,
}

impl<S: FrameSink> Write for FrameWriter<S> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.closed {
            return Ok(data.len());
        }
        guard.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.closed || guard.syncing || guard.buf.is_empty() {
            return Ok(());
        }
        let state = &mut *guard;
        let res = state.sink.write_chunk(&state.buf);
        state.buf.clear();
        res
    }
}

struct SyncFrameGuard<'a, S> {
    state: &'a Mutex<FrameBuffer<S>>,
    active: bool,
}

impl<S> Drop for SyncFrameGuard<'_, S> {
    fn drop(&mut self) {
        if self.active {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.syncing = false;
            guard.buf.clear();
        }
    }
}

/// Synchronized full-frame terminal wrapper using DEC Mode 2026 (`?2026h` / `?2026l`).
/// Buffers each frame in memory and suppresses intermediate `CrosstermBackend` flushes
/// so every frame is emitted in a single `write_all` + `flush`.
pub(in crate::tui) struct SyncTerminal<S: FrameSink = StdoutSink> {
    terminal: ratatui::Terminal<ratatui::backend::CrosstermBackend<FrameWriter<S>>>,
    state: Arc<Mutex<FrameBuffer<S>>>,
}

impl SyncTerminal<StdoutSink> {
    pub(in crate::tui) fn new() -> std::io::Result<Self> {
        Self::from_parts(StdoutSink, ratatui::Viewport::Fullscreen)
    }
}

impl<S: FrameSink> SyncTerminal<S> {
    fn from_parts(sink: S, viewport: ratatui::Viewport) -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(FrameBuffer {
            buf: Vec::with_capacity(INITIAL_FRAME_CAPACITY),
            syncing: false,
            closed: false,
            sink,
        }));
        let backend = ratatui::backend::CrosstermBackend::new(FrameWriter {
            state: Arc::clone(&state),
        });
        let terminal =
            ratatui::Terminal::with_options(backend, ratatui::TerminalOptions { viewport })?;
        Ok(Self { terminal, state })
    }

    #[cfg(test)]
    pub(in crate::tui) fn with_fixed_viewport(
        sink: S,
        width: u16,
        height: u16,
    ) -> std::io::Result<Self> {
        Self::from_parts(
            sink,
            ratatui::Viewport::Fixed(ratatui::layout::Rect::new(0, 0, width, height)),
        )
    }

    pub(in crate::tui) fn draw(
        &mut self,
        render: impl FnOnce(&mut ratatui::Frame),
    ) -> std::io::Result<()> {
        self.try_draw(|frame| {
            render(frame);
            Ok::<(), std::io::Error>(())
        })
    }

    pub(in crate::tui) fn try_draw<E>(
        &mut self,
        render: impl FnOnce(&mut ratatui::Frame) -> std::result::Result<(), E>,
    ) -> std::io::Result<()>
    where
        E: Into<std::io::Error>,
    {
        {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.buf.clear();
            guard.syncing = true;
            if let Err(err) =
                crossterm::queue!(&mut guard.buf, crossterm::terminal::BeginSynchronizedUpdate)
            {
                guard.syncing = false;
                guard.buf.clear();
                return Err(err);
            }
        }

        let mut sync_guard = SyncFrameGuard {
            state: &self.state,
            active: true,
        };

        self.terminal.try_draw(render)?;

        sync_guard.active = false;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let append_res =
            crossterm::queue!(&mut guard.buf, crossterm::terminal::EndSynchronizedUpdate);
        guard.syncing = false;
        if let Err(err) = append_res {
            guard.buf.clear();
            return Err(err);
        }
        let state = &mut *guard;
        let write_res = state.sink.write_chunk(&state.buf);
        state.buf.clear();
        write_res
    }

    pub(in crate::tui) fn autoresize(&mut self) -> std::io::Result<()> {
        self.terminal.autoresize()
    }

    pub(in crate::tui) fn clear(&mut self) -> std::io::Result<()> {
        self.terminal.clear()
    }
}

impl<S: FrameSink> Drop for SyncTerminal<S> {
    fn drop(&mut self) {
        // Close the sink before `ratatui::Terminal::drop` runs: `Terminal::drop` calls
        // `show_cursor()` and prints to `stderr` via `std::eprintln!` on error, which
        // would panic and abort when the PTY is gone (`EIO`). Cursor restoration is
        // handled centrally by `TerminalSession::restore`.
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.closed = true;
        guard.syncing = false;
        guard.buf.clear();
    }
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

/// Preserve normal terminal modes across external programs, including programs
/// interrupted after they changed echo or console input processing.
#[derive(Clone)]
struct TerminalState {
    #[cfg(unix)]
    state: libc::termios,
    #[cfg(windows)]
    modes: Vec<(isize, u32)>,
}

impl TerminalState {
    fn capture() -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            let state = libc::termios::from(nix::sys::termios::tcgetattr(std::io::stdin())?);
            Ok(Self { state })
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Console::{
                GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
            };
            let mut modes = Vec::new();
            for kind in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE] {
                let handle = unsafe { GetStdHandle(kind) };
                let mut mode = 0;
                if unsafe { GetConsoleMode(handle, &mut mode) } == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                modes.push((handle as isize, mode));
            }
            Ok(Self { modes })
        }
    }

    fn restore(&self) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            let termios = nix::sys::termios::Termios::from(self.state);
            nix::sys::termios::tcsetattr(
                std::io::stdin(),
                nix::sys::termios::SetArg::TCSANOW,
                &termios,
            )?;
        }
        #[cfg(windows)]
        for (handle, mode) in &self.modes {
            if unsafe {
                windows_sys::Win32::System::Console::SetConsoleMode(
                    *handle as windows_sys::Win32::Foundation::HANDLE,
                    *mode,
                )
            } == 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

/// Clonable handle passed to `Commands` to request exclusive terminal leases.
#[derive(Clone)]
pub(in crate::tui) struct TerminalClient {
    tx: UiTx,
    lock: Arc<Mutex<()>>,
    closed: Arc<AtomicBool>,
}

impl TerminalClient {
    pub fn with_terminal<T>(
        &self,
        cancel: &CancelToken,
        pause_on_ok: impl FnOnce(&T) -> bool,
        job: impl FnOnce() -> CommandResult<T>,
    ) -> CommandResult<T> {
        let lease = self.acquire(cancel)?;
        if cancel.is_cancelled() {
            return Err(CommandError::cancelled());
        }
        let result = job();
        if let Err(error) = (lease.restore_modes)() {
            return Err(match result {
                Err(original) => original.with_cleanup(error),
                Ok(_) => CommandError::io(error),
            });
        }
        if let Err(error) = &result {
            let _ = errln!("{error}");
        }
        if should_pause(
            &result,
            pause_on_ok,
            cancel.is_cancelled(),
            crate::command::shutdown_requested(),
        ) {
            let _ = outln!("Press Enter to return to clashtui...");
            if let Err(error) = wait_for_enter(cancel) {
                return Err(match result {
                    Err(original) => original.with_cleanup(error),
                    Ok(_) => CommandError::io(error),
                });
            }
        }
        drop(lease);
        result
    }

    fn acquire(&self, cancel: &CancelToken) -> CommandResult<TerminalLease> {
        if cancel.is_cancelled() || self.closed.load(Ordering::Acquire) {
            return Err(CommandError::cancelled());
        }
        let _guard = match self.lock.try_lock() {
            Ok(lock) => lock,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err(CommandError::io(anyhow::anyhow!(
                    "Another terminal operation is running"
                )));
            }
        };
        let reply = LeaseReply::new();
        let (release, released) = oneshot::channel();
        if self
            .tx
            .terminal_lease(LeaseRequest {
                reply: Arc::clone(&reply),
                released,
            })
            .is_err()
        {
            return Err(CommandError::cancelled());
        }

        let restore_modes =
            reply.wait(|| cancel.is_cancelled() || self.closed.load(Ordering::Acquire))?;
        if cancel.is_cancelled() {
            return Err(CommandError::cancelled());
        }
        Ok(TerminalLease {
            _lock: Arc::clone(&self.lock),
            release: Some(release),
            restore_modes,
        })
    }
}

struct TerminalLease {
    _lock: Arc<Mutex<()>>,
    release: Option<oneshot::Sender<()>>,
    restore_modes: super::event::ModeRestorer,
}

impl Drop for TerminalLease {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            let _ = release.send(());
        }
    }
}

/// Main-loop side of terminal handoff, paired 1:1 with a [`TerminalClient`].
pub(in crate::tui) struct Coordinator {
    #[cfg(unix)]
    external: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

impl Coordinator {
    pub fn new(tx: UiTx) -> (Self, TerminalClient) {
        #[cfg(unix)]
        let external = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));
        let client = TerminalClient {
            tx,
            lock: Arc::new(Mutex::new(())),
            closed: Arc::clone(&closed),
        };
        (
            Self {
                #[cfg(unix)]
                external,
                closed,
            },
            client,
        )
    }

    #[cfg(unix)]
    pub fn external_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.external)
    }

    pub fn close(&mut self) {
        self.closed.store(true, Ordering::Release);
    }

    pub async fn handoff(
        &mut self,
        request: LeaseRequest,
        input: &mut InputReader,
        cancel: &CancelToken,
    ) -> Result<()> {
        if self.closed.load(Ordering::Acquire) || cancel.is_cancelled() {
            request.cancel();
            return Ok(());
        }
        let paused = pause_input_until_cancelled(input, cancel).await;
        if let Err(error) = paused {
            let disconnected = is_terminal_disconnected(&error);
            input.resume();
            request.reply.send(Err(CommandError::io(error)));
            if disconnected {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "Terminal disconnected before handoff",
                )
                .into());
            }
            return Ok(());
        }
        let state = match raw_mode::restore().and_then(|()| TerminalState::capture()) {
            Ok(state) => state,
            Err(error) => {
                let disconnected = is_io_terminal_disconnected(&error);
                let _ = raw_mode::setup();
                input.resume();
                request.reply.send(Err(CommandError::io(error)));
                if disconnected {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "Terminal disconnected during handoff",
                    )
                    .into());
                }
                return Ok(());
            }
        };
        let mut restore = RestoreTerminal {
            state: Some(state.clone()),
            #[cfg(unix)]
            external: Arc::clone(&self.external),
        };
        #[cfg(unix)]
        self.external.store(true, Ordering::SeqCst);
        let restorer: super::event::ModeRestorer = {
            let captured = state.clone();
            Arc::new(move || captured.restore())
        };
        if !cancel.is_cancelled() && request.reply.send(Ok(restorer)) {
            // Draw and input polling stay stopped until the worker releases ownership.
            let _ = request.released.await;
        }
        #[cfg(unix)]
        self.external.store(false, Ordering::SeqCst);
        let modes = restore.state.take().unwrap().restore();
        let setup = raw_mode::setup();
        input.resume();
        modes.context("Failed to restore terminal modes")?;
        setup.context("Failed to restore TUI terminal")?;
        Ok(())
    }

    #[cfg(unix)]
    pub async fn suspend(&mut self, input: &mut InputReader) -> Result<()> {
        self.suspend_with(
            input,
            || raw_mode::restore().and_then(|()| TerminalState::capture()),
            TerminalState::restore,
            raw_mode::setup,
            stop_for_suspend,
        )
        .await
    }

    #[cfg(unix)]
    async fn suspend_with<S>(
        &mut self,
        input: &mut InputReader,
        restore_and_capture: impl FnOnce() -> std::io::Result<S>,
        restore_modes: impl Fn(&S) -> std::io::Result<()>,
        setup_raw: impl Fn() -> std::io::Result<()>,
        stop: impl FnOnce() -> std::io::Result<()>,
    ) -> Result<()> {
        if self.closed.load(Ordering::Acquire)
            || self.external.load(Ordering::Acquire)
            || crate::command::shutdown_requested()
        {
            return Ok(());
        }
        if let Err(error) = input.pause().await {
            input.resume();
            return Err(error);
        }
        if crate::command::shutdown_requested() {
            input.resume();
            return Ok(());
        }
        let state = match restore_and_capture() {
            Ok(state) => state,
            Err(error) => {
                let _ = setup_raw();
                input.resume();
                return Err(error.into());
            }
        };
        struct SuspendGuard<S, R: Fn(&S) -> std::io::Result<()>, U: Fn() -> std::io::Result<()>> {
            state: Option<S>,
            external: Arc<AtomicBool>,
            restore_modes: R,
            setup_raw: U,
        }
        impl<S, R: Fn(&S) -> std::io::Result<()>, U: Fn() -> std::io::Result<()>> Drop
            for SuspendGuard<S, R, U>
        {
            fn drop(&mut self) {
                self.external.store(false, Ordering::SeqCst);
                if let Some(state) = self.state.take() {
                    let _ = (self.restore_modes)(&state);
                    let _ = (self.setup_raw)();
                }
            }
        }
        self.external.store(true, Ordering::SeqCst);
        let mut guard = SuspendGuard {
            state: Some(state),
            external: Arc::clone(&self.external),
            restore_modes,
            setup_raw,
        };
        let stop_res = stop();
        self.external.store(false, Ordering::SeqCst);
        let captured = guard.state.take().unwrap();
        let modes = (guard.restore_modes)(&captured);
        let setup = (guard.setup_raw)();
        drop(guard);
        input.resume();
        stop_res?;
        modes.context("Failed to restore terminal modes")?;
        setup.context("Failed to restore TUI terminal")?;
        Ok(())
    }
}

#[cfg(unix)]
fn stop_for_suspend() -> std::io::Result<()> {
    use nix::{
        sys::signal::{Signal, kill, raise},
        unistd::{Pid, getpgrp, tcgetpgrp},
    };
    let pgrp = getpgrp();
    let is_foreground_job = tcgetpgrp(std::io::stdin())
        .map_err(std::io::Error::from)
        .or_else(|_| {
            std::fs::File::open("/dev/tty")
                .and_then(|tty| tcgetpgrp(&tty).map_err(std::io::Error::from))
        })
        .is_ok_and(|fg| fg == pgrp);
    if is_foreground_job {
        kill(Pid::from_raw(0), Signal::SIGSTOP).map_err(std::io::Error::from)
    } else {
        raise(Signal::SIGSTOP).map_err(std::io::Error::from)
    }
}

async fn pause_input_until_cancelled(input: &mut InputReader, cancel: &CancelToken) -> Result<()> {
    use std::future::Future;
    use std::task::Poll;

    let mut pause_fut = std::pin::pin!(input.pause());
    let mut cancel_fut = std::pin::pin!(cancel.cancelled());
    std::future::poll_fn(|cx| {
        if let Poll::Ready(result) = pause_fut.as_mut().poll(cx) {
            return Poll::Ready(result);
        }
        if cancel_fut.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(CommandError::cancelled().into()));
        }
        Poll::Pending
    })
    .await
}

impl Drop for Coordinator {
    fn drop(&mut self) {
        self.close();
        #[cfg(unix)]
        self.external.store(false, Ordering::SeqCst);
    }
}

struct RestoreTerminal {
    state: Option<TerminalState>,
    #[cfg(unix)]
    external: Arc<AtomicBool>,
}

impl Drop for RestoreTerminal {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            #[cfg(unix)]
            self.external.store(false, Ordering::SeqCst);
            let _ = state.restore();
            let _ = raw_mode::setup();
        }
    }
}

fn should_pause<T>(
    result: &CommandResult<T>,
    pause_on_ok: impl FnOnce(&T) -> bool,
    cancelled: bool,
    shutdown: bool,
) -> bool {
    if cancelled || shutdown {
        return false;
    }
    match result {
        Ok(value) => pause_on_ok(value),
        Err(_) => true,
    }
}

#[cfg(unix)]
fn wait_for_enter(cancel: &CancelToken) -> Result<()> {
    use nix::{
        errno::Errno,
        fcntl::{FcntlArg, OFlag, fcntl},
        poll::{PollFd, PollFlags, PollTimeout, poll},
        unistd::read,
    };
    use std::{
        io::{self, IsTerminal},
        os::fd::AsFd,
    };
    let stdin = io::stdin();
    if !stdin.is_terminal() {
        return Ok(());
    }
    // Ctrl-C can flush tty input after poll reports readiness. Keep the read
    // nonblocking so cancellation cannot get stuck in that gap.
    struct RestoreFlags(OFlag);
    impl Drop for RestoreFlags {
        fn drop(&mut self) {
            let _ = fcntl(io::stdin(), FcntlArg::F_SETFL(self.0));
        }
    }
    let flags = OFlag::from_bits_retain(fcntl(&stdin, FcntlArg::F_GETFL)?);
    fcntl(&stdin, FcntlArg::F_SETFL(flags | OFlag::O_NONBLOCK))?;
    let _restore = RestoreFlags(flags);
    while !cancel.is_cancelled() {
        let mut pfds = [PollFd::new(stdin.as_fd(), PollFlags::POLLIN)];
        let ready = match poll(&mut pfds, PollTimeout::from(50u8)) {
            Ok(ready) => ready,
            Err(Errno::EINTR) => continue,
            Err(err) => return Err(io::Error::from(err).into()),
        };
        if ready == 0 {
            continue;
        }
        let revents = pfds[0].revents().unwrap_or(PollFlags::POLLIN);
        if revents.intersects(PollFlags::POLLIN | PollFlags::POLLHUP | PollFlags::POLLERR) {
            let mut buffer = [0u8; 256];
            let count = match read(&stdin, &mut buffer) {
                Ok(0) => return Ok(()),
                Ok(count) => count,
                Err(Errno::EINTR | Errno::EAGAIN) => continue,
                Err(err) => return Err(io::Error::from(err).into()),
            };
            if buffer[..count]
                .iter()
                .any(|byte| matches!(byte, b'\n' | b'\r'))
            {
                return Ok(());
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn wait_for_enter(cancel: &CancelToken) -> Result<()> {
    use std::io::{self, IsTerminal};
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            Console::{GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, STD_INPUT_HANDLE},
            Threading::WaitForSingleObject,
        },
    };
    if !io::stdin().is_terminal() {
        return Ok(());
    }
    let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    while !cancel.is_cancelled() {
        match unsafe { WaitForSingleObject(input, 50) } {
            WAIT_OBJECT_0 => {
                let mut record = INPUT_RECORD::default();
                let mut read = 0;
                if unsafe { ReadConsoleInputW(input, &mut record, 1, &mut read) } == 0 {
                    return Err(io::Error::last_os_error().into());
                }
                if read == 1
                    && u32::from(record.EventType) == KEY_EVENT
                    && unsafe { record.Event.KeyEvent.bKeyDown } != 0
                    && unsafe { record.Event.KeyEvent.wVirtualKeyCode } == 13
                {
                    return Ok(());
                }
            }
            WAIT_TIMEOUT => continue,
            _ => return Err(io::Error::last_os_error().into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::event::{UiBus, UiMsg};

    #[test]
    fn waiting_handoff_cancels_immediately_without_main_loop_ack() {
        crate::test_support::block_on(async {
            let (tx, mut rx) = UiBus::channel();
            let (_coordinator, client) = Coordinator::new(tx);
            let cancel = CancelToken::new();
            let worker_cancel = cancel.clone();
            let worker = std::thread::spawn(move || {
                client.with_terminal(
                    &worker_cancel,
                    |_| true,
                    || -> CommandResult<()> { panic!("cancelled job started") },
                )
            });
            let Some(UiMsg::TerminalLease(request)) = rx.recv().await else {
                panic!("expected TerminalLease");
            };
            cancel.cancel();
            assert_eq!(
                worker.join().unwrap().unwrap_err().kind,
                crate::command::CommandErrorKind::Cancelled
            );
            // A late coordinator cannot authorize a worker that already cancelled.
            assert!(!request.reply.send(Err(CommandError::cancelled())));
        });
    }

    #[test]
    fn coordinator_close_unblocks_queued_handoff_as_cancelled() {
        crate::test_support::block_on(async {
            let (tx, mut rx) = UiBus::channel();
            let (mut coordinator, client) = Coordinator::new(tx);
            let cancel = CancelToken::new();
            let worker_cancel = cancel.clone();
            let worker = std::thread::spawn(move || {
                client.with_terminal(
                    &worker_cancel,
                    |_| true,
                    || -> CommandResult<()> { panic!("closed coordinator started job") },
                )
            });
            let Some(UiMsg::TerminalLease(request)) = rx.recv().await else {
                panic!("expected TerminalLease");
            };
            coordinator.close();
            request.cancel();
            assert_eq!(
                worker.join().unwrap().unwrap_err().kind,
                crate::command::CommandErrorKind::Cancelled
            );
        });
    }

    #[test]
    fn pause_policy_skips_enter_only_for_escalated_success_or_abort() {
        let ok_zero: CommandResult<std::process::ExitStatus> =
            Ok(crate::test_support::exit_status(0));
        let ok_fail: CommandResult<std::process::ExitStatus> =
            Ok(crate::test_support::exit_status(1));
        let err_io: CommandResult<std::process::ExitStatus> =
            Err(CommandError::io(anyhow::anyhow!("boom")));

        assert!(should_pause(&ok_zero, |_| true, false, false));
        assert!(should_pause(&ok_fail, |_| true, false, false));
        assert!(should_pause(&err_io, |_| true, false, false));

        assert!(!should_pause(&ok_zero, |s| !s.success(), false, false));
        assert!(should_pause(&ok_fail, |s| !s.success(), false, false));
        assert!(should_pause(&err_io, |s| !s.success(), false, false));

        assert!(!should_pause(&ok_fail, |_| true, true, false));
        assert!(!should_pause(&err_io, |_| true, false, true));
    }

    #[derive(Clone, Default)]
    struct RecordingSink {
        chunks: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl FrameSink for RecordingSink {
        fn write_chunk(&mut self, data: &[u8]) -> std::io::Result<()> {
            self.chunks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(data.to_vec());
            Ok(())
        }
    }

    #[test]
    fn sync_terminal_draw_emits_single_atomic_synchronized_chunk() {
        let sink = RecordingSink::default();
        let mut term = SyncTerminal::with_fixed_viewport(sink.clone(), 24, 4).unwrap();

        term.draw(|frame| {
            frame.render_widget(ratatui::widgets::Paragraph::new("HelloSync"), frame.area());
        })
        .unwrap();

        {
            let chunks = sink.chunks.lock().unwrap();
            assert_eq!(
                chunks.len(),
                1,
                "CrosstermBackend::draw + hide_cursor must emit exactly one atomic chunk"
            );
            let frame_bytes = &chunks[0];
            assert!(frame_bytes.starts_with(b"\x1b[?2026h"));
            assert!(frame_bytes.ends_with(b"\x1b[?2026l"));
            assert!(
                frame_bytes
                    .windows(b"HelloSync".len())
                    .any(|w| w == b"HelloSync")
            );
            assert!(
                frame_bytes
                    .windows(b"\x1b[?25l".len())
                    .any(|w| w == b"\x1b[?25l")
            );
        }

        {
            let guard = term.state.lock().unwrap();
            assert!(!guard.syncing);
            assert!(guard.buf.is_empty());
            assert!(guard.buf.capacity() >= INITIAL_FRAME_CAPACITY);
        }
    }

    #[test]
    fn sync_terminal_error_and_panic_reset_state_without_partial_sync_output() {
        let sink = RecordingSink::default();
        let mut term = SyncTerminal::with_fixed_viewport(sink.clone(), 20, 4).unwrap();

        let err = term
            .try_draw(|_| Err(std::io::Error::other("render boom")))
            .unwrap_err();
        assert_eq!(err.to_string(), "render boom");
        assert!(sink.chunks.lock().unwrap().is_empty());
        {
            let guard = term.state.lock().unwrap();
            assert!(!guard.syncing);
            assert!(guard.buf.is_empty());
        }

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = term.draw(|_| panic!("render panic"));
        }));
        assert!(panicked.is_err());
        assert!(sink.chunks.lock().unwrap().is_empty());
        {
            let guard = term.state.lock().unwrap();
            assert!(!guard.syncing);
            assert!(guard.buf.is_empty());
        }

        term.draw(|frame| {
            frame.render_widget(ratatui::widgets::Paragraph::new("Recovered"), frame.area());
        })
        .unwrap();
        {
            let chunks = sink.chunks.lock().unwrap();
            assert_eq!(chunks.len(), 1);
            assert!(chunks[0].starts_with(b"\x1b[?2026h"));
            assert!(chunks[0].ends_with(b"\x1b[?2026l"));
        }
    }

    #[test]
    fn sync_terminal_clear_outside_draw_flushes_directly_without_sync_markers() {
        let sink = RecordingSink::default();
        let mut term = SyncTerminal::with_fixed_viewport(sink.clone(), 20, 4).unwrap();

        term.clear().unwrap();

        {
            let chunks = sink.chunks.lock().unwrap();
            assert!(!chunks.is_empty());
            for chunk in chunks.iter() {
                assert!(!chunk.starts_with(b"\x1b[?2026h"));
                assert!(!chunk.ends_with(b"\x1b[?2026l"));
            }
        }
        assert!(term.state.lock().unwrap().buf.is_empty());
    }

    #[test]
    fn kitty_keyboard_gating_disables_inside_herdr_and_dumb_terminals() {
        use std::ffi::OsString;

        let check = |vars: &[(&str, &str)]| {
            raw_mode::should_enable_kitty_keyboard_with(|key| {
                vars.iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| OsString::from(v))
            })
        };

        assert!(check(&[]));
        assert!(check(&[("TERM", "xterm-ghostty")]));
        assert!(check(&[("TERM", "xterm-256color")]));
        assert!(!check(&[("TERM", "dumb")]));
        assert!(!check(&[
            ("TERM", "xterm-ghostty"),
            ("HERDR_PANE_ID", "pane-1")
        ]));
        assert!(!check(&[
            ("TERM", "xterm-ghostty"),
            ("HERDR_SESSION", "default")
        ]));
        assert!(!check(&[
            ("TERM", "xterm-ghostty"),
            ("HERDR_SOCKET_PATH", "/tmp/herdr.sock")
        ]));
    }

    #[cfg(unix)]
    #[test]
    fn suspend_ignores_sticky_command_cancel_and_gates_external_signals() {
        use crate::tui::event::SignalEvent;
        use std::time::Duration;

        let _serial = crate::command::SIGNAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        crate::test_support::block_on(async {
            let (tx, mut rx) = UiBus::channel();
            let (mut coordinator, _client) = Coordinator::new(tx.clone());
            let cancel = CancelToken::new();
            let ext = coordinator.external_flag();
            let _signals =
                crate::tui::signals::Signals::start(cancel.clone(), tx, Arc::clone(&ext)).unwrap();
            let mut input = InputReader::with_source(|timeout| {
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
                Ok(None)
            });

            // Simulate a prior idle Ctrl-C that left the command CancelToken sticky-cancelled.
            cancel.cancel();
            assert!(cancel.is_cancelled());

            let mut suspended = false;
            let ext_in_stop = Arc::clone(&ext);
            coordinator
                .suspend_with(
                    &mut input,
                    || Ok(()),
                    |()| Ok(()),
                    || Ok(()),
                    || {
                        use nix::sys::signal::{Signal, raise};
                        suspended = true;
                        assert!(
                            ext_in_stop.load(Ordering::Acquire),
                            "external flag must be set while process is suspended"
                        );
                        raise(Signal::SIGCONT).unwrap();
                        raise(Signal::SIGTSTP).unwrap();
                        std::thread::sleep(Duration::from_millis(20));
                        Ok(())
                    },
                )
                .await
                .unwrap();

            assert!(suspended, "suspend must still run after idle Ctrl-C");
            assert!(
                !ext.load(Ordering::Acquire),
                "external flag must clear after resume"
            );
            assert!(
                rx.try_recv().is_none(),
                "SIGCONT/SIGTSTP raised during suspend must not emit extra TUI signal events"
            );

            // Subsequent SIGTSTP while back in TUI ownership emits SignalEvent::Suspend normally.
            nix::sys::signal::raise(nix::sys::signal::Signal::SIGTSTP).unwrap();
            let msg = tokio::time::timeout(Duration::from_millis(500), rx.recv())
                .await
                .expect("SIGTSTP should emit after resume")
                .unwrap();
            assert!(matches!(msg, UiMsg::Signal(SignalEvent::Suspend)));

            input.shutdown();
        });
    }

    #[test]
    fn sync_terminal_drop_suppresses_cursor_restore_and_never_touches_dead_sink() {
        use std::sync::atomic::AtomicUsize;

        #[derive(Clone, Default)]
        struct DeadAfterDrawSink {
            dead: Arc<AtomicBool>,
            dead_writes: Arc<AtomicUsize>,
            live_writes: Arc<AtomicUsize>,
        }

        impl FrameSink for DeadAfterDrawSink {
            fn write_chunk(&mut self, _data: &[u8]) -> std::io::Result<()> {
                if self.dead.load(Ordering::Acquire) {
                    self.dead_writes.fetch_add(1, Ordering::SeqCst);
                    #[cfg(unix)]
                    return Err(std::io::Error::from_raw_os_error(libc::EIO));
                    #[cfg(not(unix))]
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "console gone",
                    ));
                }
                self.live_writes.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }

        let sink = DeadAfterDrawSink::default();
        let mut term = SyncTerminal::with_fixed_viewport(sink.clone(), 24, 4).unwrap();
        term.draw(|frame| {
            frame.render_widget(ratatui::widgets::Paragraph::new("LiveFrame"), frame.area());
        })
        .unwrap();
        assert_eq!(sink.live_writes.load(Ordering::SeqCst), 1);

        // Simulate PTY master closing before `SyncTerminal` drops.
        sink.dead.store(true, Ordering::Release);
        drop(term);
        assert_eq!(
            sink.dead_writes.load(Ordering::SeqCst),
            0,
            "SyncTerminal::drop must close FrameBuffer before ratatui::Terminal::drop calls show_cursor"
        );
    }

    #[test]
    fn is_terminal_disconnected_matches_hangup_errors_and_rejects_unrelated_errors() {
        let eof = anyhow::Error::from(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "Terminal input closed",
        ))
        .context("while polling terminal");
        assert!(is_terminal_disconnected(&eof));

        let pipe = anyhow::Error::from(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "broken pipe",
        ));
        assert!(is_terminal_disconnected(&pipe));

        #[cfg(unix)]
        for code in [
            libc::EIO,
            libc::ENXIO,
            libc::ENODEV,
            libc::ENOTTY,
            libc::EBADF,
        ] {
            let err = anyhow::Error::from(std::io::Error::from_raw_os_error(code))
                .context("terminal syscall failed");
            assert!(
                is_terminal_disconnected(&err),
                "errno {code} should be recognized as terminal disconnect"
            );
        }

        let perm = anyhow::Error::from(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ));
        assert!(!is_terminal_disconnected(&perm));
        assert!(!is_terminal_disconnected(&anyhow::anyhow!("logic failure")));
    }
}
