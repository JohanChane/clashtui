use anyhow::Result;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::bus::UiTx;
use super::term::{CancelToken, TerminalClient};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::tui) enum SignalEvent {
    #[cfg(unix)]
    Continue,
    Shutdown,
}

pub struct Signals {
    _commands: crate::command::SignalGuard,
    #[cfg(unix)]
    previous: Vec<(libc::c_int, libc::sigaction)>,
    task: Option<tokio::task::JoinHandle<()>>,
    closing: Arc<AtomicBool>,
    notify: Arc<tokio::sync::Notify>,
}

#[cfg(unix)]
static SUSPEND: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
static CONTINUE: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn receive(signal: libc::c_int) {
    // Only lock-free atomic stores and async-signal-safe wake are allowed
    // in the signal handler. Terminal changes, task creation and logging happen
    // in normal execution.
    match signal {
        libc::SIGTSTP => SUSPEND.store(true, Ordering::SeqCst),
        libc::SIGCONT => CONTINUE.store(true, Ordering::SeqCst),
        _ => return,
    }
    crate::command::notify_signal();
}

impl Signals {
    pub async fn shutdown(&mut self) {
        self.closing.store(true, Ordering::Release);
        self.notify.notify_one();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }

    pub fn start(cancel: CancelToken, tx: UiTx, term: TerminalClient) -> Result<Self> {
        Self::start_with_shutdown(cancel, tx, term, Arc::new(AtomicBool::new(false)))
    }

