//! Integration tests for standalone installer scripts under `installs/`.

#[path = "installer/support.rs"]
mod support;
#[cfg(unix)]
#[path = "installer/unix.rs"]
mod unix;
#[cfg(windows)]
#[path = "installer/windows.rs"]
mod windows;
