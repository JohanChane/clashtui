use ratatui::crossterm::event::{self, Event};
use std::io;
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const INPUT_CAPACITY: usize = 64;
const PAUSE_DRAIN_BATCH: usize = 64;
const CONTROL_LATENCY: Duration = Duration::from_millis(25);

#[cfg(unix)]
mod tty_guard {
    use std::io;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::time::Duration;

    pub(super) enum TtyGuard {
        Stdin,
        Owned(OwnedFd),
        None,
    }

    fn readable_tty_bytes(fd: libc::c_int) -> Option<usize> {
        let mut count: libc::c_int = 0;
        if unsafe { libc::ioctl(fd, libc::FIONREAD, &mut count) } == 0 {
            Some(count.max(0) as usize)
        } else {
            None
        }
    }

    pub(super) fn check_tty_revents(fd: libc::c_int, revents: libc::c_short) -> io::Result<bool> {
        if revents == 0 {
            return Ok(false);
        }
        if revents & libc::POLLNVAL != 0 {
            return Err(io::Error::from_raw_os_error(libc::EBADF));
        }
        if revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            // Never call crossterm::event::poll once the terminal/pane hung up: even with
            // trailing bytes, an incomplete or filtered sequence makes crossterm's read loop
            // hit Ok(0)/EIO and spin at 100% CPU.
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Terminal input closed",
            ));
        }
        // Some BSD/Unix paths (e.g. half-closed streams or revoke) report POLLIN with 0 readable bytes on EOF.
        if readable_tty_bytes(fd) == Some(0) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Terminal input closed",
            ));
        }
        Ok(true)
    }

    impl TtyGuard {
        pub(super) fn open() -> Self {
            if unsafe { libc::isatty(libc::STDIN_FILENO) } == 1 {
                return Self::Stdin;
            }
            match std::fs::File::open("/dev/tty") {
                Ok(file) => Self::Owned(file.into()),
                Err(_) => Self::None,
            }
        }

        fn as_raw_fd(&self) -> Option<libc::c_int> {
            match self {
                Self::Stdin => Some(libc::STDIN_FILENO),
                Self::Owned(fd) => Some(fd.as_raw_fd()),
                Self::None => None,
            }
        }

        pub(super) fn ensure_alive(&self) -> io::Result<bool> {
            let Some(fd) = self.as_raw_fd() else {
                return Ok(false);
            };
            loop {
                let mut pfd = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let ready = unsafe { libc::poll(&mut pfd, 1, 0) };
                if ready < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(err);
                }
                if ready > 0 {
                    let _ = check_tty_revents(fd, pfd.revents)?;
                }
                return Ok(true);
            }
        }

        pub(super) fn wait_ready(&self, timeout: Duration) -> io::Result<bool> {
            let Some(fd) = self.as_raw_fd() else {
                if !timeout.is_zero() {
                    std::thread::sleep(timeout);
                }
                return Ok(false);
            };
            let timeout_ms = timeout.as_millis().min(libc::c_int::MAX as u128) as libc::c_int;
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if ready < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    return Ok(false);
                }
                return Err(err);
            }
            if ready == 0 {
                return Ok(false);
            }
            check_tty_revents(fd, pfd.revents)
        }
    }
}

fn poll_crossterm(timeout: Duration) -> io::Result<Option<Event>> {
    if event::poll(timeout)? {
        event::read().map(Some)
    } else {
        Ok(None)
    }
}

#[cfg(unix)]
fn poll_with_tty_guard(
    tty: &tty_guard::TtyGuard,
    timeout: Duration,
    mut poll_fn: impl FnMut(Duration) -> io::Result<Option<Event>>,
) -> io::Result<Option<Event>> {
    // Never park inside `crossterm::event::poll(timeout)` with a nonzero timeout: if the PTY
    // master closes while crossterm's mio poll is blocked, crossterm's `UnixInternalEventSource`
    // enters an infinite `tty_fd.read()` loop on `Ok(0)` / `Err(EIO)` and never returns.
    // Instead, drain any buffered parser/SIGWINCH event with `Duration::ZERO`, wait on the TTY
    // fd directly via `libc::poll`, and re-verify liveness before touching crossterm again.
    if !tty.ensure_alive()? {
        if !timeout.is_zero() {
            std::thread::sleep(timeout);
        }
        return Ok(None);
    }
    if let Some(event) = poll_fn(Duration::ZERO)? {
        return Ok(Some(event));
    }
    if timeout.is_zero() {
        return Ok(None);
    }
    let _ = tty.wait_ready(timeout)?;
    if !tty.ensure_alive()? {
        return Ok(None);
    }
    poll_fn(Duration::ZERO)
}

