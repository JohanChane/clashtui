use super::{
    CancelToken, Coordinator, FrameSink, SyncTerminal, handoff::should_pause,
    is_terminal_disconnected, raw_mode, sync::INITIAL_FRAME_CAPACITY,
};
use crate::command::{CommandError, CommandResult};
use crate::tui::event::{UiBus, UiMsg};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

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
    let ok_zero: CommandResult<std::process::ExitStatus> = Ok(crate::test_support::exit_status(0));
    let ok_fail: CommandResult<std::process::ExitStatus> = Ok(crate::test_support::exit_status(1));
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
    use crate::tui::{event::SignalEvent, input::InputReader};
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
                    // Return immediately without sleeping so `ExternalModeGuard::finish()` races
                    // ahead of the `clashtui-signals` router thread, matching real `SIGSTOP` wake.
                    Ok(())
                },
            )
            .await
            .unwrap();

        std::thread::sleep(Duration::from_millis(20));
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
