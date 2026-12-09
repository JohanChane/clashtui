use super::bus::UiTx;
use super::input::InputReader;
use crate::command::{CommandError, CommandResult};
use anyhow::{Context, Result};
use ratatui::crossterm;
use std::{
    io::Write,
    sync::{
        Arc, Condvar, Mutex,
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
                original_hook(panic);
            }));
        });
    }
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
        guard.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.syncing || guard.buf.is_empty() {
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
    fn with_fixed_viewport(sink: S, width: u16, height: u16) -> std::io::Result<Self> {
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

#[cfg(unix)]
struct CancelWake {
    read_fd: std::os::fd::OwnedFd,
    write_fd: std::os::fd::OwnedFd,
}

#[cfg(unix)]
impl CancelWake {
    fn new() -> std::io::Result<Self> {
        use std::os::fd::FromRawFd;

        let mut fds = [0; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let read_fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fds[0]) };
        let write_fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fds[1]) };
        for fd in [fds[0], fds[1]] {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
            {
                return Err(std::io::Error::last_os_error());
            }
            let fd_flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            if fd_flags < 0
                || unsafe { libc::fcntl(fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC) } < 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(Self { read_fd, write_fd })
    }

    fn signal(&self) {
        use std::os::fd::AsRawFd;
        let byte = 1u8;
        let _ = unsafe { libc::write(self.write_fd.as_raw_fd(), (&byte as *const u8).cast(), 1) };
    }

    fn drain(&self) {
        use std::os::fd::AsRawFd;
        let mut buf = [0u8; 64];
        loop {
            let n =
                unsafe { libc::read(self.read_fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
        }
    }

    fn raw_fd(&self) -> libc::c_int {
        use std::os::fd::AsRawFd;
        self.read_fd.as_raw_fd()
    }
}

#[cfg(windows)]
struct CancelWake {
    handle: isize,
}

#[cfg(windows)]
impl CancelWake {
    fn new() -> std::io::Result<Self> {
        use windows_sys::Win32::System::Threading::CreateEventW;
        let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self {
            handle: handle as isize,
        })
    }

    fn signal(&self) {
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::Threading::SetEvent;
        unsafe {
            let _ = SetEvent(self.handle as HANDLE);
        }
    }

    fn drain(&self) {
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::Threading::ResetEvent;
        unsafe {
            let _ = ResetEvent(self.handle as HANDLE);
        }
    }

    fn raw_handle(&self) -> windows_sys::Win32::Foundation::HANDLE {
        self.handle as windows_sys::Win32::Foundation::HANDLE
    }
}

#[cfg(windows)]
impl Drop for CancelWake {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        unsafe {
            let _ = CloseHandle(self.handle as HANDLE);
        }
    }
}

struct CancelInner {
    flag: Arc<AtomicBool>,
    watch: watch::Sender<bool>,
    waiter: Mutex<Option<Arc<Condvar>>>,
    wake: CancelWake,
}

/// Event-driven cancellation token shared by `Commands`, `Signals`, and terminal handoffs.
/// Avoids polling loops across async `tokio::select!`, blocking condvars, and OS terminal waits.
#[derive(Clone)]
pub(in crate::tui) struct CancelToken(Arc<CancelInner>);

