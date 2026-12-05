use crossterm::event::{self, Event};
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const INPUT_CAPACITY: usize = 64;
const PAUSE_DRAIN_BATCH: usize = 64;
/// Unix: post-readiness Esc/CSI sequence disambiguation wait (and fallback poll).
/// Windows: fallback wait interval when stdin is not a console handle.
const READ_WAIT: Duration = Duration::from_millis(25);

trait InputWake: Send + Sync + 'static {
    fn wake(&self);
}

trait InputSource: Send + 'static {
    fn poll_now(&mut self) -> io::Result<Option<Event>>;
    fn wait_next(&mut self) -> io::Result<Option<Event>>;
}

struct NoopWake;

impl InputWake for NoopWake {
    fn wake(&self) {}
}

struct PollingSource;

impl InputSource for PollingSource {
    fn poll_now(&mut self) -> io::Result<Option<Event>> {
        poll_crossterm(Duration::ZERO)
    }

    fn wait_next(&mut self) -> io::Result<Option<Event>> {
        poll_crossterm(READ_WAIT)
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
mod platform {
    use super::{Event, InputSource, InputWake, READ_WAIT, poll_crossterm};
    use std::io;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::time::Duration;

    pub(super) enum TtyFd {
        Stdin,
        Owned(OwnedFd),
        None,
    }

    impl TtyFd {
        fn open() -> Self {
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
    }

    pub(super) struct UnixWaker {
        wake_tx: io::PipeWriter,
    }

    impl InputWake for UnixWaker {
        fn wake(&self) {
            let byte = 1u8;
            loop {
                let written = unsafe {
                    libc::write(self.wake_tx.as_raw_fd(), (&byte as *const u8).cast(), 1)
                };
                if written < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
        }
    }

    pub(super) struct UnixSource {
        wake_rx: io::PipeReader,
        tty: TtyFd,
    }

    impl UnixSource {
        pub(super) fn with_tty(tty: TtyFd) -> io::Result<(Self, UnixWaker)> {
            let (wake_rx, wake_tx) = io::pipe()?;
            crate::command::prepare_pipe(&wake_rx)?;
            crate::command::prepare_pipe(&wake_tx)?;
            Ok((Self { wake_rx, tty }, UnixWaker { wake_tx }))
        }
    }

    pub(super) fn create() -> io::Result<(UnixSource, UnixWaker)> {
        UnixSource::with_tty(TtyFd::open())
    }

    fn drain_pipe(fd: libc::c_int) {
        let mut buf = [0u8; 64];
        loop {
            let count = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if count > 0 {
                continue;
            }
            if count < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
    }

    impl InputSource for UnixSource {
        fn poll_now(&mut self) -> io::Result<Option<Event>> {
            if self.tty.as_raw_fd().is_none() {
                return Ok(None);
            }
            poll_crossterm(Duration::ZERO)
        }

        fn wait_next(&mut self) -> io::Result<Option<Event>> {
            let tty_fd = self.tty.as_raw_fd();
            if tty_fd.is_some()
                && let Some(event) = poll_crossterm(Duration::ZERO)?
            {
                return Ok(Some(event));
            }

            let wake_fd = self.wake_rx.as_raw_fd();
            let (mut fds, nfds, tty_index, wake_index) = match tty_fd {
                Some(tty_fd) => (
                    [
                        libc::pollfd {
                            fd: tty_fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: wake_fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                    ],
                    2 as libc::nfds_t,
                    Some(0usize),
                    1usize,
                ),
                None => (
                    [
                        libc::pollfd {
                            fd: wake_fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: -1,
                            events: 0,
                            revents: 0,
                        },
                    ],
                    1 as libc::nfds_t,
                    None,
                    0usize,
                ),
            };

            let ready = unsafe { libc::poll(fds.as_mut_ptr(), nfds, -1) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    return Ok(None);
                }
                return Err(error);
            }

            if fds[wake_index].revents != 0 {
                drain_pipe(wake_fd);
                return Ok(None);
            }

            let Some(tty_index) = tty_index else {
                return Ok(None);
            };
            let tty_revents = fds[tty_index].revents;
            if tty_revents == 0 {
                return Ok(None);
            }
            if tty_revents & libc::POLLNVAL != 0 {
                return Err(io::Error::from_raw_os_error(libc::EBADF));
            }
            if tty_revents & (libc::POLLHUP | libc::POLLERR) != 0 {
                if let Some(event) = poll_crossterm(Duration::ZERO)? {
                    return Ok(Some(event));
                }
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Terminal input closed",
                ));
            }

            poll_crossterm(READ_WAIT)
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::{Event, InputSource, InputWake, READ_WAIT, poll_crossterm};
    use std::io;
    use std::sync::Arc;
    use std::time::Duration;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            Console::{GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE},
            Threading::{
                CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
            },
        },
    };

    struct WinEvent(HANDLE);

    unsafe impl Send for WinEvent {}
    unsafe impl Sync for WinEvent {}

    impl WinEvent {
        fn new() -> io::Result<Self> {
            let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
            if handle.is_null() {
                Err(io::Error::last_os_error())
            } else {
                Ok(Self(handle))
            }
        }

        fn set(&self) {
            unsafe {
                SetEvent(self.0);
            }
        }
    }

    impl Drop for WinEvent {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    pub(super) struct WindowsWaker {
        event: Arc<WinEvent>,
    }

    impl InputWake for WindowsWaker {
        fn wake(&self) {
            self.event.set();
        }
    }

    pub(super) struct WindowsSource {
        wake_event: Arc<WinEvent>,
        console_in: Option<isize>,
    }

    fn console_input_handle() -> Option<HANDLE> {
        let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut mode = 0u32;
        if unsafe { GetConsoleMode(handle, &mut mode) } != 0 {
            Some(handle)
        } else {
            None
        }
    }

    pub(super) fn create() -> io::Result<(WindowsSource, WindowsWaker)> {
        let wake_event = Arc::new(WinEvent::new()?);
        let console_in = console_input_handle().map(|handle| handle as isize);
        Ok((
            WindowsSource {
                wake_event: Arc::clone(&wake_event),
                console_in,
            },
            WindowsWaker { event: wake_event },
        ))
    }

    impl InputSource for WindowsSource {
        fn poll_now(&mut self) -> io::Result<Option<Event>> {
            poll_crossterm(Duration::ZERO)
        }

        fn wait_next(&mut self) -> io::Result<Option<Event>> {
            if let Some(event) = poll_crossterm(Duration::ZERO)? {
                return Ok(Some(event));
            }
            match self.console_in {
                Some(console_in) => {
                    let handles = [console_in as HANDLE, self.wake_event.0];
                    let result = unsafe {
                        WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE)
                    };
                    if result == WAIT_OBJECT_0 {
                        poll_crossterm(Duration::ZERO)
                    } else if result == WAIT_OBJECT_0 + 1 {
                        Ok(None)
                    } else {
                        Err(io::Error::last_os_error())
                    }
                }
                None => {
                    let result = unsafe {
                        WaitForSingleObject(self.wake_event.0, READ_WAIT.as_millis() as u32)
                    };
                    match result {
                        WAIT_OBJECT_0 => Ok(None),
                        WAIT_TIMEOUT => poll_crossterm(Duration::ZERO),
                        _ => Err(io::Error::last_os_error()),
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct State {
    paused: bool,
    stop: bool,
    pause_ack: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
struct Control {
    state: Mutex<State>,
    changed: Condvar,
}

/// The only crossterm reader. Pause is acknowledged after any in-progress read
/// finishes, so a terminal worker never competes with a detached EventStream.
pub(in crate::tui) struct InputReader {
    control: Arc<Control>,
    waker: Box<dyn InputWake>,
    receiver: mpsc::Receiver<io::Result<Event>>,
    worker: Option<tokio::task::JoinHandle<()>>,
}

impl InputReader {
    pub(in crate::tui) fn start() -> Self {
        match platform::create() {
            Ok((source, waker)) => Self::with_source(source, waker),
            Err(error) => {
                log::warn!("Fallback to polling terminal input: {error}");
                Self::with_source(PollingSource, NoopWake)
            }
        }
    }

    fn with_source(mut source: impl InputSource, waker: impl InputWake) -> Self {
        let control = Arc::new(Control::default());
        let worker_control = control.clone();
        let (sender, receiver) = mpsc::channel(INPUT_CAPACITY);
        let worker = tokio::task::spawn_blocking(move || {
            let mut pending = None;
            let mut failed = false;
            loop {
                let mut state = worker_control.state.lock().unwrap();
                if state.stop {
                    break;
                }
                if state.paused {
                    pending = None;
                    // Crossterm may have parsed several events from one OS read.
                    // Discard that pre-handoff typeahead before acknowledging pause.
                    // Check shutdown between batches without locking during reads.
                    drop(state);
                    let mut drained = false;
                    let mut failure = None;
                    for _ in 0..PAUSE_DRAIN_BATCH {
                        match source.poll_now() {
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
                            pending = Some(message);
                            // next_event and control changes notify under the same mutex.
                            drop(worker_control.changed.wait(state).unwrap());
                            continue;
                        }
                    }
                }
                drop(state);
                // Never drain/reset the wake primitive before blocking: any control
                // wake sent after `drop(state)` must remain pending for `wait_next`.
                match source.wait_next() {
                    Ok(Some(event)) => pending = Some(Ok(event)),
                    Ok(None) => {}
                    Err(error) => {
                        failed = true;
                        pending = Some(Err(error));
                    }
                }
            }
        });
        Self {
            control,
            waker: Box::new(waker),
            receiver,
            worker: Some(worker),
        }
    }

    pub(in crate::tui) async fn next_event(&mut self) -> Option<io::Result<Event>> {
        let event = self.receiver.recv().await;
        {
            let _state = self.control.state.lock().unwrap();
            self.control.changed.notify_all();
        }
        if event.is_none() && self.worker.is_some() {
            std::future::poll_fn(|cx| self.poll_finished(cx)).await;
        }
        event
    }

    pub(in crate::tui) async fn pause(&mut self) -> anyhow::Result<()> {
        self.request_pause()
            .await
            .map_err(|_| anyhow::anyhow!("Terminal input stopped before pause acknowledgement"))?;
        while self.receiver.try_recv().is_ok() {}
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
                self.waker.wake();
            }
        }
        self.control.changed.notify_all();
        // Pre-handoff keystrokes must not become shortcuts after terminal return.
        while self.receiver.try_recv().is_ok() {}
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
        self.waker.wake();
        self.control.changed.notify_all();
    }

    pub(in crate::tui) fn has_worker(&self) -> bool {
        self.worker.is_some()
    }

    pub(in crate::tui) fn poll_finished(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        let Some(worker) = self.worker.as_mut() else {
            return Poll::Pending;
        };
        match Pin::new(worker).poll(cx) {
            Poll::Ready(result) => {
                self.worker = None;
                if let Err(error) = result {
                    log::warn!("Terminal input worker: {error}");
                }
                Poll::Ready(())
            }
            Poll::Pending => Poll::Pending,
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
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct TestWake {
        woken: Mutex<bool>,
        cv: Condvar,
    }

    impl TestWake {
        fn wait(&self) {
            let mut woken = self.woken.lock().unwrap();
            while !*woken {
                woken = self.cv.wait(woken).unwrap();
            }
            *woken = false;
        }
    }

    impl InputWake for Arc<TestWake> {
        fn wake(&self) {
            let mut woken = self.woken.lock().unwrap();
            *woken = true;
            self.cv.notify_all();
        }
    }

    struct FnSource<P, W> {
        poll: P,
        wait: W,
    }

    impl<P, W> InputSource for FnSource<P, W>
    where
        P: FnMut() -> io::Result<Option<Event>> + Send + 'static,
        W: FnMut() -> io::Result<Option<Event>> + Send + 'static,
    {
        fn poll_now(&mut self) -> io::Result<Option<Event>> {
            (self.poll)()
        }

        fn wait_next(&mut self) -> io::Result<Option<Event>> {
            (self.wait)()
        }
    }

    #[tokio::test]
    async fn pause_waits_for_in_progress_read_before_acknowledging() {
        let (entered, reading) = oneshot::channel();
        let (finish, wait) = std::sync::mpsc::sync_channel(1);
        let mut entered = Some(entered);
        let wake = Arc::new(TestWake::default());
        let worker_wake = Arc::clone(&wake);
        let mut input = InputReader::with_source(
            FnSource {
                poll: || Ok(None),
                wait: move || {
                    if let Some(entered) = entered.take() {
                        entered.send(()).unwrap();
                        wait.recv().unwrap();
                        Ok(Some(Event::Key(KeyEvent::new(
                            KeyCode::Char('x'),
                            KeyModifiers::NONE,
                        ))))
                    } else {
                        worker_wake.wait();
                        Ok(None)
                    }
                },
            },
            wake,
        );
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
        input.begin_shutdown();
        tokio::time::timeout(
            Duration::from_secs(2),
            std::future::poll_fn(|cx| input.poll_finished(cx)),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn pause_ack_stops_actual_reads_and_shutdown_reaps_worker() {
        let reads = Arc::new(AtomicUsize::new(0));
        let count = reads.clone();
        let wake = Arc::new(TestWake::default());
        let worker_wake = Arc::clone(&wake);
        let mut input = InputReader::with_source(
            FnSource {
                poll: || Ok(None),
                wait: move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    worker_wake.wait();
                    Ok(None)
                },
            },
            wake,
        );
        tokio::time::timeout(Duration::from_secs(1), input.request_pause())
            .await
            .unwrap()
            .unwrap();
        let paused_count = reads.load(Ordering::SeqCst);
        tokio::time::sleep(READ_WAIT * 2).await;
        assert_eq!(reads.load(Ordering::SeqCst), paused_count);
        input.resume();
        tokio::time::timeout(Duration::from_secs(1), async {
            while reads.load(Ordering::SeqCst) <= paused_count {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        input.begin_shutdown();
        tokio::time::timeout(
            Duration::from_secs(1),
            std::future::poll_fn(|cx| input.poll_finished(cx)),
        )
        .await
        .unwrap();
        assert!(!input.has_worker());
    }

    #[tokio::test]
    async fn pause_discards_all_buffered_input_and_accepts_new_input_after_resume() {
        #[derive(Default)]
        struct Queue {
            items: VecDeque<Event>,
            woken: bool,
        }
        struct TestQueue {
            inner: Mutex<Queue>,
            cv: Condvar,
        }
        impl TestQueue {
            fn push(&self, event: Event) {
                let mut queue = self.inner.lock().unwrap();
                queue.items.push_back(event);
                self.cv.notify_all();
            }
            fn try_pop(&self) -> Option<Event> {
                self.inner.lock().unwrap().items.pop_front()
            }
            fn wait_pop(&self) -> Option<Event> {
                let mut queue = self.inner.lock().unwrap();
                loop {
                    if let Some(event) = queue.items.pop_front() {
                        return Some(event);
                    }
                    if queue.woken {
                        queue.woken = false;
                        return None;
                    }
                    queue = self.cv.wait(queue).unwrap();
                }
            }
        }
        impl InputWake for Arc<TestQueue> {
            fn wake(&self) {
                let mut queue = self.inner.lock().unwrap();
                queue.woken = true;
                self.cv.notify_all();
            }
        }

        let queue = Arc::new(TestQueue {
            inner: Mutex::new(Queue::default()),
            cv: Condvar::new(),
        });
        let old_event = Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        for _ in 0..500 {
            queue.push(old_event.clone());
        }
        let count = Arc::new(AtomicUsize::new(0));
        let poll_queue = Arc::clone(&queue);
        let poll_count = Arc::clone(&count);
        let wait_queue = Arc::clone(&queue);
        let wait_count = Arc::clone(&count);
        let mut input = InputReader::with_source(
            FnSource {
                poll: move || {
                    Ok(poll_queue.try_pop().inspect(|_| {
                        poll_count.fetch_add(1, Ordering::SeqCst);
                    }))
                },
                wait: move || {
                    Ok(wait_queue.wait_pop().inspect(|_| {
                        wait_count.fetch_add(1, Ordering::SeqCst);
                    }))
                },
            },
            Arc::clone(&queue),
        );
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
        queue.push(new_event.clone());
        input.resume();
        let received = tokio::time::timeout(Duration::from_secs(1), input.next_event())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(received, new_event);
        input.begin_shutdown();
        tokio::time::timeout(
            Duration::from_secs(1),
            std::future::poll_fn(|cx| input.poll_finished(cx)),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn continuous_input_delays_pause_but_shutdown_cancels_and_reaps_worker() {
        let draining = Arc::new(AtomicUsize::new(0));
        let count = draining.clone();
        let key = || Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        let mut input = InputReader::with_source(
            FnSource {
                poll: move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(Some(key()))
                },
                wait: move || Ok(Some(key())),
            },
            NoopWake,
        );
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
        input.begin_shutdown();
        assert!(paused.await.is_err());
        tokio::time::timeout(
            Duration::from_secs(1),
            std::future::poll_fn(|cx| input.poll_finished(cx)),
        )
        .await
        .unwrap();
        assert!(!input.has_worker());
    }

    #[tokio::test]
    async fn blocking_wait_wakes_immediately_on_pause_and_shutdown_without_input() {
        let wait_calls = Arc::new(AtomicUsize::new(0));
        let calls = Arc::clone(&wait_calls);
        let wake = Arc::new(TestWake::default());
        let worker_wake = Arc::clone(&wake);
        let mut input = InputReader::with_source(
            FnSource {
                poll: || Ok(None),
                wait: move || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    // Blocks indefinitely without any timeout; only control wake unblocks it.
                    worker_wake.wait();
                    Ok(None)
                },
            },
            wake,
        );

        tokio::time::timeout(Duration::from_secs(1), async {
            while wait_calls.load(Ordering::SeqCst) < 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();

        // While idle, the worker stays blocked with zero periodic re-entry.
        tokio::time::sleep(READ_WAIT * 2).await;
        assert_eq!(wait_calls.load(Ordering::SeqCst), 1);

        tokio::time::timeout(Duration::from_millis(500), input.request_pause())
            .await
            .expect("request_pause must wake a blocking wait immediately")
            .unwrap();

        input.resume();
        tokio::time::timeout(Duration::from_secs(1), async {
            while wait_calls.load(Ordering::SeqCst) < 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(READ_WAIT * 2).await;
        assert_eq!(wait_calls.load(Ordering::SeqCst), 2);

        input.begin_shutdown();
        tokio::time::timeout(
            Duration::from_millis(500),
            std::future::poll_fn(|cx| input.poll_finished(cx)),
        )
        .await
        .expect("begin_shutdown must wake a blocking wait immediately");
        assert!(!input.has_worker());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_wake_pipe_unblocks_indefinite_poll_on_pause_and_shutdown() {
        let (source, waker) = platform::UnixSource::with_tty(platform::TtyFd::None).unwrap();
        let mut input = InputReader::with_source(source, waker);

        // Give the worker a moment to enter indefinite libc::poll.
        tokio::time::sleep(Duration::from_millis(20)).await;

        tokio::time::timeout(Duration::from_millis(500), input.request_pause())
            .await
            .expect("Unix wake pipe must unblock poll on request_pause")
            .unwrap();

        input.resume();
        tokio::time::sleep(Duration::from_millis(20)).await;

        input.begin_shutdown();
        tokio::time::timeout(
            Duration::from_millis(500),
            std::future::poll_fn(|cx| input.poll_finished(cx)),
        )
        .await
        .expect("Unix wake pipe must unblock poll on begin_shutdown");
        assert!(!input.has_worker());
    }
}
