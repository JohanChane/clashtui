//! End-to-end PTY hangup regression tests for the `clashtui` binary.

#[cfg(unix)]
mod unix {
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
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
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let mut ws = libc::winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut::<libc::termios>() as _,
                (&raw mut ws) as _,
            )
        };
        assert_eq!(rc, 0, "openpty failed: {}", io::Error::last_os_error());
        for fd in [master, slave] {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            assert!(flags >= 0);
            assert_eq!(
                unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) },
                0
            );
        }
        unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) }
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
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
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

    fn wait_for_first_frame(master: &OwnedFd, child: &mut Child, timeout: Duration) {
        let flags = unsafe { libc::fcntl(master.as_raw_fd(), libc::F_GETFL) };
        assert!(flags >= 0);
        assert_eq!(
            unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) },
            0
        );

        let deadline = Instant::now() + timeout;
        let mut output = Vec::new();
        let mut buf = [0u8; 4096];
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().expect("try_wait") {
                panic!("clashtui exited before drawing first frame: {status:?}");
            }
            let mut pfd = libc::pollfd {
                fd: master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pfd, 1, 20) };
            if ready > 0 {
                loop {
                    let n = unsafe {
                        libc::read(master.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len())
                    };
                    if n > 0 {
                        output.extend_from_slice(&buf[..n as usize]);
                    } else {
                        break;
                    }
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
        let _ = child.kill();
        let _ = child.wait();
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
        let _ = child.kill();
        let _ = child.wait();
        panic!("clashtui did not exit within {timeout:?} after terminal loss");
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
        let pid = child.id() as libc::pid_t;
        drop(master);
        unsafe {
            libc::kill(pid, libc::SIGCONT);
            libc::kill(pid, libc::SIGHUP);
        }

        let status = wait_with_timeout(&mut child, Duration::from_secs(5));
        assert_eq!(
            status.signal(),
            None,
            "clashtui must not abort on SIGCONT+SIGHUP+EIO: {status:?}"
        );
        assert_eq!(status.code(), Some(0), "expected clean exit 0: {status:?}");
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
