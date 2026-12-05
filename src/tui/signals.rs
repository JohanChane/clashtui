use anyhow::Result;

pub struct Signals {
    _commands: crate::command::SignalGuard,
    #[cfg(unix)]
    previous: Vec<(libc::c_int, libc::sigaction)>,
    task: Option<tokio::task::JoinHandle<()>>,
    closing: std::sync::Arc<std::sync::atomic::AtomicBool>,
    notify: std::sync::Arc<tokio::sync::Notify>,
}

#[cfg(unix)]
static SUSPEND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(unix)]
static CONTINUE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(unix)]
static RESIZE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn take_resize() -> bool {
    #[cfg(unix)]
    {
        RESIZE.swap(false, std::sync::atomic::Ordering::SeqCst)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[cfg(unix)]
extern "C" fn receive(signal: libc::c_int) {
    use std::sync::atomic::Ordering;
    // Only lock-free atomic stores/loads and async-signal-safe wake are allowed
    // in the signal handler. Terminal changes, task creation and logging happen
    // in normal execution.
    match signal {
        libc::SIGTSTP => SUSPEND.store(true, Ordering::SeqCst),
        libc::SIGCONT => CONTINUE.store(true, Ordering::SeqCst),
        libc::SIGWINCH => RESIZE.store(true, Ordering::SeqCst),
        _ => return,
    }
    crate::command::notify_signal();
}

impl Signals {
    pub async fn shutdown(&mut self) {
        self.closing
            .store(true, std::sync::atomic::Ordering::Release);
        self.notify.notify_one();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
    pub fn start(cancel: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Result<Self> {
        let notify = std::sync::Arc::new(tokio::sync::Notify::new());
        let wake = std::sync::Arc::clone(&notify);
        #[cfg(unix)]
        let commands = crate::command::signal_scope_with_wake(cancel.clone(), move || {
            wake.notify_one();
        })?;
        #[cfg(not(unix))]
        let commands = crate::command::signal_scope_with_wake(cancel, move || {
            wake.notify_one();
        })?;
        #[cfg(unix)]
        let previous = {
            use libc::{SIGCONT, SIGTSTP, SIGWINCH};
            let mut previous = Vec::new();
            for signal in [SIGTSTP, SIGCONT, SIGWINCH] {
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
        let closing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let closed = closing.clone();
        let task_notify = std::sync::Arc::clone(&notify);
        let task = tokio::runtime::Handle::try_current().ok().map(|runtime| {
            runtime.spawn(async move {
                use std::sync::atomic::Ordering;
                #[cfg(unix)]
                let mut worker: Option<tokio::task::JoinHandle<()>> = None;
                loop {
                    if closed.load(Ordering::Acquire) {
                        break;
                    }
                    if crate::command::shutdown_requested() {
                        super::app::WAKE_UI.notify_one();
                        break;
                    }
                    #[cfg(unix)]
                    {
                        if worker.as_ref().is_some_and(|task| task.is_finished()) {
                            let _ = worker.take().unwrap().await;
                        }
                        if RESIZE.load(Ordering::SeqCst) {
                            super::app::WAKE_UI.notify_one();
                        }
                        if SUSPEND.swap(false, Ordering::SeqCst)
                            && worker.is_none()
                            && !super::term::is_external()
                        {
                            let cancel = cancel.clone();
                            worker = Some(tokio::task::spawn_blocking(move || {
                                if let Err(error) = super::term::suspend(&cancel) {
                                    log::warn!("Could not suspend terminal: {error:#}");
                                }
                            }));
                        }
                        if CONTINUE.swap(false, Ordering::SeqCst) {
                            super::app::FULL_RENDER.notify_one();
                        }
                    }
                    #[cfg(unix)]
                    if let Some(active) = worker.as_mut() {
                        tokio::select! {
                            _ = task_notify.notified() => {}
                            _ = active => {
                                worker = None;
                            }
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
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::Duration;

    #[test]
    fn signals_wake_on_resize_continue_and_shutdown_without_timer() {
        const CHILD: &str = "CLASHTUI_TEST_SIGNALS_EVENT_WAKE";
        // Signal handlers, WAKE_UI, FULL_RENDER and SHUTDOWN are process-global.
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tui::signals::tests::signals_wake_on_resize_continue_and_shutdown_without_timer",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let cancel = Arc::new(AtomicBool::new(false));
            let mut signals = Signals::start(cancel.clone()).unwrap();
            // Let the signal task reach `task_notify.notified().await`.
            tokio::task::yield_now().await;

            // Drain any stale permits before asserting fresh signal wakeups.
            let _ =
                tokio::time::timeout(Duration::ZERO, super::super::app::WAKE_UI.notified()).await;
            let _ = tokio::time::timeout(Duration::ZERO, super::super::app::FULL_RENDER.notified())
                .await;
            assert!(!take_resize());

            // 1. SIGWINCH sets RESIZE and wakes WAKE_UI without cancelling commands.
            assert_eq!(unsafe { libc::raise(libc::SIGWINCH) }, 0);
            tokio::time::timeout(
                Duration::from_millis(500),
                super::super::app::WAKE_UI.notified(),
            )
            .await
            .expect("SIGWINCH should wake WAKE_UI immediately");
            assert!(take_resize());
            assert!(!take_resize());
            assert!(!cancel.load(Ordering::Acquire));

            // 2. SIGCONT wakes FULL_RENDER without cancelling commands.
            assert_eq!(unsafe { libc::raise(libc::SIGCONT) }, 0);
            tokio::time::timeout(
                Duration::from_millis(500),
                super::super::app::FULL_RENDER.notified(),
            )
            .await
            .expect("SIGCONT should wake FULL_RENDER immediately");
            assert!(!cancel.load(Ordering::Acquire));

            // 3. Signals::shutdown() wakes the sleeping task immediately.
            tokio::time::timeout(Duration::from_millis(500), signals.shutdown())
                .await
                .expect("Signals::shutdown should complete immediately");

            // 4. SIGTERM sets shutdown_requested, cancels token, wakes WAKE_UI and exits task.
            let cancel = Arc::new(AtomicBool::new(false));
            let mut signals = Signals::start(cancel.clone()).unwrap();
            tokio::task::yield_now().await;
            let _ =
                tokio::time::timeout(Duration::ZERO, super::super::app::WAKE_UI.notified()).await;
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            tokio::time::timeout(
                Duration::from_millis(500),
                super::super::app::WAKE_UI.notified(),
            )
            .await
            .expect("SIGTERM should wake WAKE_UI immediately");
            assert!(crate::command::shutdown_requested());
            assert!(cancel.load(Ordering::Acquire));
            tokio::time::timeout(Duration::from_millis(500), signals.shutdown())
                .await
                .expect("Signals::shutdown after SIGTERM should complete immediately");
        });
    }
}
