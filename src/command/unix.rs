use anyhow::{Context, Result};
use std::{
    io::{self, IsTerminal},
    os::{
        fd::AsRawFd,
        unix::process::{CommandExt, ExitStatusExt},
    },
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicI32, Ordering},
    },
};

use super::{CommandSpec, Input, ProcessOutputMode};

pub trait Pipe: io::Read + std::os::fd::AsRawFd {}
impl<T: io::Read + std::os::fd::AsRawFd> Pipe for T {}

pub fn prepare_pipe(pipe: &impl std::os::fd::AsRawFd) -> io::Result<()> {
    let fd = pipe.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn read_pipe(pipe: &mut impl Pipe, buffer: &mut [u8]) -> io::Result<usize> {
    pipe.read(buffer)
}

pub fn pending_bytes(pipe: &impl Pipe) -> io::Result<usize> {
    let mut count: libc::c_int = 0;
    if unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut count) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(count as usize)
}

pub struct SpawnedProcess {
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<ChildStdout>,
    pub stderr: Option<ChildStderr>,
    child: Child,
    group: ProcessGroup,
}

impl SpawnedProcess {
    pub fn spawn(spec: &CommandSpec) -> Result<Self> {
        let mut builder = Command::new(&spec.program);
        builder.args(&spec.args);
        if let Some(cwd) = &spec.cwd {
            builder.current_dir(cwd);
        }
        builder.envs(spec.envs.iter().map(|(k, v)| (k, v)));
        builder.stdin(match spec.stdin {
            Input::Inherit => Stdio::inherit(),
            Input::Closed => Stdio::null(),
            Input::Bytes(_) => Stdio::piped(),
        });
        let inherited = matches!(spec.output, ProcessOutputMode::Inherit);
        if inherited {
            builder.stdout(Stdio::inherit()).stderr(Stdio::inherit());
        } else {
            builder.stdout(Stdio::piped()).stderr(Stdio::piped());
        }
        builder.process_group(0);
        let mut child = builder
            .spawn()
            .with_context(|| format!("Failed to start {:?}", spec.program))?;
        match ProcessGroup::attach(&child, inherited) {
            Ok(group) => Ok(Self {
                stdin: child.stdin.take(),
                stdout: child.stdout.take(),
                stderr: child.stderr.take(),
                child,
                group,
            }),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(error)
            }
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    pub fn terminate_group(&mut self) {
        self.group.terminate();
    }

    pub fn keep_children(&mut self) -> Result<()> {
        self.group.keep_children()
    }

    pub fn terminate(&mut self) -> Option<ExitStatus> {
        self.group.terminate();
        let _ = self.child.kill();
        self.child.wait().ok()
    }
}

impl Drop for SpawnedProcess {
    fn drop(&mut self) {
        self.terminate();
    }
}

struct ProcessGroup {
    pid: libc::pid_t,
    previous_foreground: Option<libc::pid_t>,
    terminated: bool,
}

impl ProcessGroup {
    fn attach(child: &Child, foreground: bool) -> Result<Self> {
        let mut group = Self {
            pid: child.id() as libc::pid_t,
            previous_foreground: None,
            terminated: false,
        };
        if foreground && io::stdin().is_terminal() {
            let previous = unsafe { libc::tcgetpgrp(libc::STDIN_FILENO) };
            if previous >= 0 {
                set_foreground(group.pid)
                    .context("Failed to give command the foreground terminal")?;
                group.previous_foreground = Some(previous);
                // A child may have attempted a terminal read before tcsetpgrp.
                unsafe {
                    libc::kill(-group.pid, libc::SIGCONT);
                }
            }
        }
        Ok(group)
    }

    fn terminate(&mut self) {
        if self.terminated {
            return;
        }
        self.terminated = true;
        let term_res = unsafe {
            // SIGTERM lets sudo relay cancellation to its privileged command.
            libc::kill(-self.pid, libc::SIGTERM)
        };
        if term_res == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return;
        }
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            let alive = unsafe { libc::kill(-self.pid, 0) };
            if alive == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                return;
            }
        }
        unsafe {
            libc::kill(-self.pid, libc::SIGKILL);
        }
    }

    fn keep_children(&mut self) -> Result<()> {
        // The command explicitly transfers ownership of its surviving children.
        self.terminated = true;
        Ok(())
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.terminate();
        if let Some(previous) = self.previous_foreground {
            let _ = set_foreground(previous);
        }
    }
}

fn set_foreground(group: libc::pid_t) -> io::Result<()> {
    unsafe {
        let mut blocked = std::mem::zeroed::<libc::sigset_t>();
        let mut old = std::mem::zeroed::<libc::sigset_t>();
        libc::sigemptyset(&mut blocked);
        libc::sigaddset(&mut blocked, libc::SIGTTOU);
        let error = libc::pthread_sigmask(libc::SIG_BLOCK, &blocked, &mut old);
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
        let result = libc::tcsetpgrp(libc::STDIN_FILENO, group);
        let error = io::Error::last_os_error();
        libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
        if result == -1 { Err(error) } else { Ok(()) }
    }
}

