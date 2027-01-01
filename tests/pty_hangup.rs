//! End-to-end PTY hangup regression tests for the `clashtui` binary.

#[cfg(unix)]
mod unix {
    use std::io;
    use std::os::fd::{AsFd, OwnedFd};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let dir = std::env::temp_dir().join(format!("{prefix}-{pid}-{id}"));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open_pty() -> (OwnedFd, OwnedFd) {
        use nix::{
            fcntl::{FcntlArg, FdFlag, fcntl},
            pty::{Winsize, openpty},
        };
        let ws = Winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pty = openpty(&ws, None).expect("openpty failed");
        for fd in [&pty.master, &pty.slave] {
            let flags = fcntl(fd, FcntlArg::F_GETFD).expect("fcntl(F_GETFD)");
            fcntl(
                fd,
                FcntlArg::F_SETFD(FdFlag::from_bits_retain(flags) | FdFlag::FD_CLOEXEC),
            )
            .expect("fcntl(F_SETFD, FD_CLOEXEC)");
        }
        (pty.master, pty.slave)
    }

    fn write_hermetic_tui_config(dir: &Path) {
        std::fs::create_dir_all(dir.join("mihomo")).unwrap();
        std::fs::write(
            dir.join("mihomo/core_override_config.yaml"),
            "external-controller: 127.0.0.1:1\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("scripts.json"),
            r#"{"root":".","actions":[{"id":"status_core","cmd":{"program":"true","args":[]}}]}"#,
        )
        .unwrap();
    }

