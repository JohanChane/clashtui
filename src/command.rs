//! Synchronous process execution. No script or UI policy belongs here.

use anyhow::{Context, Result};
use std::{
    ffi::{OsStr, OsString},
    io::{self, Write},
    path::PathBuf,
    process::ExitStatus,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
#[path = "command/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "command/windows.rs"]
mod platform;
#[cfg(any(windows, test))]
#[path = "command/win_cmdline.rs"]
mod win_cmdline;

const POLL_INTERVAL: Duration = Duration::from_millis(10);
const OUTPUT_LIMIT: usize = 64 * 1024;
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static SHUTDOWN: AtomicBool = AtomicBool::new(false);

#[derive(Debug)]
pub struct CommandSpec {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    pub envs: Vec<(OsString, OsString)>,
    pub stdin: Input,
    pub output: ProcessOutputMode,
    pub timeout: Option<Duration>,
    pub keep_children_on_success: bool,
}

impl CommandSpec {
    pub fn new(
        program: impl Into<OsString>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            cwd: None,
            envs: Vec::new(),
            stdin: Input::Closed,
            output: ProcessOutputMode::Capture {
                stdout_limit: OUTPUT_LIMIT,
                stderr_limit: OUTPUT_LIMIT,
                fail_on_stdout_overflow: false,
            },
            timeout: None,
            keep_children_on_success: false,
        }
    }

    pub fn cwd(mut self, cwd: PathBuf) -> Self {
        self.cwd = Some(cwd);
        self
    }

    pub fn env(mut self, key: impl Into<OsString>, val: impl Into<OsString>) -> Self {
        self.envs.push((key.into(), val.into()));
        self
    }

    pub fn stdin(mut self, stdin: Input) -> Self {
        self.stdin = stdin;
        self
    }

    pub fn output(mut self, output: ProcessOutputMode) -> Self {
        self.output = output;
        self
    }

    pub fn timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn keep_children(mut self, keep: bool) -> Self {
        self.keep_children_on_success = keep;
        self
    }
}

#[derive(Debug)]
pub enum Input {
    Inherit,
    Closed,
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Copy)]
pub enum ProcessOutputMode {
    Inherit,
    Capture {
        stdout_limit: usize,
        stderr_limit: usize,
        fail_on_stdout_overflow: bool,
    },
}

#[derive(Debug, Default)]
pub struct CapturedOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

#[derive(Debug)]
pub struct ProcessOutput {
    pub status: ExitStatus,
    pub captured: CapturedOutput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandErrorKind {
    Cancelled,
    TimedOut,
    Spawn,
    Io,
    OutputLimit,
}

#[derive(Debug)]
pub struct CommandError {
    pub kind: CommandErrorKind,
    pub status: Option<ExitStatus>,
    pub captured: CapturedOutput,
    pub cause: Option<anyhow::Error>,
}

impl CommandError {
    pub fn cancelled() -> Self {
        Self::new(CommandErrorKind::Cancelled, None)
    }
    pub fn io(error: impl Into<anyhow::Error>) -> Self {
        match error.into().downcast::<Self>() {
            Ok(error) => error,
            Err(error) => Self::new(CommandErrorKind::Io, Some(error)),
        }
    }
    pub fn with_cleanup(mut self, error: impl std::fmt::Display) -> Self {
        let message = format!("Cleanup failed: {error}");
        self.cause = Some(match self.cause.take() {
            Some(cause) => cause.context(message),
            None => anyhow::anyhow!(message),
        });
        self
    }

    fn new(kind: CommandErrorKind, cause: Option<anyhow::Error>) -> Self {
        Self {
            kind,
            status: None,
            captured: CapturedOutput::default(),
            cause,
        }
    }
}
impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self.kind {
            CommandErrorKind::Cancelled => "Command cancelled",
            CommandErrorKind::TimedOut => "Command timed out",
            CommandErrorKind::Spawn => "Failed to start command",
            CommandErrorKind::Io => "Command I/O failed",
            CommandErrorKind::OutputLimit => "Command output limit exceeded; nothing was forwarded",
        };
        write!(f, "{message}")?;
        if let Some(cause) = &self.cause {
            write!(f, ": {cause:#}")?;
        }
        Ok(())
    }
}
impl std::error::Error for CommandError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause.as_ref().map(|cause| cause.as_ref())
    }
}
pub type CommandResult<T> = std::result::Result<T, CommandError>;

pub fn capture(
    program: &OsStr,
    args: &[OsString],
    timeout: Option<Duration>,
    cancel: &AtomicBool,
) -> CommandResult<ProcessOutput> {
    run(
        CommandSpec::new(program, args.iter().cloned()).timeout(timeout),
        cancel,
    )
}

