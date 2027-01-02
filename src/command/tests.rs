use super::*;

fn command(script: &str) -> CommandSpec {
    #[cfg(unix)]
    let (program, args) = ("/bin/sh", vec!["-c".into(), script.into()]);
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec!["/d".into(), "/s".into(), "/c".into(), script.into()],
    );
    CommandSpec {
        program: program.into(),
        args,
        cwd: Some(std::env::temp_dir()),
        envs: Vec::new(),
        stdin: Input::Closed,
        output: ProcessOutputMode::Capture {
            stdout_limit: OUTPUT_LIMIT,
            stderr_limit: OUTPUT_LIMIT,
            fail_on_stdout_overflow: false,
        },
        timeout: Some(Duration::from_secs(if cfg!(windows) { 10 } else { 5 })),
        keep_children_on_success: false,
    }
}

fn execute(spec: CommandSpec) -> CommandResult<ProcessOutput> {
    run(spec, &AtomicBool::new(false))
}

#[test]
fn spawn_failure_is_distinct_from_cancellation() {
    let mut spec = command("");
    spec.program = "/clashtui-test-no-such-program".into();
    let error = execute(spec).unwrap_err();
    assert_eq!(error.kind, CommandErrorKind::Spawn);
    assert!(error.status.is_none());
    let error = run(command(""), &AtomicBool::new(true)).unwrap_err();
    assert_eq!(error.kind, CommandErrorKind::Cancelled);
    assert!(error.status.is_none());
}

#[test]
fn captured_exit_130_is_not_a_cancellation() {
    let output = execute(command("exit 130")).unwrap();
    assert_eq!(output.status.code(), Some(130));
}

#[test]
fn diagnostics_escape_terminal_controls() {
    assert_eq!(
        display_output(b"hello\x1b]52;c;x\x07\n"),
        "hello\\u{1b}]52;c;x\\u{7}\n"
    );
}

#[test]
fn timeout_retains_partial_output_and_cancels_blocked_input() {
    #[cfg(unix)]
    let mut spec = command("printf before; printf problem >&2; exec sleep 30");
    #[cfg(windows)]
    let (_dir, mut spec) = {
        let dir = crate::test_support::TempDir::new("clashtui-timeout");
        std::fs::write(dir.join("out.bin"), b"before").unwrap();
        std::fs::write(dir.join("err.bin"), b"problem").unwrap();
        let mut spec = command("type out.bin & type err.bin 1>&2 & ping -n 31 127.0.0.1 >nul 2>&1");
        spec.cwd = Some(dir.to_path_buf());
        (dir, spec)
    };
    spec.stdin = Input::Bytes(vec![b'x'; 1024 * 1024]);
    let timeout = Duration::from_millis(250);
    let max_elapsed = Duration::from_secs(if cfg!(windows) { 6 } else { 3 });
    spec.timeout = Some(timeout);
    spec.keep_children_on_success = true;
    let start = Instant::now();
    let error = execute(spec).unwrap_err();
    assert_eq!(error.kind, CommandErrorKind::TimedOut);
    assert_eq!(error.captured.stdout, b"before");
    assert_eq!(error.captured.stderr, b"problem");
    assert!(start.elapsed() < max_elapsed);
}

#[test]
fn drains_both_streams_and_marks_truncation() {
    #[cfg(unix)]
    let spec = command("(head -c 100000 /dev/zero) & head -c 100000 /dev/zero >&2; wait; exit 7");
    #[cfg(windows)]
    let (_dir, spec) = {
        let dir = crate::test_support::TempDir::new("clashtui-drain");
        std::fs::write(dir.join("out.bin"), vec![b'x'; 100_000]).unwrap();
        std::fs::write(dir.join("err.bin"), vec![b'e'; 100_000]).unwrap();
        let mut spec = command("type out.bin & type err.bin 1>&2 & exit 7");
        spec.cwd = Some(dir.to_path_buf());
        (dir, spec)
    };
    let output = execute(spec).unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.captured.stdout.len(), OUTPUT_LIMIT);
    assert_eq!(output.captured.stderr.len(), OUTPUT_LIMIT);
    assert!(output.captured.stdout_truncated && output.captured.stderr_truncated);
}

