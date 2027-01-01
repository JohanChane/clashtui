use super::{CancelToken, is_io_terminal_disconnected, is_terminal_disconnected, raw_mode};
use crate::command::{CommandError, CommandResult};
use crate::tui::{
    event::{LeaseReply, LeaseRequest, ModeRestorer, UiTx},
    input::InputReader,
};
use anyhow::{Context, Result};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::oneshot;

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
    restore_modes: ModeRestorer,
}

impl Drop for TerminalLease {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            let _ = release.send(());
        }
    }
}

/// RAII guard gating `external` signal suppression and restoring captured cooked modes + TUI
/// raw mode across external subcommand handoffs and Unix job-control suspension.
struct ExternalModeGuard<S, R: Fn(&S) -> std::io::Result<()>, U: Fn() -> std::io::Result<()>> {
    state: Option<S>,
    #[cfg(unix)]
    external: Arc<AtomicBool>,
    restore_modes: R,
    setup_raw: U,
}

impl<S, R: Fn(&S) -> std::io::Result<()>, U: Fn() -> std::io::Result<()>>
    ExternalModeGuard<S, R, U>
{
    fn enter(
        state: S,
        #[cfg(unix)] external: &Arc<AtomicBool>,
        restore_modes: R,
        setup_raw: U,
    ) -> Self {
        #[cfg(unix)]
        external.store(true, Ordering::SeqCst);
        Self {
            state: Some(state),
            #[cfg(unix)]
            external: Arc::clone(external),
            restore_modes,
            setup_raw,
        }
    }

    fn finish(mut self) -> (std::io::Result<()>, std::io::Result<()>) {
        #[cfg(unix)]
        {
            crate::tui::signals::clear_pending_job_control();
            self.external.store(false, Ordering::SeqCst);
        }
        let captured = self
            .state
            .take()
            .expect("ExternalModeGuard finished exactly once");
        let modes = (self.restore_modes)(&captured);
        let setup = (self.setup_raw)();
        (modes, setup)
    }
}

impl<S, R: Fn(&S) -> std::io::Result<()>, U: Fn() -> std::io::Result<()>> Drop
    for ExternalModeGuard<S, R, U>
{
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            #[cfg(unix)]
            {
                crate::tui::signals::clear_pending_job_control();
                self.external.store(false, Ordering::SeqCst);
            }
            let _ = (self.restore_modes)(&state);
            let _ = (self.setup_raw)();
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
        if let Err(error) = pause_input_until_cancelled(input, cancel).await {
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

        let guard = ExternalModeGuard::enter(
            state.clone(),
            #[cfg(unix)]
            &self.external,
            TerminalState::restore,
            raw_mode::setup,
        );
        let restorer: ModeRestorer = Arc::new(move || state.restore());
        if !cancel.is_cancelled() && request.reply.send(Ok(restorer)) {
            // Draw and input polling stay stopped until the worker releases ownership.
            let _ = request.released.await;
        }
        let (modes, setup) = guard.finish();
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
    pub(super) async fn suspend_with<S>(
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

        let guard = ExternalModeGuard::enter(state, &self.external, restore_modes, setup_raw);
        let stop_res = stop();
        let (modes, setup) = guard.finish();
        input.resume();
        stop_res?;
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

pub(super) fn should_pause<T>(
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
