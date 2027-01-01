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

pub trait Pipe: io::Read + std::os::fd::AsFd + std::os::fd::AsRawFd {}
impl<T: io::Read + std::os::fd::AsFd + std::os::fd::AsRawFd> Pipe for T {}

pub fn prepare_pipe(pipe: &impl std::os::fd::AsFd) -> io::Result<()> {
    use nix::fcntl::{FcntlArg, OFlag, fcntl};
    let flags = fcntl(pipe, FcntlArg::F_GETFL)?;
    fcntl(
        pipe,
        FcntlArg::F_SETFL(OFlag::from_bits_retain(flags) | OFlag::O_NONBLOCK),
    )?;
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
    pid: nix::unistd::Pid,
    previous_foreground: Option<nix::unistd::Pid>,
    terminated: bool,
}

impl ProcessGroup {
    fn attach(child: &Child, foreground: bool) -> Result<Self> {
        use nix::{
            sys::signal::{Signal, kill},
            unistd::{Pid, tcgetpgrp},
        };
        let mut group = Self {
            pid: Pid::from_raw(child.id() as libc::pid_t),
            previous_foreground: None,
            terminated: false,
        };
        if foreground
            && io::stdin().is_terminal()
            && let Ok(previous) = tcgetpgrp(io::stdin())
        {
            set_foreground(group.pid).context("Failed to give command the foreground terminal")?;
            group.previous_foreground = Some(previous);
            // A child may have attempted a terminal read before tcsetpgrp.
            let _ = kill(Pid::from_raw(-group.pid.as_raw()), Signal::SIGCONT);
        }
        Ok(group)
    }

    fn terminate(&mut self) {
        use nix::{
            errno::Errno,
            sys::signal::{Signal, kill},
            unistd::Pid,
        };
        if self.terminated {
            return;
        }
        self.terminated = true;
        let pgid = Pid::from_raw(-self.pid.as_raw());
        // SIGTERM lets sudo relay cancellation to its privileged command.
        if kill(pgid, Signal::SIGTERM) == Err(Errno::ESRCH) {
            return;
        }
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            if kill(pgid, None) == Err(Errno::ESRCH) {
                return;
            }
        }
        let _ = kill(pgid, Signal::SIGKILL);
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

fn set_foreground(group: nix::unistd::Pid) -> io::Result<()> {
    use nix::{
        sys::signal::{SigSet, SigmaskHow, Signal, pthread_sigmask},
        unistd::tcsetpgrp,
    };
    let mut blocked = SigSet::empty();
    blocked.add(Signal::SIGTTOU);
    let mut old = SigSet::empty();
    pthread_sigmask(SigmaskHow::SIG_BLOCK, Some(&blocked), Some(&mut old))?;
    let result = tcsetpgrp(io::stdin(), group).map_err(io::Error::from);
    let _ = pthread_sigmask(SigmaskHow::SIG_SETMASK, Some(&old), None);
    result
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

pub fn drain_wake_pipe(read_pipe: &impl std::os::fd::AsFd) {
    let mut buf = [0u8; 64];
    loop {
        match nix::unistd::read(read_pipe, &mut buf) {
            Ok(0) => break,
            Ok(_) => continue,
            Err(nix::errno::Errno::EINTR) => continue,
            Err(_) => break,
        }
    }
}

pub fn poll_wake_pipe(
    read_pipe: &impl std::os::fd::AsFd,
    timeout: nix::poll::PollTimeout,
) -> io::Result<bool> {
    use nix::poll::{PollFd, PollFlags, poll};
    let mut pfds = [PollFd::new(read_pipe.as_fd(), PollFlags::POLLIN)];
    let ready = poll(&mut pfds, timeout)?;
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
    loop {
        match poll_wake_pipe(&wake.read, nix::poll::PollTimeout::NONE) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                std::thread::sleep(super::POLL_INTERVAL);
                return;
            }
            Ok(true) => {
                drain_wake_pipe(&wake.read);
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

/// Replace the saved `SIGHUP` restore disposition with `SIG_IGN` so final process exit
/// transitions directly from the active signal handler to `SIG_IGN` without a `SIG_DFL` gap.
pub fn ignore_sighup_on_restore() {
    let mut registry = SIGNAL_REGISTRY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut ignore = unsafe { std::mem::zeroed::<libc::sigaction>() };
    ignore.sa_sigaction = libc::SIG_IGN;
    unsafe {
        libc::sigemptyset(&mut ignore.sa_mask);
    }
    if registry.count == 0 {
        unsafe {
            libc::sigaction(libc::SIGHUP, &ignore, std::ptr::null_mut());
        }
    } else {
        for (signal, old) in &mut registry.previous {
            if *signal == libc::SIGHUP {
                *old = ignore;
            }
        }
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