use platform::SpawnedProcess;
struct Capture<R> {
    reader: R,
    bytes: Vec<u8>,
    limit: usize,
    overflow: bool,
    eof: bool,
}
impl<R: platform::Pipe> Capture<R> {
    fn new(reader: R, limit: usize) -> io::Result<Self> {
        platform::prepare_pipe(&reader)?;
        Ok(Self {
            reader,
            bytes: Vec::new(),
            limit,
            overflow: false,
            eof: false,
        })
    }

    /// Drain available bytes without waiting for EOF from surviving descendants.
    /// Bound each pass so an endlessly writing command cannot starve its deadline.
    fn drain(&mut self) -> io::Result<()> {
        if self.eof {
            return Ok(());
        }
        let mut buffer = [0; 8192];
        for _ in 0..8 {
            let count = match platform::read_pipe(&mut self.reader, &mut buffer) {
                Ok(0) => {
                    self.eof = true;
                    return Ok(());
                }
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(error),
            };
            let retain = count.min(self.limit - self.bytes.len());
            self.bytes.extend_from_slice(&buffer[..retain]);
            self.overflow |= retain < count;
        }
        Ok(())
    }

    fn finish(&mut self) -> io::Result<()> {
        // Snapshot the tail once. A daemon that keeps writing must not extend
        // command completion indefinitely or force us to wait for its EOF.
        let mut pending = platform::pending_bytes(&self.reader)?;
        let mut buffer = [0; 8192];
        while pending > 0 {
            let size = pending.min(buffer.len());
            let count = match platform::read_pipe(&mut self.reader, &mut buffer[..size]) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            };
            let retain = count.min(self.limit - self.bytes.len());
            self.bytes.extend_from_slice(&buffer[..retain]);
            self.overflow |= retain < count;
            pending -= count;
        }
        Ok(())
    }
}