#[cfg(unix)]
#[test]
fn stdin_is_utf8_literal_data_and_completion_includes_eof() {
    let text = "中文 'quotes' $(must-not-run) ${path}\r\n".repeat(4096);
    let mut spec = command("cat; printf '%s' \"$1\" >&2");
    spec.stdin = Input::Bytes(text.clone().into_bytes());
    spec.args.extend(["test".into(), "$(literal)".into()]);
    spec.output = ProcessOutputMode::Capture {
        stdout_limit: text.len(),
        stderr_limit: 100,
        fail_on_stdout_overflow: true,
    };
    let output = execute(spec).unwrap();
    assert_eq!(output.captured.stdout, text.as_bytes());
    assert_eq!(output.captured.stderr, b"$(literal)");
}

#[cfg(unix)]
#[test]
fn early_stdin_close_preserves_nonzero_exit() {
    for exit in [0, 7] {
        let mut spec = command(&format!("exec 0<&-; printf diagnostic >&2; exit {exit}"));
        spec.stdin = Input::Bytes(vec![b'x'; 1024 * 1024]);
        let output = execute(spec);
        if exit == 0 {
            let error = output.unwrap_err();
            assert_eq!(error.kind, CommandErrorKind::Io);
            assert_eq!(error.captured.stderr, b"diagnostic");
        } else {
            assert_eq!(output.unwrap().status.code(), Some(7));
        }
    }
}

#[cfg(unix)]
fn open_nonblocking_fifo(path: &std::path::Path) -> std::fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    nix::unistd::mkfifo(
        path,
        nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
    )
    .unwrap();
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .unwrap()
}

#[cfg(unix)]
fn wait_fifo_bytes(reader: &mut std::fs::File, expected: &[u8]) {
    use std::io::Read;
    let mut got = Vec::with_capacity(expected.len());
    let deadline = Instant::now() + Duration::from_secs(2);
    while got.len() < expected.len() {
        let mut byte = [0u8; 1];
        match reader.read(&mut byte) {
            Ok(1) => got.push(byte[0]),
            Ok(0) => thread::sleep(Duration::from_millis(5)),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "timed out waiting for FIFO data");
                thread::sleep(Duration::from_millis(5));
            }
            other => panic!("unexpected FIFO read: {other:?}"),
        }
    }
    assert_eq!(got, expected);
}

