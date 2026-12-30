//! End-to-end and unit tests for standalone installer scripts under `installs/`.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