    fn spawn_on_pty(config_dir: &Path, slave: OwnedFd, make_controlling_tty: bool) -> Child {
        let stdin_fd = slave.try_clone().expect("dup slave for stdin");
        let stdout_fd = slave.try_clone().expect("dup slave for stdout");
        let stderr_fd = slave;

        let mut cmd = Command::new(env!("CARGO_BIN_EXE_clashtui"));
        cmd.arg("--config-dir")
            .arg(config_dir)
            .env("TERM", "xterm-256color")
            .env_remove("HERDR_PANE_ID")
            .env_remove("HERDR_SESSION")
            .env_remove("HERDR_SOCKET_PATH")
            .stdin(Stdio::from(stdin_fd))
            .stdout(Stdio::from(stdout_fd))
            .stderr(Stdio::from(stderr_fd));
        unsafe {
            cmd.pre_exec(move || {
                // Start a fresh session so the child does not inherit the test runner's `/dev/tty`.
                nix::unistd::setsid().map_err(io::Error::from)?;
                if make_controlling_tty
                    && libc::ioctl(libc::STDIN_FILENO, libc::TIOCSCTTY as _, 0 as libc::c_int) == -1
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        cmd.spawn().expect("spawn clashtui on PTY")
    }

    fn set_nonblocking(fd: &OwnedFd) {
        use nix::fcntl::{FcntlArg, OFlag, fcntl};
        let flags = fcntl(fd, FcntlArg::F_GETFL).expect("fcntl(F_GETFL)");
        fcntl(
            fd,
            FcntlArg::F_SETFL(OFlag::from_bits_retain(flags) | OFlag::O_NONBLOCK),
        )
        .expect("fcntl(F_SETFL, O_NONBLOCK)");
    }

    fn drain_pty_master(master: &OwnedFd) {
        let mut buf = [0u8; 4096];
        while matches!(nix::unistd::read(master, &mut buf), Ok(n) if n > 0) {}
    }

    /// Kill an entire PTY session/process-group cleanly on macOS and Linux.
    /// Sends `SIGCONT` before `SIGKILL` so stopped tasks terminate immediately, and drains the PTY
    /// master while reaping so Darwin's exiting session leader never blocks in `ttywait()`.
    fn kill_and_reap_on_pty(master: Option<&OwnedFd>, child: &mut Child) {
        use nix::{
            sys::signal::{Signal, kill},
            unistd::Pid,
        };
        if let Some(master) = master {
            set_nonblocking(master);
        }
        let pgid = Pid::from_raw(-(child.id() as libc::pid_t));
        let _ = kill(pgid, Signal::SIGCONT);
        let _ = kill(pgid, Signal::SIGKILL);
        let _ = child.kill();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Some(master) = master {
                drain_pty_master(master);
            }
            if child.try_wait().expect("try_wait").is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_for_first_frame(master: &OwnedFd, child: &mut Child, timeout: Duration) {
        use nix::{
            poll::{PollFd, PollFlags, PollTimeout, poll},
            unistd::read,
        };
        set_nonblocking(master);

        let deadline = Instant::now() + timeout;
        let mut output = Vec::new();
        let mut buf = [0u8; 4096];
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().expect("try_wait") {
                panic!("clashtui exited before drawing first frame: {status:?}");
            }
            let mut pfds = [PollFd::new(master.as_fd(), PollFlags::POLLIN)];
            if poll(&mut pfds, PollTimeout::from(20u8)).unwrap_or(0) > 0 {
                while let Ok(n) = read(master, &mut buf) {
                    if n == 0 {
                        break;
                    }
                    output.extend_from_slice(&buf[..n]);
                }
                // Wait until `SyncTerminal::draw` finishes flushing its first synchronized frame.
                if output
                    .windows(b"\x1b[?2026l".len())
                    .any(|w| w == b"\x1b[?2026l")
                {
                    return;
                }
            }
        }
        kill_and_reap_on_pty(Some(master), child);
        panic!("timed out waiting for clashtui first TUI frame");
    }

    fn wait_with_timeout(child: &mut Child, timeout: Duration) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().expect("try_wait") {
                return status;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        kill_and_reap_on_pty(None, child);
        panic!("clashtui did not exit within {timeout:?} after terminal loss");
    }

    /// Wait for a PTY child to exit while continuously draining `master`, matching a live terminal
    /// emulator so macOS's 1 KiB `TTYHOG` queue and session-leader `ttywait()` cannot block exit.
    fn wait_on_pty_with_timeout(
        master: OwnedFd,
        child: &mut Child,
        timeout: Duration,
    ) -> ExitStatus {
        use nix::poll::{PollFd, PollFlags, PollTimeout, poll};

        set_nonblocking(&master);
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            drain_pty_master(&master);
            if let Some(status) = child.try_wait().expect("try_wait") {
                return status;
            }
            let mut pfds = [PollFd::new(master.as_fd(), PollFlags::POLLIN)];
            let _ = poll(&mut pfds, PollTimeout::from(10u8));
        }
        drop(master);
        kill_and_reap_on_pty(None, child);
        panic!("clashtui did not exit within {timeout:?}");
    }

    #[test]
    fn tui_exits_zero_without_sigabrt_when_pty_master_closes_without_sighup() {
        let cfg = TempDir::new("clashtui-pty-hangup");
        write_hermetic_tui_config(cfg.path());
        let (master, slave) = open_pty();
        let mut child = spawn_on_pty(cfg.path(), slave, false);

        wait_for_first_frame(&master, &mut child, Duration::from_secs(5));
        drop(master);

        let status = wait_with_timeout(&mut child, Duration::from_secs(5));
        assert_eq!(
            status.signal(),
            None,
            "clashtui must not be killed by signal (e.g. SIGABRT): {status:?}"
        );
        assert_eq!(status.code(), Some(0), "expected clean exit 0: {status:?}");
    }

    #[test]
    fn tui_exits_zero_without_sigabrt_on_sigcont_sighup_with_closed_pty() {
        let cfg = TempDir::new("clashtui-pty-sighup");
        write_hermetic_tui_config(cfg.path());
        let (master, slave) = open_pty();
        let mut child = spawn_on_pty(cfg.path(), slave, true);

        wait_for_first_frame(&master, &mut child, Duration::from_secs(5));
        let pid = nix::unistd::Pid::from_raw(child.id() as libc::pid_t);
        drop(master);
        let deadline = Instant::now() + Duration::from_secs(5);
        let status = loop {
            let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGCONT);
            let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGHUP);
            if let Some(status) = child.try_wait().expect("try_wait") {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("clashtui did not exit within 5s after terminal loss");
            }
            std::thread::sleep(Duration::from_micros(100));
        };
        assert_eq!(
            status.signal(),
            None,
            "clashtui must not abort on SIGCONT+SIGHUP+EIO: {status:?}"
        );
        assert_eq!(status.code(), Some(0), "expected clean exit 0: {status:?}");
    }

