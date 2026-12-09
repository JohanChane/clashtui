//! Console/job handling, independent of the configured service manager.
//!
//! Spawns directly with `CreateProcessW` (`CREATE_SUSPENDED` + `STARTUPINFOEXW` +
//! `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`) so `PROCESS_INFORMATION` yields both `hProcess` and
//! `hThread` in O(1), avoiding system-wide `TH32CS_SNAPTHREAD` enumeration.

use anyhow::{Context, Result, bail};
use std::{
    ffi::OsStr,
    io::{self, PipeReader, PipeWriter},
    os::windows::{ffi::OsStrExt, io::AsRawHandle, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::ExitStatus,
    ptr,
    sync::{Mutex, OnceLock},
};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ALREADY_EXISTS,
        ERROR_BROKEN_PIPE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::{
        Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Pipes::PeekNamedPipe,
        Threading::{
            CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateEventW, CreateProcessW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
            GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
            LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION,
            ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, SetEvent,
            TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
        },
    },
};

use super::{
    CommandSpec, Input, ProcessOutputMode,
    win_cmdline::{encode_command_line, encode_env_block, ensure_no_nul},
};

/// Serialize inheritable-handle creation and `CreateProcessW` so concurrent spawns never
/// leak inheritable handles into an unrelated child process.
static CREATE_PROCESS_LOCK: Mutex<()> = Mutex::new(());

pub trait Pipe: io::Read + AsRawHandle {}
impl<T: io::Read + AsRawHandle> Pipe for T {}

pub fn prepare_pipe(_pipe: &impl AsRawHandle) -> io::Result<()> {
    Ok(())
}

pub fn pending_bytes(pipe: &impl Pipe) -> io::Result<usize> {
    let mut available = 0;
    // Each pipe has a single reader. Read only bytes already available, so a
    // background child retaining the write handle cannot make us wait for EOF.
    if unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            &mut available,
            ptr::null_mut(),
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
            Ok(0)
        } else {
            Err(error)
        };
    }
    Ok(available as usize)
}

pub fn read_pipe(pipe: &mut impl Pipe, buffer: &mut [u8]) -> io::Result<usize> {
    let available = pending_bytes(pipe)?;
    if available == 0 {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let count = buffer.len().min(available);
    pipe.read(&mut buffer[..count])
}

struct OwnedHandle(HANDLE);

unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    fn new(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

struct ProcThreadAttrList {
    storage: Vec<usize>,
}

impl ProcThreadAttrList {
    fn new_with_handles(handles: &[HANDLE]) -> io::Result<Self> {
        let mut size: usize = 0;
        let _ = unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut size) };
        if size == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
        let ptr: LPPROC_THREAD_ATTRIBUTE_LIST = storage.as_mut_ptr().cast();
        if unsafe { InitializeProcThreadAttributeList(ptr, 1, 0, &mut size) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let list = Self { storage };
        if unsafe {
            UpdateProcThreadAttribute(
                list.as_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                std::mem::size_of_val(handles),
                ptr::null_mut(),
                ptr::null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(list)
    }

    fn as_ptr(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST
    }
}

impl Drop for ProcThreadAttrList {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.as_ptr());
        }
    }
}

fn create_managed_job() -> Result<(ProcessGroup, String)> {
    let name = format!(
        "Local\\ClashtuiProcess-{}-{:016x}{:016x}",
        std::process::id(),
        fastrand::u64(..),
        fastrand::u64(..),
    );
    let wide_name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let job = OwnedHandle::new(unsafe { CreateJobObjectW(ptr::null(), wide_name.as_ptr()) })?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        bail!("Managed command Job name already exists");
    }
    let mut limits = unsafe { std::mem::zeroed::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok((ProcessGroup { job: Some(job) }, name))
}

fn duplicate_inheritable(raw: HANDLE) -> io::Result<OwnedHandle> {
    let current = unsafe { GetCurrentProcess() };
    let mut out: HANDLE = ptr::null_mut();
    if unsafe { DuplicateHandle(current, raw, current, &mut out, 0, 1, DUPLICATE_SAME_ACCESS) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    OwnedHandle::new(out)
}

fn inherit_std_handle(kind: STD_HANDLE) -> io::Result<Option<OwnedHandle>> {
    let raw = unsafe { GetStdHandle(kind) };
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Ok(None);
    }
    duplicate_inheritable(raw).map(Some)
}

fn to_wide_nul(s: &OsStr, what: &str) -> Result<Vec<u16>> {
    let mut wide: Vec<u16> = s.encode_wide().collect();
    ensure_no_nul(&wide, what)?;
    wide.push(0);
    Ok(wide)
}

fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

