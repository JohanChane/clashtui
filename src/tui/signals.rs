use anyhow::Result;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::event::{SignalEvent, UiTx};
use super::term::CancelToken;

pub(in crate::tui) struct Signals {
    commands: Option<crate::command::SignalGuard>,
    #[cfg(unix)]
    previous: Vec<(libc::c_int, libc::sigaction)>,
}

#[cfg(unix)]
static SUSPEND: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
static CONTINUE: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
pub(in crate::tui) fn clear_pending_job_control() {
    SUSPEND.store(false, Ordering::SeqCst);
    CONTINUE.store(false, Ordering::SeqCst);
}

#[cfg(unix)]
extern "C" fn receive(signal: libc::c_int) {
    // Only lock-free atomic stores and async-signal-safe wake are allowed
    // inside the signal handler; delivery runs on the `clashtui-signals` thread.
    match signal {
        libc::SIGTSTP => SUSPEND.store(true, Ordering::SeqCst),
        libc::SIGCONT => CONTINUE.store(true, Ordering::SeqCst),
        _ => return,
    }
    crate::command::notify_signal();
}

impl Signals {
    pub fn start(
        cancel: CancelToken,
        tx: UiTx,
        #[cfg(unix)] external: Arc<AtomicBool>,
    ) -> Result<Self> {
        Self::start_with_shutdown(
            cancel,
            tx,
            #[cfg(unix)]
            external,
            Arc::new(AtomicBool::new(false)),
        )
    }

    fn start_with_shutdown(
        cancel: CancelToken,
        tx: UiTx,
        #[cfg(unix)] external: Arc<AtomicBool>,
        extra_shutdown: Arc<AtomicBool>,
    ) -> Result<Self> {
        #[cfg(unix)]
        clear_pending_job_control();

        #[cfg(unix)]
        let previous = {
            use libc::{SIGCONT, SIGTSTP};
            let mut previous = Vec::new();
            // Do not register SIGWINCH here: crossterm's InputReader delivers Event::Resize
            // natively, and Coordinator::handoff / suspend calls terminal.autoresize() on return.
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

        let wake_cancel = cancel.clone();
        #[cfg(unix)]
        let on_wake = move || {
            wake_cancel.notify();
            if crate::command::shutdown_requested() || extra_shutdown.load(Ordering::Acquire) {
                tx.signal(SignalEvent::Shutdown);
                return;
            }
            let is_ext = external.load(Ordering::Acquire);
            if SUSPEND.swap(false, Ordering::SeqCst) && !is_ext {
                tx.signal(SignalEvent::Suspend);
            }
            if CONTINUE.swap(false, Ordering::SeqCst) && !is_ext {
                tx.signal(SignalEvent::Continue);
            }
        };
        #[cfg(not(unix))]
        let on_wake = move || {
            wake_cancel.notify();
            if crate::command::shutdown_requested() || extra_shutdown.load(Ordering::Acquire) {
                tx.signal(SignalEvent::Shutdown);
            }
        };
        let commands = match crate::command::signal_scope_with_wake(cancel.flag(), on_wake) {
            Ok(guard) => guard,
            Err(err) => {
                #[cfg(unix)]
                for (signal, action) in &previous {
                    unsafe {
                        libc::sigaction(*signal, action, std::ptr::null_mut());
                    }
                }
                return Err(err);
            }
        };

        Ok(Self {
            commands: Some(commands),
            #[cfg(unix)]
            previous,
        })
    }

    pub fn finish_for_exit(mut self) {
        if let Some(commands) = self.commands.take() {
            commands.finish_for_exit();
        }
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        #[cfg(unix)]
        for (signal, action) in &self.previous {
            unsafe {
                libc::sigaction(*signal, action, std::ptr::null_mut());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::event::{UiBus, UiMsg};
    use std::time::Duration;

    #[cfg(unix)]
    #[test]
    fn signals_forward_suspend_continue_respect_external_lease_and_shutdown() {
        let _serial = crate::command::SIGNAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        crate::test_support::block_on(async {
            let (tx, mut rx) = UiBus::channel();
            let external = Arc::new(AtomicBool::new(false));
            let cancel = CancelToken::new();
            let shutdown = Arc::new(AtomicBool::new(false));
            let _signals = Signals::start_with_shutdown(
                cancel.clone(),
                tx,
                Arc::clone(&external),
                Arc::clone(&shutdown),
            )
            .unwrap();

            // 1. SIGTSTP and SIGCONT during TUI ownership emit SignalEvent without cancelling commands.
            use nix::sys::signal::{Signal, raise};
            raise(Signal::SIGTSTP).unwrap();
            let msg = tokio::time::timeout(Duration::from_millis(500), rx.recv())
                .await
                .expect("SIGTSTP should emit immediately")
                .unwrap();
            assert!(matches!(msg, UiMsg::Signal(SignalEvent::Suspend)));

            raise(Signal::SIGCONT).unwrap();
            let msg = tokio::time::timeout(Duration::from_millis(500), rx.recv())
                .await
                .expect("SIGCONT should emit immediately")
                .unwrap();
            assert!(matches!(msg, UiMsg::Signal(SignalEvent::Continue)));
            assert!(!cancel.is_cancelled());

            // 2. SIGTSTP / SIGCONT while external terminal lease is active must NOT trigger TUI events.
            external.store(true, Ordering::Release);
            raise(Signal::SIGTSTP).unwrap();
            raise(Signal::SIGCONT).unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert!(rx.try_recv().is_none());
            external.store(false, Ordering::Release);

            // 3. Shutdown wake sends SignalEvent::Shutdown directly from clashtui-signals.
            shutdown.store(true, Ordering::Release);
            crate::command::notify_signal();
            let msg = tokio::time::timeout(Duration::from_millis(500), rx.recv())
                .await
                .expect("shutdown should emit SignalEvent::Shutdown")
                .unwrap();
            assert!(matches!(msg, UiMsg::Signal(SignalEvent::Shutdown)));
        });
    }

    #[cfg(not(unix))]
    #[test]
    fn signals_forward_shutdown_on_wake() {
        let _serial = crate::command::SIGNAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        crate::test_support::block_on(async {
            let (tx, mut rx) = UiBus::channel();
            let cancel = CancelToken::new();
            let shutdown = Arc::new(AtomicBool::new(false));
            let _signals =
                Signals::start_with_shutdown(cancel.clone(), tx, Arc::clone(&shutdown)).unwrap();

            crate::command::notify_signal();
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert!(rx.try_recv().is_none());

            shutdown.store(true, Ordering::Release);
            crate::command::notify_signal();
            let msg = tokio::time::timeout(Duration::from_millis(500), rx.recv())
                .await
                .expect("shutdown should emit SignalEvent::Shutdown")
                .unwrap();
            assert!(matches!(msg, UiMsg::Signal(SignalEvent::Shutdown)));
        });
    }
}