#[derive(Default)]
struct State {
    paused: bool,
    stop: bool,
    pause_ack: Option<oneshot::Sender<()>>,
    terminal_error: Option<io::Error>,
}

impl State {
    fn record_error(&mut self, error: io::Error) {
        if self.terminal_error.is_none() {
            self.terminal_error = Some(error);
        }
    }
}

#[derive(Default)]
struct Control {
    state: Mutex<State>,
    changed: Condvar,
    /// True only while the worker is parked waiting for space in a full input channel.
    waiting_space: AtomicBool,
}

impl Control {
    #[inline]
    fn notify_if_waiting_space(&self) {
        if self.waiting_space.load(Ordering::SeqCst) {
            let _state = self.state.lock().unwrap();
            self.changed.notify_all();
        }
    }
}

/// The only crossterm reader. Pause is acknowledged after any in-progress read
/// finishes, so a terminal worker never competes with a detached reader.
pub(in crate::tui) struct InputReader {
    control: Arc<Control>,
    receiver: mpsc::Receiver<io::Result<Event>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl InputReader {
    pub(in crate::tui) fn start() -> Self {
        #[cfg(unix)]
        {
            let tty = tty_guard::TtyGuard::open();
            Self::with_source(move |timeout| poll_with_tty_guard(&tty, timeout, poll_crossterm))
        }
        #[cfg(not(unix))]
        {
            Self::with_source(poll_crossterm)
        }
    }

    pub(in crate::tui) fn with_source(
        mut source: impl FnMut(Duration) -> io::Result<Option<Event>> + Send + 'static,
    ) -> Self {
        let control = Arc::new(Control::default());
        let worker_control = control.clone();
        let (sender, receiver) = mpsc::channel(INPUT_CAPACITY);
        let worker = std::thread::Builder::new()
            .name("clashtui-input".into())
            .spawn(move || {
                struct WorkerExitGuard(Arc<Control>);
                impl Drop for WorkerExitGuard {
                    fn drop(&mut self) {
                        let mut state = self
                            .0
                            .state
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        state.stop = true;
                        state.pause_ack = None;
                        self.0.changed.notify_all();
                    }
                }
                let _exit_guard = WorkerExitGuard(Arc::clone(&worker_control));
                let mut pending = None;
                let mut failed = false;
                loop {
                    let mut state = worker_control.state.lock().unwrap();
                    if state.stop {
                        break;
                    }
                    if state.paused {
                        if let Some(Err(error)) = pending.take() {
                            log::warn!("Pause terminal input: {error}");
                            state.record_error(error);
                            state.stop = true;
                            state.pause_ack = None;
                            break;
                        }
                        // Crossterm may have parsed several events from one OS read.
                        // Discard that pre-handoff typeahead before acknowledging pause.
                        drop(state);
                        let mut drained = false;
                        let mut failure = None;
                        for _ in 0..PAUSE_DRAIN_BATCH {
                            match source(Duration::ZERO) {
                                Ok(Some(_)) => {}
                                Ok(None) => {
                                    drained = true;
                                    break;
                                }
                                Err(error) => {
                                    failure = Some(error);
                                    break;
                                }
                            }
                        }
                        state = worker_control.state.lock().unwrap();
                        if let Some(error) = failure {
                            log::warn!("Pause terminal input: {error}");
                            state.record_error(error);
                            state.stop = true;
                            state.pause_ack = None;
                        }
                        if state.stop {
                            break;
                        }
                        if !drained {
                            continue;
                        }
                        if let Some(ack) = state.pause_ack.take() {
                            let _ = ack.send(());
                        }
                        while state.paused && !state.stop {
                            state = worker_control.changed.wait(state).unwrap();
                        }
                        continue;
                    }
                    if let Some(message) = pending.take() {
                        match sender.try_send(message) {
                            Ok(()) if failed => break,
                            Ok(()) => {}
                            Err(mpsc::error::TrySendError::Closed(_)) => break,
                            Err(mpsc::error::TrySendError::Full(message)) => {
                                // Publish `waiting_space` under `state` lock, then retry once
                                // so a concurrent `recv` between the first `try_send` and the store
                                // cannot miss waking this thread.
                                worker_control.waiting_space.store(true, Ordering::SeqCst);
                                match sender.try_send(message) {
                                    Ok(()) => {
                                        worker_control
                                            .waiting_space
                                            .store(false, Ordering::Relaxed);
                                        if failed {
                                            break;
                                        }
                                    }
                                    Err(mpsc::error::TrySendError::Closed(_)) => {
                                        worker_control
                                            .waiting_space
                                            .store(false, Ordering::Relaxed);
                                        break;
                                    }
                                    Err(mpsc::error::TrySendError::Full(message)) => {
                                        pending = Some(message);
                                        let guard = worker_control.changed.wait(state).unwrap();
                                        worker_control
                                            .waiting_space
                                            .store(false, Ordering::Relaxed);
                                        drop(guard);
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    drop(state);
                    match source(CONTROL_LATENCY) {
                        Ok(Some(event)) => pending = Some(Ok(event)),
                        Ok(None) => {}
                        Err(error) => {
                            failed = true;
                            pending = Some(Err(error));
                        }
                    }
                }
            })
            .expect("spawn input reader thread");
        Self {
            control,
            receiver,
            worker: Some(worker),
        }
    }

    pub(in crate::tui) async fn next_event(&mut self) -> Option<io::Result<Event>> {
        let event = self.receiver.recv().await;
        self.control.notify_if_waiting_space();
        if event.is_none()
            && let Some(worker) = self.worker.take()
        {
            let _ = worker.join();
        }
        event
    }

    pub(in crate::tui) fn try_next_event(&mut self) -> Option<io::Result<Event>> {
        let event = self.receiver.try_recv().ok()?;
        self.control.notify_if_waiting_space();
        Some(event)
    }

    pub(in crate::tui) fn take_terminal_error(&self) -> Option<io::Error> {
        self.control.state.lock().unwrap().terminal_error.take()
    }

    pub(in crate::tui) async fn pause(&mut self) -> anyhow::Result<()> {
        if self.request_pause().await.is_err() {
            let err = self.take_terminal_error().unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Terminal input stopped before pause acknowledgement",
                )
            });
            return Err(err.into());
        }
        let mut drained_err = None;
        while let Ok(item) = self.receiver.try_recv() {
            if drained_err.is_none()
                && let Err(err) = item
            {
                drained_err = Some(err);
            }
        }
        if let Some(err) = drained_err {
            self.control.state.lock().unwrap().record_error(err);
        }
        Ok(())
    }

    pub(in crate::tui) fn request_pause(&mut self) -> oneshot::Receiver<()> {
        let (ack, receiver) = oneshot::channel();
        let mut state = self.control.state.lock().unwrap();
        let already_paused = state.paused && state.pause_ack.is_none();
        state.paused = true;
        if !state.stop {
            if already_paused {
                let _ = ack.send(());
            } else {
                state.pause_ack = Some(ack);
            }
        }
        self.control.changed.notify_all();
        // Pre-handoff keystrokes must not become shortcuts after terminal return.
        while let Ok(item) = self.receiver.try_recv() {
            if let Err(err) = item {
                state.record_error(err);
            }
        }
        receiver
    }

    pub(in crate::tui) fn resume(&mut self) {
        let mut state = self.control.state.lock().unwrap();
        if !state.stop {
            state.paused = false;
            state.pause_ack = None;
            self.control.changed.notify_all();
        }
    }

    pub(in crate::tui) fn begin_shutdown(&mut self) {
        let mut state = self.control.state.lock().unwrap();
        state.stop = true;
        state.pause_ack = None;
        self.receiver.close();
        while self.receiver.try_recv().is_ok() {}
        self.control.changed.notify_all();
    }

    pub(in crate::tui) fn shutdown(&mut self) {
        self.begin_shutdown();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for InputReader {
    fn drop(&mut self) {
        self.begin_shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn pause_waits_for_in_progress_read_before_acknowledging() {
        crate::test_support::block_on(async {
            let (entered, reading) = oneshot::channel();
            let (finish, wait) = std::sync::mpsc::sync_channel(1);
            let mut entered = Some(entered);
            let mut input = InputReader::with_source(move |_| {
                if let Some(entered) = entered.take() {
                    entered.send(()).unwrap();
                    wait.recv().unwrap();
                    Ok(Some(Event::Key(KeyEvent::new(
                        KeyCode::Char('x'),
                        KeyModifiers::NONE,
                    ))))
                } else {
                    Ok(None)
                }
            });
            tokio::time::timeout(Duration::from_secs(2), reading)
                .await
                .unwrap()
                .unwrap();
            let mut paused = input.request_pause();
            assert!(matches!(
                paused.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            ));
            finish.send(()).unwrap();
            tokio::time::timeout(Duration::from_secs(2), paused)
                .await
                .unwrap()
                .unwrap();
            assert!(input.receiver.is_empty());
            input.shutdown();
            assert!(input.worker.is_none());
        });
    }

    #[test]
    fn pause_discards_all_buffered_input_and_accepts_new_input_after_resume() {
        crate::test_support::block_on(async {
            let (sender, source) = std::sync::mpsc::channel();
            let old_event = Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
            for _ in 0..500 {
                sender.send(old_event.clone()).unwrap();
            }
            let count = Arc::new(AtomicUsize::new(0));
            let produced = count.clone();
            let mut input =
                InputReader::with_source(move |timeout| match source.recv_timeout(timeout) {
                    Ok(event) => {
                        produced.fetch_add(1, Ordering::SeqCst);
                        Ok(Some(event))
                    }
                    Err(_) => Ok(None),
                });
            tokio::time::timeout(Duration::from_secs(1), async {
                while count.load(Ordering::SeqCst) <= INPUT_CAPACITY {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            tokio::time::timeout(Duration::from_secs(1), input.request_pause())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(count.load(Ordering::SeqCst), 500);
            assert!(input.receiver.is_empty());

            let new_event = Event::Key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
            sender.send(new_event.clone()).unwrap();
            input.resume();
            let received = tokio::time::timeout(Duration::from_secs(1), input.next_event())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(received, new_event);
            input.shutdown();
        });
    }

    #[test]
    fn continuous_input_delays_pause_but_shutdown_cancels_and_reaps_worker() {
        crate::test_support::block_on(async {
            let draining = Arc::new(AtomicUsize::new(0));
            let count = draining.clone();
            let mut input = InputReader::with_source(move |timeout| {
                if timeout.is_zero() {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                Ok(Some(Event::Key(KeyEvent::new(
                    KeyCode::Char('x'),
                    KeyModifiers::NONE,
                ))))
            });
            let mut paused = input.request_pause();
            tokio::time::timeout(Duration::from_secs(1), async {
                while draining.load(Ordering::SeqCst) < PAUSE_DRAIN_BATCH * 3 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert!(matches!(
                paused.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            ));
            input.shutdown();
            assert!(paused.await.is_err());
            assert!(input.worker.is_none());
        });
    }

    #[cfg(unix)]
    fn open_test_pty() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
        use std::os::fd::FromRawFd;

        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut::<libc::termios>() as _,
                std::ptr::null_mut::<libc::winsize>() as _,
            )
        };
        assert_eq!(rc, 0, "openpty failed: {}", io::Error::last_os_error());
        for fd in [master, slave] {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            assert!(flags >= 0, "fcntl(F_GETFD) failed");
            assert_eq!(
                unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) },
                0,
                "fcntl(F_SETFD, FD_CLOEXEC) failed"
            );
        }
        unsafe {
            (
                std::os::fd::OwnedFd::from_raw_fd(master),
                std::os::fd::OwnedFd::from_raw_fd(slave),
            )
        }
    }

    #[cfg(unix)]
    #[test]
    fn tty_guard_rejects_closed_pty_and_zero_byte_pollin_eof() {
        use std::os::fd::AsRawFd;

        let (master, slave) = open_test_pty();
        let guard = tty_guard::TtyGuard::Owned(slave);
        assert!(guard.ensure_alive().unwrap());

        drop(master);
        let deadline = std::time::Instant::now() + Duration::from_millis(200);
        while guard.ensure_alive().is_ok() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        let err = poll_with_tty_guard(&guard, Duration::ZERO, |_| {
            panic!("poll_fn must not run once PTY master closed")
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);

        let (rx, tx) = io::pipe().unwrap();
        drop(tx);
        let pollin_eof = tty_guard::check_tty_revents(rx.as_raw_fd(), libc::POLLIN).unwrap_err();
        assert_eq!(pollin_eof.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[cfg(unix)]
    #[test]
    fn unix_pty_hangup_exits_input_worker_promptly_even_with_trailing_bytes() {
        crate::test_support::block_on(async {
            use std::os::fd::AsRawFd;

            let (master, slave) = open_test_pty();
            let guard = tty_guard::TtyGuard::Owned(slave);
            let mut input = InputReader::with_source(move |timeout| {
                poll_with_tty_guard(&guard, timeout, |wait| {
                    if !wait.is_zero() {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(None)
                })
            });

            tokio::time::sleep(Duration::from_millis(15)).await;

            let partial = b"\x1b[";
            let _ =
                unsafe { libc::write(master.as_raw_fd(), partial.as_ptr().cast(), partial.len()) };
            drop(master);

            let first = tokio::time::timeout(Duration::from_millis(100), input.next_event())
                .await
                .expect("InputReader must report EOF within 100ms on PTY master close")
                .expect("expected UnexpectedEof error item");
            assert_eq!(first.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);

            let end = tokio::time::timeout(Duration::from_millis(100), input.next_event())
                .await
                .expect("InputReader worker must terminate within 100ms after PTY EOF");
            assert!(end.is_none());
            assert!(input.worker.is_none());
        });
    }

    #[test]
    fn try_next_event_drains_buffered_events_and_wakes_full_worker() {
        crate::test_support::block_on(async {
            let (sender, source) = std::sync::mpsc::channel();
            let total = INPUT_CAPACITY + 40;
            for i in 0..total {
                let ch = char::from_u32(('a' as u32) + (i % 26) as u32).unwrap();
                sender
                    .send(Event::Key(KeyEvent::new(
                        KeyCode::Char(ch),
                        KeyModifiers::NONE,
                    )))
                    .unwrap();
            }
            let mut input =
                InputReader::with_source(move |timeout| match source.recv_timeout(timeout) {
                    Ok(event) => Ok(Some(event)),
                    Err(_) => Ok(None),
                });

            let mut received = Vec::with_capacity(total);
            tokio::time::timeout(Duration::from_secs(2), async {
                while received.len() < total {
                    let first = input.next_event().await.unwrap().unwrap();
                    received.push(first);
                    while let Some(ev) = input.try_next_event() {
                        received.push(ev.unwrap());
                    }
                }
            })
            .await
            .unwrap();

            assert_eq!(received.len(), total);
            for (i, ev) in received.iter().enumerate() {
                let expected = char::from_u32(('a' as u32) + (i % 26) as u32).unwrap();
                assert_eq!(
                    *ev,
                    Event::Key(KeyEvent::new(KeyCode::Char(expected), KeyModifiers::NONE))
                );
            }

            input.shutdown();
        });
    }

    #[test]
    fn pause_after_worker_failure_returns_disconnect_error_without_hanging() {
        crate::test_support::block_on(async {
            let mut input = InputReader::with_source(|_| {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Terminal input closed",
                ))
            });

            // Wait until the worker publishes the terminal failure and exits.
            let first = tokio::time::timeout(Duration::from_secs(1), input.next_event())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(first.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
            let ended = tokio::time::timeout(Duration::from_secs(1), input.next_event())
                .await
                .unwrap();
            assert!(ended.is_none());

            // A subsequent pause must not deadlock on a never-acknowledged oneshot.
            let err = tokio::time::timeout(Duration::from_millis(200), input.pause())
                .await
                .expect("pause must not hang after worker exited")
                .unwrap_err();
            assert!(crate::tui::term::is_terminal_disconnected(&err));
        });
    }

    #[test]
    fn pause_racing_with_pending_source_error_records_error_and_stops_worker() {
        use std::sync::mpsc;

        crate::test_support::block_on(async {
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let mut first_call = true;
            let mut input = InputReader::with_source(move |_| {
                if first_call {
                    first_call = false;
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv();
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "pty closed during poll",
                    ));
                }
                Ok(None)
            });

            // Wait until the worker is inside `source(CONTROL_LATENCY)` without holding `state.lock()`.
            entered_rx.recv().unwrap();
            let mut pause_fut = std::pin::pin!(input.pause());
            assert!(
                tokio::time::timeout(Duration::from_millis(10), &mut pause_fut)
                    .await
                    .is_err(),
                "pause should wait while first source call is still in flight"
            );

            // Now let `source` return `Err` while `state.paused` is already true.
            release_tx.send(()).unwrap();
            let err = tokio::time::timeout(Duration::from_millis(500), pause_fut)
                .await
                .expect("pause must resolve once source returns Err")
                .expect_err("pause must propagate the pending source error");
            assert!(
                err.to_string().contains("pty closed during poll"),
                "expected preserved source error, got: {err:#}"
            );
            assert!(crate::tui::term::is_terminal_disconnected(&err));
        });
    }
}
