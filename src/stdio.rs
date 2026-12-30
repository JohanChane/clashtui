//! Non-panicking standard stream helpers and formatting macros.

/// Error wrapper marking failures on this process's own `stdout` stream so `main()`
/// distinguishes CLI pipe closure from `BrokenPipe` on HTTP sockets or child pipes.
#[derive(Debug)]
pub(crate) struct StdoutError(pub(crate) std::io::Error);

impl std::fmt::Display for StdoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for StdoutError {}

pub(crate) fn write_stdout(bytes: &[u8]) -> Result<(), StdoutError> {
    use std::io::Write as _;
    let mut handle = std::io::stdout().lock();
    handle
        .write_all(bytes)
        .and_then(|()| handle.flush())
        .map_err(StdoutError)
}

#[allow(unused_macros)]
macro_rules! out {
    ($($tt:tt)*) => {{
        use std::io::Write as _;
        let mut handle = std::io::stdout().lock();
        write!(handle, $($tt)*)
            .and_then(|()| handle.flush())
            .map_err($crate::stdio::StdoutError)
    }};
}

#[allow(unused_macros)]
macro_rules! outln {
    ($($tt:tt)*) => {{
        use std::io::Write as _;
        writeln!(std::io::stdout(), $($tt)*).map_err($crate::stdio::StdoutError)
    }};
}

#[allow(unused_macros)]
macro_rules! errln {
    ($($tt:tt)*) => {{
        use std::io::Write as _;
        writeln!(std::io::stderr(), $($tt)*)
    }};
}

pub(crate) fn is_broken_pipe(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<StdoutError>()
            .is_some_and(|out| out.0.kind() == std::io::ErrorKind::BrokenPipe)
    })
}

#[cfg(test)]
mod tests {
    use super::{StdoutError, is_broken_pipe};

    #[test]
    fn broken_pipe_matches_only_stdout_errors_not_socket_or_child_pipes() {
        let stdout_pipe = anyhow::Error::new(StdoutError(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "stdout pipe closed",
        )))
        .context("writing CLI output");
        assert!(is_broken_pipe(&stdout_pipe));

        // Non-stdout BrokenPipe (e.g. minreq HTTP socket or child stdin) must not be swallowed.
        let socket_pipe = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "peer closed socket",
        ))
        .context("HTTP request failed");
        assert!(!is_broken_pipe(&socket_pipe));

        let stdout_enospc = anyhow::Error::new(StdoutError(std::io::Error::other("disk full")));
        assert!(!is_broken_pipe(&stdout_enospc));
    }
}