impl CancelToken {
    pub fn new() -> Result<Self> {
        let wake = CancelWake::new().context("Failed to create cancel wake handle")?;
        let (watch, _) = watch::channel(false);
        Ok(Self(Arc::new(CancelInner {
            flag: Arc::new(AtomicBool::new(false)),
            watch,
            waiter: Mutex::new(None),
            wake,
        })))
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

    /// Propagate an external update to `flag()` (e.g., from a signal handler) to all waiters.
    pub fn notify(&self) {
        let cancelled = self.is_cancelled();
        self.0.watch.send_replace(cancelled);
        if cancelled {
            self.0.wake.signal();
        }
        if let Some(cvar) = self.0.waiter.lock().unwrap().as_ref() {
            cvar.notify_all();
        }
    }

    pub fn reset(&self) {
        let shutdown = crate::command::shutdown_requested();
        self.0.flag.store(shutdown, Ordering::Release);
        if shutdown {
            self.0.wake.signal();
        } else {
            self.0.wake.drain();
        }
        self.0.watch.send_replace(shutdown);
    }

    pub async fn cancelled(&self) {
        let mut rx = self.0.watch.subscribe();
        let _ = rx.wait_for(|&cancelled| cancelled).await;
    }

    fn set_waiter(&self, cvar: Option<Arc<Condvar>>) {
        *self.0.waiter.lock().unwrap() = cvar;
    }

    #[cfg(unix)]
    fn wake_fd(&self) -> libc::c_int {
        self.0.wake.raw_fd()
    }

    #[cfg(windows)]
    fn wake_handle(&self) -> windows_sys::Win32::Foundation::HANDLE {
        self.0.wake.raw_handle()
    }
}

struct WaiterGuard<'a>(&'a CancelToken);
impl Drop for WaiterGuard<'_> {
    fn drop(&mut self) {
        self.0.set_waiter(None);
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
            let mut state = unsafe { std::mem::zeroed::<libc::termios>() };
            if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut state) } == -1 {
                return Err(std::io::Error::last_os_error());
            }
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
        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.state) } == -1 {
            return Err(std::io::Error::last_os_error());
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

struct LeaseReply {
    slot: Mutex<Option<CommandResult<TerminalState>>>,
    cvar: Arc<Condvar>,
}

impl LeaseReply {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            slot: Mutex::new(None),
            cvar: Arc::new(Condvar::new()),
        })
    }

    fn send(&self, value: CommandResult<TerminalState>) -> bool {
        let mut slot = self.slot.lock().unwrap();
        if slot.is_some() {
            return false;
        }
        *slot = Some(value);
        self.cvar.notify_all();
        true
    }
}

pub(in crate::tui) struct LeaseRequest {
    reply: Arc<LeaseReply>,
    released: oneshot::Receiver<()>,
}

impl LeaseRequest {
    pub fn cancel(self) {
        self.reply.send(Err(CommandError::cancelled()));
    }
}

/// Clonable handle passed to `Commands` and `Signals` to request exclusive terminal leases.
#[derive(Clone)]
pub(in crate::tui) struct TerminalClient {
    tx: UiTx,
    lock: Arc<Mutex<()>>,
    #[cfg(unix)]
    external: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

impl TerminalClient {
    #[cfg(unix)]
    pub fn is_external(&self) -> bool {
        self.external.load(Ordering::Acquire)
    }