pub fn was_interrupted(status: ExitStatus) -> bool {
    status.signal() == Some(libc::SIGINT) || status.code() == Some(128 + libc::SIGINT)
}

pub fn new_wake_pipe() -> io::Result<(io::PipeReader, io::PipeWriter)> {
    let (read, write) = io::pipe()?;
    prepare_pipe(&read)?;
    prepare_pipe(&write)?;
    Ok((read, write))
}

pub fn notify_wake_fd(fd: libc::c_int) {
    if fd < 0 {
        return;
    }
    let saved = nix::errno::Errno::last_raw();
    let byte = 1u8;
    let _ = unsafe { libc::write(fd, (&raw const byte).cast(), 1) };
    nix::errno::Errno::set_raw(saved);
}

pub fn drain_wake_fd(read_fd: libc::c_int) {
    let mut buf = [0u8; 64];
    loop {
        let count = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
        if count > 0 {
            continue;
        }
        if count < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        break;
    }
}

pub fn poll_wake_fd(read_fd: libc::c_int, timeout_ms: libc::c_int) -> io::Result<bool> {
    let mut pfd = libc::pollfd {
        fd: read_fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let ready = unsafe { libc::poll(&raw mut pfd, 1, timeout_ms) };
    if ready < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(ready > 0)
}

struct SignalWake {
    read: io::PipeReader,
    _write: io::PipeWriter,
}

static SIGNAL_WAKE_INIT: Mutex<()> = Mutex::new(());
static SIGNAL_WAKE: OnceLock<SignalWake> = OnceLock::new();
static WAKE_FD: AtomicI32 = AtomicI32::new(-1);

pub fn init_signal_wake() -> io::Result<()> {
    if WAKE_FD.load(Ordering::Acquire) >= 0 {
        return Ok(());
    }
    let _guard = SIGNAL_WAKE_INIT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if WAKE_FD.load(Ordering::Acquire) >= 0 {
        return Ok(());
    }
    let (read, write) = new_wake_pipe()?;
    let write_fd = write.as_raw_fd();
    let _ = SIGNAL_WAKE.set(SignalWake {
        read,
        _write: write,
    });
    WAKE_FD.store(write_fd, Ordering::Release);
    Ok(())
}

pub fn notify_signal() {
    notify_wake_fd(WAKE_FD.load(Ordering::Acquire));
}

pub fn wait_signal() {
    let Some(wake) = SIGNAL_WAKE.get() else {
        return;
    };
    let read_fd = wake.read.as_raw_fd();
    loop {
        match poll_wake_fd(read_fd, -1) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                std::thread::sleep(super::POLL_INTERVAL);
                return;
            }
            Ok(true) => {
                drain_wake_fd(read_fd);
                return;
            }
            Ok(false) => {}
        }
    }
}

extern "C" fn receive(signal: libc::c_int) {
    super::INTERRUPTED.store(true, Ordering::Release);
    if signal != libc::SIGINT {
        super::SHUTDOWN.store(true, Ordering::Release);
    }
    notify_signal();
}

struct SignalRegistry {
    count: usize,
    previous: Vec<(libc::c_int, libc::sigaction)>,
}

static SIGNAL_REGISTRY: Mutex<SignalRegistry> = Mutex::new(SignalRegistry {
    count: 0,
    previous: Vec::new(),
});

pub struct Signals;
impl Signals {
    pub fn install() -> Result<Self> {
        let mut registry = SIGNAL_REGISTRY
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if registry.count == 0 {
            let mut saved = Vec::with_capacity(4);
            for signal in [libc::SIGINT, libc::SIGQUIT, libc::SIGHUP, libc::SIGTERM] {
                let mut action = unsafe { std::mem::zeroed::<libc::sigaction>() };
                let mut old = unsafe { std::mem::zeroed::<libc::sigaction>() };
                action.sa_sigaction = receive as *const () as usize;
                action.sa_flags = libc::SA_RESTART;
                unsafe {
                    libc::sigemptyset(&mut action.sa_mask);
                }
                if unsafe { libc::sigaction(signal, &action, &mut old) } != 0 {
                    let err = io::Error::last_os_error();
                    for (installed_sig, old_action) in saved {
                        unsafe {
                            libc::sigaction(installed_sig, &old_action, std::ptr::null_mut());
                        }
                    }
                    return Err(err.into());
                }
                saved.push((signal, old));
            }
            registry.previous = saved;
        }
        registry.count += 1;
        Ok(Self)
    }
}
impl Drop for Signals {
    fn drop(&mut self) {
        let mut registry = SIGNAL_REGISTRY
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.count = registry.count.saturating_sub(1);
        if registry.count == 0 {
            for (signal, old) in registry.previous.drain(..) {
                unsafe {
                    libc::sigaction(signal, &old, std::ptr::null_mut());
                }
            }
        }
    }
}