    #[test]
    fn headless_non_tty_tui_exits_one_while_closed_pty_at_startup_exits_zero() {
        // 1. Headless launch without any TTY (`stdin=/dev/null`, pipes, no `/dev/tty`) must report an error and exit 1.
        let headless_cfg = TempDir::new("clashtui-headless-no-tty");
        write_hermetic_tui_config(headless_cfg.path());
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_clashtui"));
        cmd.arg("--config-dir")
            .arg(headless_cfg.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        unsafe {
            cmd.pre_exec(|| {
                nix::unistd::setsid().map_err(io::Error::from)?;
                Ok(())
            });
        }
        let mut headless = cmd.spawn().expect("spawn headless clashtui");
        let status = wait_with_timeout(&mut headless, Duration::from_secs(5));
        assert_eq!(status.signal(), None);
        assert_eq!(
            status.code(),
            Some(1),
            "headless non-TTY TUI launch must not silently exit 0: {status:?}"
        );
        let log_text =
            std::fs::read_to_string(headless_cfg.path().join("clashtui.log")).unwrap_or_default();
        assert!(
            log_text.contains("TUI exited with error:"),
            "expected TUI error in clashtui.log, got: {log_text:?}"
        );

        // 2. Real PTY whose master closed before `TerminalSession::enter()` still exits 0 cleanly.
        let pty_cfg = TempDir::new("clashtui-closed-pty-startup");
        write_hermetic_tui_config(pty_cfg.path());
        let (master, slave) = open_pty();
        drop(master);
        let mut pty_child = spawn_on_pty(pty_cfg.path(), slave, false);
        let pty_status = wait_with_timeout(&mut pty_child, Duration::from_secs(5));
        assert_eq!(pty_status.signal(), None);
        assert_eq!(
            pty_status.code(),
            Some(0),
            "closed PTY slave at startup should exit 0 cleanly: {pty_status:?}"
        );
    }

    #[test]
    fn ctrl_z_suspends_foreground_wrapper_process_group_and_resumes_cleanly() {
        use nix::{
            sys::{
                signal::{Signal, kill},
                wait::{WaitPidFlag, WaitStatus, waitpid},
            },
            unistd::{Pid, write},
        };

        let cfg = TempDir::new("clashtui-pty-suspend-wrapper");
        write_hermetic_tui_config(cfg.path());
        let (master, slave) = open_pty();

        let stdin_fd = slave.try_clone().expect("dup slave for stdin");
        let stdout_fd = slave.try_clone().expect("dup slave for stdout");
        let stderr_fd = slave;

        // Use a non-exec shell wrapper (`; exit $?`) so `/bin/sh` stays alive as the foreground
        // job process-group leader (matching `cargo run` or wrapper scripts).
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "\"$1\" --config-dir \"$2\"; exit $?", "sh"])
            .arg(env!("CARGO_BIN_EXE_clashtui"))
            .arg(cfg.path())
            .env("TERM", "xterm-256color")
            .env_remove("HERDR_PANE_ID")
            .env_remove("HERDR_SESSION")
            .env_remove("HERDR_SOCKET_PATH")
            .stdin(Stdio::from(stdin_fd))
            .stdout(Stdio::from(stdout_fd))
            .stderr(Stdio::from(stderr_fd));
        unsafe {
            cmd.pre_exec(|| {
                nix::unistd::setsid().map_err(io::Error::from)?;
                if libc::ioctl(libc::STDIN_FILENO, libc::TIOCSCTTY as _, 0 as libc::c_int) == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut wrapper = cmd.spawn().expect("spawn wrapper on PTY");
        let wrapper_pid = Pid::from_raw(wrapper.id() as libc::pid_t);
        let wrapper_pgid = Pid::from_raw(-wrapper_pid.as_raw());

        wait_for_first_frame(&master, &mut wrapper, Duration::from_secs(5));
        write(&master, b"\x1a").expect("send Ctrl-Z");

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match waitpid(
                wrapper_pid,
                Some(WaitPidFlag::WNOHANG | WaitPidFlag::WUNTRACED),
            ) {
                Ok(WaitStatus::Stopped(_, Signal::SIGSTOP)) => break,
                Ok(WaitStatus::StillAlive) => {}
                other => {
                    drop(master);
                    kill_and_reap_on_pty(None, &mut wrapper);
                    panic!("unexpected wrapper waitpid state after Ctrl-Z: {other:?}");
                }
            }
            if Instant::now() >= deadline {
                drop(master);
                kill_and_reap_on_pty(None, &mut wrapper);
                panic!("foreground wrapper process group did not stop within 5s after Ctrl-Z");
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        // Drain pre-stop terminal restore output (`LeaveAlternateScreen`) before resuming.
        drain_pty_master(&master);

        // Simulate `fg`: resume the entire foreground job process group and quit via Ctrl-C.
        kill(wrapper_pgid, Signal::SIGCONT).expect("send SIGCONT to process group");
        wait_for_first_frame(&master, &mut wrapper, Duration::from_secs(5));
        write(&master, b"\x03").expect("send Ctrl-C");

        let status = wait_on_pty_with_timeout(master, &mut wrapper, Duration::from_secs(5));
        assert_eq!(status.signal(), None);
        assert_eq!(status.code(), Some(0));
    }

    #[test]
    fn startup_error_with_dead_stderr_pty_logs_and_exits_one_without_sigabrt() {
        let cfg = TempDir::new("clashtui-pty-startup-err");
        // Intentionally omit `scripts.json` so `tui::run()` returns an error to `main()`,
        // while `stdout`/`stderr` already point to a closed PTY (`EIO`).
        let (master, slave) = open_pty();
        drop(master);
        let mut child = spawn_on_pty(cfg.path(), slave, false);

        let status = wait_with_timeout(&mut child, Duration::from_secs(5));
        assert_eq!(
            status.signal(),
            None,
            "startup error on dead stderr must not panic/SIGABRT: {status:?}"
        );
        assert_eq!(status.code(), Some(1));
        let log_text = std::fs::read_to_string(cfg.path().join("clashtui.log")).unwrap_or_default();
        assert!(
            log_text.contains("TUI exited with error:"),
            "expected startup error in clashtui.log, got: {log_text:?}"
        );
    }

    #[test]
    fn cli_broken_pipe_exits_zero_without_sigabrt() {
        let cfg = TempDir::new("clashtui-cli-epipe");
        for args in [
            &["profile", "list"][..],
            &["--generate-shell-completion=bash"][..],
        ] {
            let (reader, writer) = std::io::pipe().expect("create pipe");
            drop(reader);

            let mut child = Command::new(env!("CARGO_BIN_EXE_clashtui"))
                .arg("--config-dir")
                .arg(cfg.path())
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::from(writer))
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn clashtui CLI with closed stdout pipe");

            let status = wait_with_timeout(&mut child, Duration::from_secs(5));
            assert_eq!(
                status.signal(),
                None,
                "CLI broken pipe ({args:?}) must not panic/SIGABRT: {status:?}"
            );
            assert_eq!(status.code(), Some(0), "failed for args {args:?}");
        }
    }
}