    #[cfg(all(unix, test))]
    pub fn set_external_for_test(&self, active: bool) {
        self.external.store(active, Ordering::Release);
    }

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
        if let Err(error) = lease.normal_modes.restore() {
            return Err(match result {
                Err(original) => original.with_cleanup(error),
                Ok(_) => CommandError::io(error),
            });
        }
        if let Err(error) = &result {
            eprintln!("{error}");
        }
        if should_pause(
            &result,
            pause_on_ok,
            cancel.is_cancelled(),
            crate::command::shutdown_requested(),
        ) {
            println!("Press Enter to return to clashtui...");
            let _ = std::io::stdout().flush();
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

    #[cfg(unix)]
    pub(super) fn suspend(&self, cancel: &CancelToken) -> Result<()> {
        let _lease = self.acquire(cancel)?;
        if unsafe { libc::raise(libc::SIGSTOP) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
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
        cancel.set_waiter(Some(Arc::clone(&reply.cvar)));
        let _waiter_guard = WaiterGuard(cancel);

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

        let mut slot = reply.slot.lock().unwrap();
        let normal_modes = loop {
            if let Some(result) = slot.take() {
                break result?;
            }
            if cancel.is_cancelled() || self.closed.load(Ordering::Acquire) {
                // Mark slot cancelled so a late handoff sees the request was abandoned.
                *slot = Some(Err(CommandError::cancelled()));
                return Err(CommandError::cancelled());
            }
            slot = reply.cvar.wait(slot).unwrap();
        };
        drop(slot);
        drop(_waiter_guard);

        if cancel.is_cancelled() {
            return Err(CommandError::cancelled());
        }
        Ok(TerminalLease {
            _lock: Arc::clone(&self.lock),
            release: Some(release),
            normal_modes,
        })
    }
}

struct TerminalLease {
    _lock: Arc<Mutex<()>>,
    release: Option<oneshot::Sender<()>>,
    normal_modes: TerminalState,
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
            #[cfg(unix)]
            external: Arc::clone(&external),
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
        let paused = {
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
        };
        if let Err(error) = paused {
            input.resume();
            request.reply.send(Err(CommandError::io(error)));
            return Ok(());
        }
        let state = match raw_mode::restore().and_then(|()| TerminalState::capture()) {
            Ok(state) => state,
            Err(error) => {
                let _ = raw_mode::setup();
                input.resume();
                request.reply.send(Err(CommandError::io(error)));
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
        if !cancel.is_cancelled() && request.reply.send(Ok(state)) {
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
    use std::io::{self, IsTerminal};
    if !io::stdin().is_terminal() {
        return Ok(());
    }
    // Ctrl-C can flush tty input after poll reports readiness. The following
    // read must stay nonblocking so cancellation cannot get stuck in that gap.
    struct RestoreFlags(libc::c_int);
    impl Drop for RestoreFlags {
        fn drop(&mut self) {
            unsafe { libc::fcntl(libc::STDIN_FILENO, libc::F_SETFL, self.0) };
        }
    }
    let flags = unsafe { libc::fcntl(libc::STDIN_FILENO, libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(libc::STDIN_FILENO, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        return Err(io::Error::last_os_error().into());
    }
    let _restore = RestoreFlags(flags);
    let wake_fd = cancel.wake_fd();
    while !cancel.is_cancelled() {
        let mut fds = [
            libc::pollfd {
                fd: libc::STDIN_FILENO,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        if fds[1].revents & libc::POLLIN != 0 {
            break;
        }
        if fds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            let mut buffer = [0u8; 256];
            let count =
                unsafe { libc::read(libc::STDIN_FILENO, buffer.as_mut_ptr().cast(), buffer.len()) };
            if count == 0 {
                return Ok(());
            }
            if count < 0 {
                let error = io::Error::last_os_error();
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) {
                    continue;
                }
                return Err(error.into());
            }
            if buffer[..count as usize]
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
        Foundation::WAIT_OBJECT_0,
        System::{
            Console::{GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, STD_INPUT_HANDLE},
            Threading::{INFINITE, WaitForMultipleObjects},
        },
    };
    if !io::stdin().is_terminal() {
        return Ok(());
    }
    let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let handles = [input, cancel.wake_handle()];
    while !cancel.is_cancelled() {
        match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } {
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
            x if x == WAIT_OBJECT_0 + 1 => break,
            _ => return Err(io::Error::last_os_error().into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::bus::{UiBus, UiMsg};

    #[test]
    fn waiting_handoff_cancels_immediately_without_main_loop_ack() {
        crate::test_support::block_on(async {
            let (tx, mut rx) = UiBus::channel();
            let (_coordinator, client) = Coordinator::new(tx);
            let cancel = CancelToken::new().unwrap();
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
            let cancel = CancelToken::new().unwrap();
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

        // mode: "interactive" (escalated = false) pauses on both success and failure.
        assert!(should_pause(&ok_zero, |_| true, false, false));
        assert!(should_pause(&ok_fail, |_| true, false, false));
        assert!(should_pause(&err_io, |_| true, false, false));

        // mode: "auto" escalated skips pause on exit 0, keeps pause on nonzero/error.
        assert!(!should_pause(&ok_zero, |s| !s.success(), false, false));
        assert!(should_pause(&ok_fail, |s| !s.success(), false, false));
        assert!(should_pause(&err_io, |s| !s.success(), false, false));

        // Cancellation and shutdown always skip waiting for Enter.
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
            // Cursor hide sequence from execute!(..., Hide) must be absorbed inside the frame.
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

        // Subsequent draw after error/panic still succeeds cleanly.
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
}