fn probe_executable_candidates(base: &Path) -> Option<PathBuf> {
    if base.extension().is_some() {
        return is_executable_file(base).then(|| base.to_path_buf());
    }
    if let Some(pathext) = std::env::var_os("PATHEXT") {
        let pathext = pathext.to_string_lossy();
        let exts: Vec<&str> = pathext
            .split(';')
            .map(|e| e.trim().trim_start_matches('.'))
            .filter(|e| !e.is_empty())
            .collect();
        if !exts.is_empty() {
            for ext in exts {
                let with_ext = base.with_extension(ext);
                if is_executable_file(&with_ext) {
                    return Some(with_ext);
                }
            }
            return is_executable_file(base).then(|| base.to_path_buf());
        }
    }
    for ext in ["exe", "com"] {
        let with_ext = base.with_extension(ext);
        if is_executable_file(&with_ext) {
            return Some(with_ext);
        }
    }
    is_executable_file(base).then(|| base.to_path_buf())
}

pub(super) fn resolve_in_path(program: &OsStr) -> Result<PathBuf> {
    let resolved = resolve_program(&CommandSpec::new(program, std::iter::empty::<&OsStr>()))?;
    Ok(std::path::absolute(resolved)?)
}

fn resolve_program(spec: &CommandSpec) -> Result<PathBuf> {
    let prog_wide: Vec<u16> = spec.program.encode_wide().collect();
    if prog_wide.is_empty() {
        bail!("Program path cannot be empty");
    }
    ensure_no_nul(&prog_wide, "Program path")?;

    let has_sep = prog_wide
        .iter()
        .any(|&u| u == b'\\' as u16 || u == b'/' as u16 || u == b':' as u16);
    if has_sep {
        let base = match &spec.cwd {
            Some(cwd) if Path::new(&spec.program).is_relative() => cwd.join(&spec.program),
            _ => PathBuf::from(&spec.program),
        };
        return probe_executable_candidates(&base).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("Program {:?} not found", spec.program),
            )
            .into()
        });
    }

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        search_dirs.push(dir.to_path_buf());
    }
    if let Some(sysroot) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir")) {
        let root = PathBuf::from(sysroot);
        search_dirs.push(root.join("System32"));
        search_dirs.push(root.join("System"));
        search_dirs.push(root);
    }
    let path_var = spec
        .envs
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var_os("PATH"));
    if let Some(path_var) = path_var {
        for dir in std::env::split_paths(&path_var) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            if let Some(cwd) = &spec.cwd
                && dir.is_relative()
            {
                search_dirs.push(cwd.join(dir));
            } else {
                search_dirs.push(dir);
            }
        }
    }

    for dir in search_dirs {
        if let Some(found) = probe_executable_candidates(&dir.join(&spec.program)) {
            return Ok(found);
        }
    }

    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("Program {:?} not found in PATH", spec.program),
    )
    .into())
}

pub struct SpawnedProcess {
    pub stdin: Option<PipeWriter>,
    pub stdout: Option<PipeReader>,
    pub stderr: Option<PipeReader>,
    process: OwnedHandle,
    exit_status: Option<ExitStatus>,
    group: ProcessGroup,
}