fn write_input(
    writer: &mut impl Write,
    mut remaining: &[u8],
    cancelled: &AtomicBool,
) -> io::Result<()> {
    while !remaining.is_empty() {
        if cancelled.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Command input cancelled",
            ));
        }
        match writer.write(remaining) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => remaining = &remaining[written..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(POLL_INTERVAL),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub fn run(spec: CommandSpec, cancel: &AtomicBool) -> CommandResult<ProcessOutput> {
    if cancel.load(Ordering::Acquire) {
        return Err(CommandError::cancelled());
    }
    let deadline = spec
        .timeout
        .map(|timeout| {
            Instant::now()
                .checked_add(timeout)
                .context("Command timeout is too large")
        })
        .transpose()
        .map_err(CommandError::io)?;
    let mut child = SpawnedProcess::spawn(&spec)
        .map_err(|error| CommandError::new(CommandErrorKind::Spawn, Some(error)))?;
    let (stdout_limit, stderr_limit, fail_overflow) = match spec.output {
        ProcessOutputMode::Inherit => (0, 0, false),
        ProcessOutputMode::Capture {
            stdout_limit,
            stderr_limit,
            fail_on_stdout_overflow,
        } => (stdout_limit, stderr_limit, fail_on_stdout_overflow),
    };
    let mut stdout = child
        .stdout
        .take()
        .map(|pipe| Capture::new(pipe, stdout_limit))
        .transpose()
        .map_err(CommandError::io)?;
    let mut stderr = child
        .stderr
        .take()
        .map(|pipe| Capture::new(pipe, stderr_limit))
        .transpose()
        .map_err(CommandError::io)?;
    let cancel_write = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::channel();
    let writer = if let Input::Bytes(input) = spec.stdin {
        let mut stdin = child.stdin.take().expect("piped stdin");
        platform::prepare_pipe(&stdin).map_err(CommandError::io)?;
        let writer_cancel = cancel_write.clone();
        Some(thread::spawn(move || {
            let result = write_input(&mut stdin, &input, &writer_cancel);
            drop(stdin);
            let _ = sender.send(result);
        }))
    } else {
        None
    };
    let mut written = writer.is_none();
    let mut input_error = None;
    let mut status = None;
    let mut cleaned = false;
    let mut result = (|| -> CommandResult<()> {
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(CommandError::cancelled());
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return Err(CommandError::new(CommandErrorKind::TimedOut, None));
            }
            if status.is_none() {
                status = child.try_wait().map_err(CommandError::io)?;
            }
            if !written {
                match receiver.try_recv() {
                    Ok(result) => {
                        input_error = result.err();
                        written = true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err(CommandError::io(anyhow::anyhow!(
                            "Command input writer stopped"
                        )));
                    }
                    Err(mpsc::TryRecvError::Empty) => (),
                }
            }
            // A writer failure is final even if a child keeps running. Prefer an
            // already available nonzero exit, never wait indefinitely for one.
            if written && input_error.is_some() && status.is_none() {
                status = child.try_wait().map_err(CommandError::io)?;
                if status.is_none() {
                    return Err(CommandError::io(input_error.take().unwrap()));
                }
            }
            if let Some(status) = status
                && !cleaned
                && (!status.success() || (written && !spec.keep_children_on_success))
            {
                child.terminate_group();
                cleaned = true;
            }
            if status.is_some() && written {
                if let Some(out) = &mut stdout {
                    out.finish().map_err(CommandError::io)?;
                }
                if let Some(err) = &mut stderr {
                    err.finish().map_err(CommandError::io)?;
                }
            } else {
                if let Some(out) = &mut stdout {
                    out.drain().map_err(CommandError::io)?;
                }
                if let Some(err) = &mut stderr {
                    err.drain().map_err(CommandError::io)?;
                }
            }
            if fail_overflow && stdout.as_ref().is_some_and(|out| out.overflow) {
                return Err(CommandError::new(CommandErrorKind::OutputLimit, None));
            }
            if let Some(status) = status
                && written
            {
                if matches!(spec.output, ProcessOutputMode::Inherit)
                    && platform::was_interrupted(status)
                {
                    cancel.store(true, Ordering::Release);
                    return Err(CommandError::cancelled());
                }
                if status.success()
                    && let Some(error) = input_error.take()
                {
                    return Err(CommandError::io(error));
                }
                if cancel.load(Ordering::Acquire) {
                    return Err(CommandError::cancelled());
                }
                return Ok(());
            }
            let wait_step = if stdout.is_none() && stderr.is_none() && written {
                Duration::from_millis(50)
            } else {
                POLL_INTERVAL
            };
            let wait_step = match deadline {
                Some(dl) => wait_step.min(dl.saturating_duration_since(Instant::now())),
                None => wait_step,
            };
            thread::sleep(wait_step);
        }
    })();
    if result.is_ok()
        && status.is_some_and(|status| status.success())
        && spec.keep_children_on_success
    {
        result = child.keep_children().map_err(CommandError::io);
    }
    if result.is_err() {
        cancel_write.store(true, Ordering::Release);
        // Always clean the managed group even if try_wait already reaped the parent.
        let terminated = child.terminate();
        status = status.or(terminated);
        if let Some(out) = &mut stdout
            && let Err(error) = out.finish()
        {
            result = result.map_err(|original| original.with_cleanup(error));
        }
        if let Some(err) = &mut stderr
            && let Err(error) = err.finish()
        {
            result = result.map_err(|original| original.with_cleanup(error));
        }
    }
    if let Some(writer) = writer {
        #[cfg(windows)]
        if result.is_err() {
            platform::cancel_writer(&writer);
        }
        let _ = writer.join();
    }
    let captured = CapturedOutput {
        stdout_truncated: stdout.as_ref().is_some_and(|out| out.overflow),
        stderr_truncated: stderr.as_ref().is_some_and(|out| out.overflow),
        stdout: stdout.map_or_else(Vec::new, |out| out.bytes),
        stderr: stderr.map_or_else(Vec::new, |out| out.bytes),
    };
    match result {
        Ok(()) => Ok(ProcessOutput {
            status: status.expect("finished command"),
            captured,
        }),
        Err(mut error) => {
            error.status = status;
            error.captured = captured;
            Err(error)
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) use platform::{drain_wake_pipe, new_wake_pipe, notify_wake_fd, poll_wake_pipe};

#[cfg(any(unix, test))]
pub(crate) fn notify_signal() {
    platform::notify_signal();
}

struct Subscriber {
    id: u64,
    cancel: Arc<AtomicBool>,
    on_wake: Box<dyn Fn() + Send + Sync>,
}

static SIGNAL_SUBSCRIBERS: Mutex<Vec<Subscriber>> = Mutex::new(Vec::new());
static SIGNAL_ROUTER: OnceLock<()> = OnceLock::new();
static NEXT_SUBSCRIBER_ID: AtomicU64 = AtomicU64::new(1);

fn ensure_signal_router() -> Result<()> {
    platform::init_signal_wake()?;
    SIGNAL_ROUTER.get_or_init(|| {
        thread::Builder::new()
            .name("clashtui-signals".into())
            .spawn(signal_router_loop)
            .expect("spawn signal router thread");
    });
    Ok(())
}

fn signal_router_loop() {
    loop {
        let interrupted = INTERRUPTED.swap(false, Ordering::AcqRel);
        let shutdown = shutdown_requested();
        {
            let subscribers = SIGNAL_SUBSCRIBERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for sub in subscribers.iter() {
                if interrupted || shutdown {
                    sub.cancel.store(true, Ordering::Release);
                }
                (sub.on_wake)();
            }
        }
        platform::wait_signal();
    }
}

fn remove_subscriber(id: u64) {
    let mut subscribers = SIGNAL_SUBSCRIBERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    subscribers.retain(|sub| sub.id != id);
}

/// Signals only publish atomic flags and trigger an async-signal-safe wake.
/// A single process-wide router forwards them to active subscribers without
/// polling or accessing locks in a signal handler.
pub struct SignalGuard {
    registration: Option<platform::Signals>,
    id: u64,
}
pub fn shutdown_requested() -> bool {
    SHUTDOWN.load(Ordering::Acquire)
}
pub fn signal_scope(cancel: Arc<AtomicBool>) -> Result<SignalGuard> {
    signal_scope_inner(cancel, Box::new(|| {}))
}
pub(crate) fn signal_scope_with_wake(
    cancel: Arc<AtomicBool>,
    on_wake: impl Fn() + Send + Sync + 'static,
) -> Result<SignalGuard> {
    signal_scope_inner(cancel, Box::new(on_wake))
}
fn signal_scope_inner(
    cancel: Arc<AtomicBool>,
    on_wake: Box<dyn Fn() + Send + Sync>,
) -> Result<SignalGuard> {
    ensure_signal_router()?;
    INTERRUPTED.store(false, Ordering::Release);
    let id = NEXT_SUBSCRIBER_ID.fetch_add(1, Ordering::Relaxed);
    {
        let mut subscribers = SIGNAL_SUBSCRIBERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        subscribers.push(Subscriber {
            id,
            cancel: cancel.clone(),
            on_wake,
        });
    }
    let registration = match platform::Signals::install() {
        Ok(registration) => registration,
        Err(error) => {
            remove_subscriber(id);
            return Err(error);
        }
    };
    if shutdown_requested() {
        cancel.store(true, Ordering::Release);
        let subscribers = SIGNAL_SUBSCRIBERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(sub) = subscribers.iter().find(|sub| sub.id == id) {
            (sub.on_wake)();
        }
    }
    Ok(SignalGuard {
        registration: Some(registration),
        id,
    })
}

impl SignalGuard {
    fn detach_registration(mut self) -> Option<platform::Signals> {
        self.registration.take()
    }

    /// Unsubscribe this guard's wake callback while keeping the low-level OS signal
    /// handlers installed through final process exit, preventing a late or duplicate
    /// terminal hangup signal from hitting `SIG_DFL` between teardown and `_exit(0)`.
    pub(crate) fn finish_for_exit(self) {
        std::mem::forget(self.detach_registration());
    }
}

impl Drop for SignalGuard {
    fn drop(&mut self) {
        self.registration.take();
        remove_subscriber(self.id);
    }
}

/// Popups and diagnostics contain text, never executable terminal controls.
pub fn display_output(bytes: &[u8]) -> String {
    let mut text = String::new();
    for c in String::from_utf8_lossy(bytes).chars() {
        if c.is_control() && !matches!(c, '\n' | '\r' | '\t') {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text
}

impl CapturedOutput {
    pub fn diagnostic(&self) -> String {
        let stdout = display_output(&self.stdout);
        let stderr = display_output(&self.stderr);
        let mut text = String::with_capacity(stdout.len() + stderr.len() + 20);
        text.push_str(&stdout);
        if !stdout.is_empty() && !stderr.is_empty() && !stdout.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&stderr);
        if self.stdout_truncated || self.stderr_truncated {
            text.push_str("\n[output truncated]");
        }
        text
    }
}

pub fn format_error(error: &anyhow::Error) -> String {
    let mut text = format!("{error:#}");
    for cause in error.chain() {
        if let Some(cmd_err) = cause.downcast_ref::<CommandError>() {
            let diagnostic = cmd_err.captured.diagnostic();
            if !diagnostic.is_empty() && !text.contains(&diagnostic) {
                text.push('\n');
                text.push_str(&diagnostic);
            }
            break;
        }
    }
    text
}

/// Resolve a bare executable name in `PATH` (using Windows `PATHEXT`/executable probing on Windows).
pub(crate) fn resolve_in_path(program: &OsStr) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        platform::resolve_in_path(program)
    }
    #[cfg(not(windows))]
    {
        let search = std::env::var_os("PATH").context("PATH is missing for executable lookup")?;
        for directory in std::env::split_paths(&search) {
            let candidate = directory.join(program);
            if is_unix_executable(&candidate) {
                return Ok(std::path::absolute(candidate)?);
            }
        }
        anyhow::bail!("{program:?} was not found in PATH")
    }
}

#[cfg(not(windows))]
fn is_unix_executable(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[cfg(test)]
pub(crate) static SIGNAL_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests;
