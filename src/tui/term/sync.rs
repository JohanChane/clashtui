use super::crossterm;
use std::{
    io::Write,
    sync::{Arc, Mutex},
};

pub(super) const INITIAL_FRAME_CAPACITY: usize = 16 * 1024;

pub(in crate::tui) trait FrameSink {
    fn write_chunk(&mut self, data: &[u8]) -> std::io::Result<()>;
}

pub(in crate::tui) struct StdoutSink;

impl FrameSink for StdoutSink {
    fn write_chunk(&mut self, data: &[u8]) -> std::io::Result<()> {
        let mut out = std::io::stdout().lock();
        out.write_all(data)?;
        out.flush()
    }
}

pub(super) struct FrameBuffer<S> {
    pub(super) buf: Vec<u8>,
    pub(super) syncing: bool,
    pub(super) closed: bool,
    sink: S,
}

pub(super) struct FrameWriter<S> {
    state: Arc<Mutex<FrameBuffer<S>>>,
}

impl<S: FrameSink> Write for FrameWriter<S> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.closed {
            return Ok(data.len());
        }
        guard.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.closed || guard.syncing || guard.buf.is_empty() {
            return Ok(());
        }
        let state = &mut *guard;
        let res = state.sink.write_chunk(&state.buf);
        state.buf.clear();
        res
    }
}

struct SyncFrameGuard<'a, S> {
    state: &'a Mutex<FrameBuffer<S>>,
    active: bool,
}

impl<S> Drop for SyncFrameGuard<'_, S> {
    fn drop(&mut self) {
        if self.active {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.syncing = false;
            guard.buf.clear();
        }
    }
}

/// Synchronized full-frame terminal wrapper using DEC Mode 2026 (`?2026h` / `?2026l`).
/// Buffers each frame in memory and suppresses intermediate `CrosstermBackend` flushes
/// so every frame is emitted in a single `write_all` + `flush`.
pub(in crate::tui) struct SyncTerminal<S: FrameSink = StdoutSink> {
    terminal: ratatui::Terminal<ratatui::backend::CrosstermBackend<FrameWriter<S>>>,
    pub(super) state: Arc<Mutex<FrameBuffer<S>>>,
}

impl SyncTerminal<StdoutSink> {
    pub(in crate::tui) fn new() -> std::io::Result<Self> {
        Self::from_parts(StdoutSink, ratatui::Viewport::Fullscreen)
    }
}

impl<S: FrameSink> SyncTerminal<S> {
    fn from_parts(sink: S, viewport: ratatui::Viewport) -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(FrameBuffer {
            buf: Vec::with_capacity(INITIAL_FRAME_CAPACITY),
            syncing: false,
            closed: false,
            sink,
        }));
        let backend = ratatui::backend::CrosstermBackend::new(FrameWriter {
            state: Arc::clone(&state),
        });
        let terminal =
            ratatui::Terminal::with_options(backend, ratatui::TerminalOptions { viewport })?;
        Ok(Self { terminal, state })
    }

    #[cfg(test)]
    pub(in crate::tui) fn with_fixed_viewport(
        sink: S,
        width: u16,
        height: u16,
    ) -> std::io::Result<Self> {
        Self::from_parts(
            sink,
            ratatui::Viewport::Fixed(ratatui::layout::Rect::new(0, 0, width, height)),
        )
    }

    pub(in crate::tui) fn draw(
        &mut self,
        render: impl FnOnce(&mut ratatui::Frame),
    ) -> std::io::Result<()> {
        self.try_draw(|frame| {
            render(frame);
            Ok::<(), std::io::Error>(())
        })
    }

    pub(in crate::tui) fn try_draw<E>(
        &mut self,
        render: impl FnOnce(&mut ratatui::Frame) -> std::result::Result<(), E>,
    ) -> std::io::Result<()>
    where
        E: Into<std::io::Error>,
    {
        {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.buf.clear();
            guard.syncing = true;
            if let Err(err) =
                crossterm::queue!(&mut guard.buf, crossterm::terminal::BeginSynchronizedUpdate)
            {
                guard.syncing = false;
                guard.buf.clear();
                return Err(err);
            }
        }

        let mut sync_guard = SyncFrameGuard {
            state: &self.state,
            active: true,
        };

        self.terminal.try_draw(render)?;

        sync_guard.active = false;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let append_res =
            crossterm::queue!(&mut guard.buf, crossterm::terminal::EndSynchronizedUpdate);
        guard.syncing = false;
        if let Err(err) = append_res {
            guard.buf.clear();
            return Err(err);
        }
        let state = &mut *guard;
        let write_res = state.sink.write_chunk(&state.buf);
        state.buf.clear();
        write_res
    }

    pub(in crate::tui) fn autoresize(&mut self) -> std::io::Result<()> {
        self.terminal.autoresize()
    }

    pub(in crate::tui) fn clear(&mut self) -> std::io::Result<()> {
        self.terminal.clear()
    }
}

impl<S: FrameSink> Drop for SyncTerminal<S> {
    fn drop(&mut self) {
        // Close the sink before `ratatui::Terminal::drop` runs: `Terminal::drop` calls
        // `show_cursor()` and prints to `stderr` via `std::eprintln!` on error, which
        // would panic and abort when the PTY is gone (`EIO`). Cursor restoration is
        // handled centrally by `TerminalSession::restore`.
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.closed = true;
        guard.syncing = false;
        guard.buf.clear();
    }
}