    fn start_with_shutdown(
        cancel: CancelToken,
        tx: UiTx,
        term: TerminalClient,
        extra_shutdown: Arc<AtomicBool>,
    ) -> Result<Self> {
        let notify = Arc::new(tokio::sync::Notify::new());
        let wake = Arc::clone(&notify);
        let wake_cancel = cancel.clone();
        let commands = crate::command::signal_scope_with_wake(cancel.flag(), move || {
            wake_cancel.notify();
            wake.notify_one();
        })?;

        #[cfg(unix)]
        let previous = {
            use libc::{SIGCONT, SIGTSTP};
            let mut previous = Vec::new();
            // Do not register SIGWINCH here: crossterm's InputReader delivers Event::Resize
            // natively, and Coordinator::handoff calls terminal.autoresize() on return.
            for signal in [SIGTSTP, SIGCONT] {
                let mut action = unsafe { std::mem::zeroed::<libc::sigaction>() };
                let mut old = unsafe { std::mem::zeroed::<libc::sigaction>() };
                action.sa_sigaction = receive as *const () as usize;
                action.sa_flags = libc::SA_RESTART;
                unsafe {
                    libc::sigemptyset(&mut action.sa_mask);
                }
                if unsafe { libc::sigaction(signal, &action, &mut old) } != 0 {
                    let error = std::io::Error::last_os_error();
                    for (registered, old) in &previous {
                        unsafe {
                            libc::sigaction(*registered, old, std::ptr::null_mut());
                        }
                    }
                    return Err(error.into());
                }
                previous.push((signal, old));
            }
            previous
        };

        let closing = Arc::new(AtomicBool::new(false));
        let closed = Arc::clone(&closing);
        let task_notify = Arc::clone(&notify);
        let task = tokio::runtime::Handle::try_current().ok().map(|runtime| {
            runtime.spawn(async move {
                #[cfg(unix)]
                let mut worker: Option<tokio::task::JoinHandle<()>> = None;
                #[cfg(not(unix))]
                let _ = &term;
                loop {
                    if closed.load(Ordering::Acquire) {
                        break;
                    }
                    if crate::command::shutdown_requested()
                        || extra_shutdown.load(Ordering::Acquire)
                    {
                        cancel.notify();
                        tx.signal(SignalEvent::Shutdown);
                        break;
                    }
                    #[cfg(unix)]
                    {
                        if worker.as_ref().is_some_and(|task| task.is_finished()) {
                            let _ = worker.take().unwrap().await;
                        }
                        if SUSPEND.swap(false, Ordering::SeqCst)
                            && worker.is_none()
                            && !term.is_external()
                        {
                            let cancel = cancel.clone();
                            let term = term.clone();
                            worker = Some(tokio::task::spawn_blocking(move || {
                                if let Err(error) = term.suspend(&cancel) {
                                    log::warn!("Could not suspend terminal: {error:#}");
                                }
                            }));
                        }
                        if CONTINUE.swap(false, Ordering::SeqCst) && !term.is_external() {
                            tx.signal(SignalEvent::Continue);
                        }
                    }
                    #[cfg(unix)]
                    if let Some(active) = worker.as_mut() {
                        use std::future::Future;
                        use std::task::Poll;

                        let mut notified = std::pin::pin!(task_notify.notified());
                        let done = std::future::poll_fn(|cx| {
                            if notified.as_mut().poll(cx).is_ready() {
                                return Poll::Ready(false);
                            }
                            if std::pin::Pin::new(&mut *active).poll(cx).is_ready() {
                                return Poll::Ready(true);
                            }
                            Poll::Pending
                        })
                        .await;
                        if done {
                            worker = None;
                        }
                    } else {
                        task_notify.notified().await;
                    }
                    #[cfg(not(unix))]
                    task_notify.notified().await;
                }
                #[cfg(unix)]
                if let Some(worker) = worker {
                    let _ = worker.await;
                }
            })
        });
        Ok(Self {
            _commands: commands,
            #[cfg(unix)]
            previous,
            task,
            closing,
            notify,
        })
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
        #[cfg(unix)]
        for (signal, action) in &self.previous {
            unsafe {
                libc::sigaction(*signal, action, std::ptr::null_mut());
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::tui::bus::{UiBus, UiMsg};
    use crate::tui::term::Coordinator;
    use std::time::Duration;

    #[test]
    fn signals_forward_continue_respect_external_lease_and_shutdown() {
        crate::test_support::block_on(async {
            let (tx, mut rx) = UiBus::channel();
            let (_coordinator, client) = Coordinator::new(tx.clone());
            let cancel = CancelToken::new().unwrap();
            let shutdown = Arc::new(AtomicBool::new(false));
            let mut signals = Signals::start_with_shutdown(
                cancel.clone(),
                tx,
                client.clone(),
                Arc::clone(&shutdown),
            )
            .unwrap();
            tokio::task::yield_now().await;

            // 1. SIGCONT during TUI ownership emits SignalEvent::Continue without cancelling commands.
            assert_eq!(unsafe { libc::raise(libc::SIGCONT) }, 0);
            let msg = tokio::time::timeout(Duration::from_millis(500), rx.recv())
                .await
                .expect("SIGCONT should emit immediately")
                .unwrap();
            assert!(matches!(msg, UiMsg::Signal(SignalEvent::Continue)));
            assert!(!cancel.is_cancelled());

            // 2. SIGCONT while external terminal lease is active must NOT trigger TUI redraw.
            client.set_external_for_test(true);
            assert_eq!(unsafe { libc::raise(libc::SIGCONT) }, 0);
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert!(rx.try_recv().is_none());
            client.set_external_for_test(false);

            // 3. Shutdown wake sends SignalEvent::Shutdown and ends task promptly.
            shutdown.store(true, Ordering::Release);
            signals.notify.notify_one();
            let msg = tokio::time::timeout(Duration::from_millis(500), rx.recv())
                .await
                .expect("shutdown should emit SignalEvent::Shutdown")
                .unwrap();
            assert!(matches!(msg, UiMsg::Signal(SignalEvent::Shutdown)));

            tokio::time::timeout(Duration::from_millis(500), signals.shutdown())
                .await
                .expect("Signals::shutdown should complete immediately");
        });
    }
}