impl SpawnedProcess {
    pub fn spawn(spec: &CommandSpec) -> Result<Self> {
        let app_path =
            resolve_program(spec).with_context(|| format!("Failed to start {:?}", spec.program))?;
        let app_wide = to_wide_nul(app_path.as_os_str(), "Resolved program path")?;

        let prog_wide: Vec<u16> = spec.program.encode_wide().collect();
        let args_wide: Vec<Vec<u16>> = spec
            .args
            .iter()
            .map(|a| a.encode_wide().collect())
            .collect();
        let mut cmd_wide = encode_command_line(&prog_wide, &args_wide)
            .with_context(|| format!("Failed to encode arguments for {:?}", spec.program))?;

        let cwd_wide = spec
            .cwd
            .as_ref()
            .map(|cwd| to_wide_nul(cwd.as_os_str(), "Working directory"))
            .transpose()?;

        let (group, job_name) = create_managed_job()?;

        // Bundled UAC scripts pass CLASHTUI_PROCESS_JOB to their elevated process, which must
        // join the same Job before any service operation. Detached desktop openers/editors
        // (`keep_children_on_success`) must not inherit this internal variable.
        let inherited_env = std::env::vars_os()
            .map(|(k, v)| (k.encode_wide().collect(), v.encode_wide().collect()));
        let mut override_env: Vec<(Vec<u16>, Vec<u16>)> =
            Vec::with_capacity(spec.envs.len() + usize::from(!spec.keep_children_on_success));
        for (k, v) in &spec.envs {
            override_env.push((k.encode_wide().collect(), v.encode_wide().collect()));
        }
        if !spec.keep_children_on_success {
            override_env.push((
                "CLASHTUI_PROCESS_JOB".encode_utf16().collect(),
                job_name.encode_utf16().collect(),
            ));
        }
        let env_block = encode_env_block(inherited_env, override_env)?;

        let (process, thread, parent_stdin, parent_stdout, parent_stderr) = {
            let _guard = CREATE_PROCESS_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());

            let (parent_stdin, child_stdin) = match &spec.stdin {
                Input::Inherit => (None, inherit_std_handle(STD_INPUT_HANDLE)?),
                Input::Closed => {
                    let nul = std::fs::OpenOptions::new().read(true).open("NUL")?;
                    (None, Some(duplicate_inheritable(nul.as_raw_handle())?))
                }
                Input::Bytes(_) => {
                    let (reader, writer) = io::pipe()?;
                    let child = duplicate_inheritable(reader.as_raw_handle())?;
                    drop(reader);
                    (Some(writer), Some(child))
                }
            };

            let (parent_stdout, child_stdout, parent_stderr, child_stderr) = match spec.output {
                ProcessOutputMode::Inherit => (
                    None,
                    inherit_std_handle(STD_OUTPUT_HANDLE)?,
                    None,
                    inherit_std_handle(STD_ERROR_HANDLE)?,
                ),
                ProcessOutputMode::Capture { .. } => {
                    let (out_r, out_w) = io::pipe()?;
                    let child_out = duplicate_inheritable(out_w.as_raw_handle())?;
                    drop(out_w);
                    let (err_r, err_w) = io::pipe()?;
                    let child_err = duplicate_inheritable(err_w.as_raw_handle())?;
                    drop(err_w);
                    (Some(out_r), Some(child_out), Some(err_r), Some(child_err))
                }
            };

            let mut inheritable_handles = Vec::with_capacity(3);
            for h in [&child_stdin, &child_stdout, &child_stderr]
                .into_iter()
                .flatten()
            {
                if !inheritable_handles.contains(&h.0) {
                    inheritable_handles.push(h.0);
                }
            }

            let attr_list = if inheritable_handles.is_empty() {
                None
            } else {
                Some(ProcThreadAttrList::new_with_handles(&inheritable_handles)?)
            };

            let mut si_ex = STARTUPINFOEXW::default();
            if let Some(ref list) = attr_list {
                si_ex.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
                si_ex.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                si_ex.StartupInfo.hStdInput = child_stdin.as_ref().map_or(ptr::null_mut(), |h| h.0);
                si_ex.StartupInfo.hStdOutput =
                    child_stdout.as_ref().map_or(ptr::null_mut(), |h| h.0);
                si_ex.StartupInfo.hStdError =
                    child_stderr.as_ref().map_or(ptr::null_mut(), |h| h.0);
                si_ex.lpAttributeList = list.as_ptr();
            } else {
                si_ex.StartupInfo.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            }

            // Suspension closes the spawn/Job-assignment race. Keep the inherited console
            // and Ctrl-C behavior (no CREATE_NEW_PROCESS_GROUP).
            let mut flags = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT;
            if attr_list.is_some() {
                flags |= EXTENDED_STARTUPINFO_PRESENT;
            }

            let mut pi = PROCESS_INFORMATION::default();
            let spawned = unsafe {
                CreateProcessW(
                    app_wide.as_ptr(),
                    cmd_wide.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    i32::from(attr_list.is_some()),
                    flags,
                    env_block.as_ptr().cast(),
                    cwd_wide.as_ref().map_or(ptr::null(), Vec::as_ptr),
                    &si_ex.StartupInfo,
                    &mut pi,
                )
            };
            let spawn_err = (spawned == 0).then(io::Error::last_os_error);

            // Destroy the attribute list before dropping the handle array it references,
            // and close child-side pipe ends immediately in the parent.
            drop(attr_list);
            drop(inheritable_handles);
            drop(child_stdin);
            drop(child_stdout);
            drop(child_stderr);

            if let Some(error) = spawn_err {
                return Err(error).with_context(|| format!("Failed to start {:?}", spec.program));
            }

            let process = OwnedHandle::new(pi.hProcess)?;
            let thread = OwnedHandle::new(pi.hThread)?;
            (process, thread, parent_stdin, parent_stdout, parent_stderr)
        };

        if unsafe { AssignProcessToJobObject(group.job.as_ref().unwrap().0, process.0) } == 0 {
            let error = io::Error::last_os_error();
            kill_and_reap(&process);
            return Err(error).context("Failed to attach command to Job Object");
        }
        if unsafe { ResumeThread(thread.0) } == u32::MAX {
            let error = io::Error::last_os_error();
            kill_and_reap(&process);
            return Err(error).context("Failed to resume managed command");
        }
        drop(thread);

