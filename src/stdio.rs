//! Non-panicking standard stream helpers and formatting macros.

#[allow(unused_macros)]
macro_rules! out {
    ($($tt:tt)*) => {{
        use std::io::Write as _;
        let mut handle = std::io::stdout().lock();
        write!(handle, $($tt)*).and_then(|()| handle.flush())
    }};
}

#[allow(unused_macros)]
macro_rules! outln {
    ($($tt:tt)*) => {{
        use std::io::Write as _;
        writeln!(std::io::stdout(), $($tt)*)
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
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
    })
}

#[cfg(test)]
mod tests {
    use super::is_broken_pipe;

    #[test]
    fn broken_pipe_detection_walks_anyhow_chain() {
        let pipe = anyhow::Error::from(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "pipe closed",
        ))
        .context("writing CLI output");
        assert!(is_broken_pipe(&pipe));

        let other = anyhow::Error::from(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ));
        assert!(!is_broken_pipe(&other));
    }
}