#[cfg(unix)]
fn wait_fifo_eof(reader: &mut std::fs::File) {
    use std::io::Read;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match reader.read(&mut [0]) {
            Ok(0) => break,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                assert!(
                    Instant::now() < deadline,
                    "child still holds the FIFO after cleanup"
                );
                thread::sleep(POLL_INTERVAL);
            }
            result => panic!("unexpected FIFO read after cleanup: {result:?}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn cancellation_retains_diagnostics_and_reaps_managed_children() {
    let dir = crate::test_support::TempDir::new("clashtui-cancel");
    let fifo = dir.join("fifo");
    let mut reader = open_nonblocking_fifo(&fifo);
    let mut spec = command("exec 3>\"$1\"; printf ready; printf go >&3; sleep 30 & wait");
    spec.args.extend(["test".into(), fifo.as_os_str().into()]);
    let cancel = AtomicBool::new(false);
    let error = thread::scope(|scope| {
        scope.spawn(|| {
            wait_fifo_bytes(&mut reader, b"go");
            // Wait briefly for stdout "ready" to hit the pipe buffer before cancelling.
            thread::sleep(Duration::from_millis(20));
            cancel.store(true, Ordering::Release);
        });
        run(spec, &cancel).unwrap_err()
    });
    assert_eq!(error.kind, CommandErrorKind::Cancelled);
    assert_eq!(error.captured.stdout, b"ready");
    wait_fifo_eof(&mut reader);
}

#[cfg(unix)]
#[test]
fn retained_children_do_not_extend_output_collection() {
    use std::io::Read;

    for keep in [false, true] {
        for exit in [0, 7] {
            let dir = crate::test_support::TempDir::new("clashtui-owner");
            let fifo = dir.join("fifo");
            let pid_file = dir.join("bg.pid");
            let mut reader = open_nonblocking_fifo(&fifo);
            let mut spec = command(
                "cat >/dev/null; exec 3>\"$1\"; sleep 30 & printf '%s' \"$!\" > \"$2\"; printf go >&3; printf parent; exit \"$3\"",
            );
            spec.stdin = Input::Bytes(b"input".to_vec());
            spec.args.extend([
                "test".into(),
                fifo.as_os_str().into(),
                pid_file.as_os_str().into(),
                exit.to_string().into(),
            ]);
            spec.keep_children_on_success = keep;
            let start = Instant::now();
            let output = execute(spec).unwrap();
            assert!(start.elapsed() < Duration::from_millis(450));
            assert_eq!(output.captured.stdout, b"parent");
            wait_fifo_bytes(&mut reader, b"go");
            if keep && exit == 0 {
                // Background child still holds fd 3 open (WouldBlock, not EOF).
                assert_eq!(
                    reader.read(&mut [0]).unwrap_err().kind(),
                    io::ErrorKind::WouldBlock
                );
                if let Ok(raw_pid) = std::fs::read_to_string(&pid_file)
                    && let Ok(pid) = raw_pid.trim().parse::<i32>()
                {
                    let _ = nix::sys::signal::kill(
                        nix::unistd::Pid::from_raw(pid),
                        nix::sys::signal::Signal::SIGKILL,
                    );
                }
            } else {
                wait_fifo_eof(&mut reader);
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn large_output_is_captured_without_truncation() {
    let mut spec = command("head -c 1500000 /dev/zero");
    spec.output = ProcessOutputMode::Capture {
        stdout_limit: 2 * 1024 * 1024,
        stderr_limit: OUTPUT_LIMIT,
        fail_on_stdout_overflow: true,
    };
    let output = execute(spec).unwrap();
    assert!(output.status.success());
    assert_eq!(output.captured.stdout.len(), 1500000);
    assert!(output.captured.stdout.iter().all(|&byte| byte == 0));
    assert!(!output.captured.stdout_truncated);
}

#[cfg(unix)]
#[test]
fn output_overflow_cleans_children() {
    let dir = crate::test_support::TempDir::new("clashtui-overflow");
    let fifo = dir.join("fifo");
    let mut reader = open_nonblocking_fifo(&fifo);
    // Open before forking so the background child holds the FIFO throughout
    // output collection. EOF then proves cleanup without racing a timer
    // against the time needed to transfer more than 2 MiB on a busy runner.
    let mut spec =
        command("exec 3>\"$1\"; printf ready >&3; sleep 30 & head -c 2200000 /dev/zero; wait");
    spec.args.extend(["test".into(), fifo.as_os_str().into()]);
    spec.keep_children_on_success = true;
    spec.output = ProcessOutputMode::Capture {
        stdout_limit: 2 * 1024 * 1024,
        stderr_limit: OUTPUT_LIMIT,
        fail_on_stdout_overflow: true,
    };
    let error = execute(spec).unwrap_err();
    assert_eq!(error.kind, CommandErrorKind::OutputLimit);
    assert!(error.captured.stdout_truncated);
    wait_fifo_bytes(&mut reader, b"ready");
    wait_fifo_eof(&mut reader);
}

#[test]
fn writer_cancels_while_an_unmanaged_reader_keeps_the_pipe_open() {
    let (reader, mut writer) = std::io::pipe().unwrap();
    #[cfg(unix)]
    platform::prepare_pipe(&writer).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let writer_cancel = cancel.clone();
    let worker = thread::spawn(move || {
        write_input(&mut writer, &vec![b'x'; 1024 * 1024], &writer_cancel).unwrap_err();
    });
    thread::sleep(Duration::from_millis(100));
    cancel.store(true, Ordering::Release);
    #[cfg(windows)]
    platform::cancel_writer(&worker);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !worker.is_finished() && Instant::now() < deadline {
        thread::sleep(POLL_INTERVAL);
    }
    let finished = worker.is_finished();
    drop(reader);
    worker.join().unwrap();
    assert!(finished, "writer waited for unmanaged reader to close");
}

#[test]
fn envs_inject_and_override_child_environment_without_mutating_parent() {
    #[cfg(unix)]
    let script = "printf '%s|%s' \"$CLASHTUI_ENV_PROBE\" \"$PATH\"";
    #[cfg(windows)]
    let script = "set CLASHTUI_ENV_PROBE& set PATH";
    let mut spec = command(script);
    spec.envs = vec![
        ("CLASHTUI_ENV_PROBE".into(), "injected-value".into()),
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
    ];
    let output = execute(spec).unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.captured.stdout);
    #[cfg(unix)]
    assert!(stdout.starts_with("injected-value|"));
    #[cfg(windows)]
    {
        assert!(
            stdout.starts_with("CLASHTUI_ENV_PROBE=injected-value\r\n"),
            "unexpected stdout: {stdout:?}"
        );
        assert!(
            stdout.to_ascii_uppercase().contains("\nPATH="),
            "missing PATH in stdout: {stdout:?}"
        );
    }
    assert!(std::env::var_os("CLASHTUI_ENV_PROBE").is_none());

    // Override an inherited parent environment variable without mutating the parent process.
    #[cfg(unix)]
    if let Some(parent_home) = std::env::var_os("HOME") {
        let mut spec = command("printf '%s' \"$HOME\"");
        spec.envs = vec![("HOME".into(), "/clashtui-override-home".into())];
        let output = execute(spec).unwrap();
        assert_eq!(output.captured.stdout, b"/clashtui-override-home");
        assert_eq!(std::env::var_os("HOME"), Some(parent_home));
    }
    #[cfg(windows)]
    if let Some(parent_temp) = std::env::var_os("TEMP") {
        let mut spec = command("set TEMP");
        spec.envs = vec![("TEMP".into(), r"C:\clashtui-override-temp".into())];
        let output = execute(spec).unwrap();
        assert!(output.status.success());
        let stdout = String::from_utf8_lossy(&output.captured.stdout);
        assert!(
            stdout
                .lines()
                .any(|line| line == r"TEMP=C:\clashtui-override-temp"),
            "unexpected stdout: {stdout:?}"
        );
        assert_eq!(std::env::var_os("TEMP"), Some(parent_temp));
    }
}

#[test]
fn signal_scope_forwards_interrupt_on_notify_and_drops_immediately() {
    let _serial = SIGNAL_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cancel = Arc::new(AtomicBool::new(false));
    let guard = signal_scope(cancel.clone()).unwrap();
    assert!(!cancel.load(Ordering::Acquire));

    let wake_start = Instant::now();
    INTERRUPTED.store(true, Ordering::Release);
    notify_signal();

    let deadline = wake_start + Duration::from_millis(500);
    while !cancel.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "signal_scope did not forward INTERRUPTED after notify_signal()"
        );
        thread::sleep(Duration::from_millis(1));
    }

    let drop_start = Instant::now();
    drop(guard);
    assert!(
        drop_start.elapsed() < Duration::from_millis(100),
        "SignalGuard drop should not block"
    );
}

#[test]
fn signal_scope_with_wake_notifies_without_cancelling_on_plain_wake() {
    let _serial = SIGNAL_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let guard = signal_scope_with_wake(cancel.clone(), move || {
        let _ = tx.send(());
    })
    .unwrap();

    notify_signal();
    rx.recv_timeout(Duration::from_millis(500))
        .expect("on_wake should be invoked immediately after notify_signal()");
    while rx.try_recv().is_ok() {}

    notify_signal();
    rx.recv_timeout(Duration::from_millis(500))
        .expect("subsequent notify_signal() should unblock wait_signal() immediately");
    assert!(!cancel.load(Ordering::Acquire));

    drop(guard);
}

#[test]
fn diagnostic_separates_stdout_and_stderr_without_trailing_newline() {
    let out = CapturedOutput {
        stdout: b"out".to_vec(),
        stderr: b"err".to_vec(),
        stdout_truncated: false,
        stderr_truncated: false,
    };
    assert_eq!(out.diagnostic(), "out\nerr");

    let out_nl = CapturedOutput {
        stdout: b"out\n".to_vec(),
        stderr: b"err".to_vec(),
        stdout_truncated: false,
        stderr_truncated: true,
    };
    assert_eq!(out_nl.diagnostic(), "out\nerr\n[output truncated]");
}

#[test]
fn format_error_appends_command_diagnostic_once_through_context_chain() {
    let mut cmd_err = CommandError::new(CommandErrorKind::TimedOut, None);
    cmd_err.captured = CapturedOutput {
        stdout: b"line1".to_vec(),
        stderr: b"line2".to_vec(),
        ..Default::default()
    };
    let err = anyhow::Error::new(cmd_err).context("outer context");
    let text = format_error(&err);
    assert_eq!(text, "outer context: Command timed out\nline1\nline2");

    // If diagnostic is already present in the message, do not duplicate it.
    let mut cmd_err2 = CommandError::new(CommandErrorKind::Io, None);
    cmd_err2.captured = CapturedOutput {
        stderr: b"already shown".to_vec(),
        ..Default::default()
    };
    let err2 = anyhow::Error::new(cmd_err2).context("failed: already shown");
    assert_eq!(
        format_error(&err2),
        "failed: already shown: Command I/O failed"
    );
}

#[cfg(unix)]
#[test]
fn normal_exit_reaps_without_50ms_terminate_delay() {
    let mut spawned = platform::SpawnedProcess::spawn(&command("true")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = spawned.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(Instant::now() < deadline, "timed out waiting for `true`");
        thread::sleep(Duration::from_millis(1));
    }
    // Once the child has been reaped, terminating its empty process group must return
    // immediately on ESRCH instead of sleeping 50ms (unrelated to OS fork/exec latency).
    let start = Instant::now();
    spawned.terminate_group();
    assert!(
        start.elapsed() < Duration::from_millis(25),
        "terminating already-exited process group took too long: {:?}",
        start.elapsed()
    );
}

#[cfg(unix)]
#[test]
fn multiple_signal_guards_drop_safely_out_of_order() {
    let _serial = SIGNAL_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cancel1 = Arc::new(AtomicBool::new(false));
    let cancel2 = Arc::new(AtomicBool::new(false));
    let guard1 = signal_scope(cancel1.clone()).unwrap();
    let guard2 = signal_scope(cancel2.clone()).unwrap();

    // Drop first guard before second (non-LIFO order); second must still receive signals.
    drop(guard1);
    INTERRUPTED.store(true, Ordering::Release);
    notify_signal();
    let deadline = Instant::now() + Duration::from_millis(500);
    while !cancel2.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    drop(guard2);
}

#[cfg(unix)]
#[test]
fn detach_registration_keeps_sighup_caught_after_subscriber_unsubscribes() {
    use nix::sys::signal::{Signal, raise};

    let _serial = SIGNAL_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    SHUTDOWN.store(false, Ordering::Release);
    INTERRUPTED.store(false, Ordering::Release);

    let cancel = Arc::new(AtomicBool::new(false));
    let guard = signal_scope(cancel.clone()).unwrap();
    let registration = guard.detach_registration();

    // Subscriber callback is already removed, while SIGHUP stays caught instead of SIG_DFL.
    raise(Signal::SIGHUP).unwrap();
    let deadline = Instant::now() + Duration::from_millis(500);
    while !shutdown_requested() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    thread::sleep(Duration::from_millis(10));
    assert!(!cancel.load(Ordering::Acquire));

    SHUTDOWN.store(false, Ordering::Release);
    INTERRUPTED.store(false, Ordering::Release);
    drop(registration);
}