        Ok(Self {
            stdin: parent_stdin,
            stdout: parent_stdout,
            stderr: parent_stderr,
            process,
            exit_status: None,
            group,
        })
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.exit_status {
            return Ok(Some(status));
        }
        match unsafe { WaitForSingleObject(self.process.0, 0) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let status = read_exit_status(self.process.0)?;
                self.exit_status = Some(status);
                Ok(Some(status))
            }
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn terminate_group(&mut self) {
        self.group.terminate();
    }

    pub fn keep_children(&mut self) -> Result<()> {
        self.group.keep_children()
    }

    pub fn terminate(&mut self) -> Option<ExitStatus> {
        self.group.terminate();
        if let Some(status) = self.exit_status {
            return Some(status);
        }
        unsafe {
            TerminateProcess(self.process.0, 1);
        }
        if unsafe { WaitForSingleObject(self.process.0, INFINITE) } == WAIT_OBJECT_0
            && let Ok(status) = read_exit_status(self.process.0)
        {
            self.exit_status = Some(status);
        }
        self.exit_status
    }
}

impl Drop for SpawnedProcess {
    fn drop(&mut self) {
        self.terminate();
    }
}

fn kill_and_reap(process: &OwnedHandle) {
    unsafe {
        TerminateProcess(process.0, 1);
        WaitForSingleObject(process.0, INFINITE);
    }
}

fn read_exit_status(process: HANDLE) -> io::Result<ExitStatus> {
    let mut code: u32 = 0;
    if unsafe { GetExitCodeProcess(process, &mut code) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(ExitStatus::from_raw(code))
}

struct ProcessGroup {
    job: Option<OwnedHandle>,
}

impl ProcessGroup {
    fn terminate(&mut self) {
        if let Some(job) = self.job.take() {
            unsafe {
                TerminateJobObject(job.0, 1);
            }
            // Close immediately. An elevated script still waiting for UAC then
            // cannot open the Job; an already-open handle closes before work.
        }
    }

    fn keep_children(&mut self) -> Result<()> {
        if let Some(job) = &self.job {
            let limits = unsafe { std::mem::zeroed::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() };
            if unsafe {
                SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of_val(&limits) as u32,
                )
            } == 0
            {
                return Err(io::Error::last_os_error().into());
            }
        }
        // Clearing KILL_ON_JOB_CLOSE before closing releases surviving children.
        self.job.take();
        Ok(())
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.terminate();
    }
}

pub fn was_interrupted(status: ExitStatus) -> bool {
    status.code() == Some(0xC000_013Au32 as i32)
}

static SIGNAL_WAKE_INIT: Mutex<()> = Mutex::new(());
static SIGNAL_WAKE: OnceLock<isize> = OnceLock::new();

pub fn init_signal_wake() -> io::Result<()> {
    if SIGNAL_WAKE.get().is_some() {
        return Ok(());
    }
    let _guard = SIGNAL_WAKE_INIT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if SIGNAL_WAKE.get().is_some() {
        return Ok(());
    }
    let handle = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let _ = SIGNAL_WAKE.set(handle as isize);
    Ok(())
}

pub fn notify_signal() {
    if let Some(&handle) = SIGNAL_WAKE.get() {
        unsafe {
            SetEvent(handle as HANDLE);
        }
    }
}

pub fn wait_signal() {
    let Some(&handle) = SIGNAL_WAKE.get() else {
        return;
    };
    if unsafe { WaitForSingleObject(handle as HANDLE, INFINITE) } != WAIT_OBJECT_0 {
        std::thread::sleep(super::POLL_INTERVAL);
    }
}

unsafe extern "system" fn console_control(event: u32) -> i32 {
    use std::sync::atomic::Ordering;
    match event {
        0 | 1 => {
            super::INTERRUPTED.store(true, Ordering::Release);
            notify_signal();
            1
        }
        2 | 5 | 6 => {
            super::SHUTDOWN.store(true, Ordering::Release);
            notify_signal();
            1
        }
        _ => 0,
    }
}
pub struct Signals;
impl Signals {
    pub fn install() -> Result<Self> {
        if unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(console_control), 1)
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self)
    }
}
impl Drop for Signals {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(console_control), 0);
        }
    }
}

/// A descendant outside the Job may retain stdin. Cancel the dedicated writer's
/// synchronous I/O as well as setting its token; retry to close the check/write race.
pub fn cancel_writer(writer: &std::thread::JoinHandle<()>) {
    while !writer.is_finished() {
        unsafe {
            windows_sys::Win32::System::IO::CancelSynchronousIo(writer.as_raw_handle());
        }
        std::thread::sleep(super::POLL_INTERVAL);
    }
}
