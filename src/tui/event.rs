//! Unified TUI event definitions and cross-thread / cross-task UI event bus.
//!
//! Sits at the bottom of `crate::tui` alongside `key` and `theme` so service and page modules
//! depend strictly one-way on `event` without any upward circular imports.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use ratatui::Frame;
use tokio::sync::{
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    oneshot,
};

use super::key::Key;
use crate::command::{CommandError, CommandResult};
use crate::config::{CoreType, database::Profile};
use crate::scripts::{ActionResult, StatusReport};
use crate::service::CoreReloadOutcome;

/// All lifecycle and broadcast events a page can receive.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::tui) enum Event {
    /// Delivered once to each tab at startup, before any Shown event.
    Init,
    /// The tab becomes visible.
    Shown,
    /// The tab becomes hidden and stops receiving Tick and broadcasts.
    Hidden,
    /// Delivered at the `Page::TICK` interval while visible.
    Tick,

    // Broadcasts: emitted through `UiTx`; delivered to `CoreMonitor` and the visible tab.
    Core(CoreEvent),
    File(FileEvent),
}

/// Changes to the core (mihomo / sing-box).
#[derive(Clone, Debug, PartialEq)]
pub(in crate::tui) enum CoreEvent {
    /// Core availability changed. Only `CoreMonitor` emits this, and only when the status changes.
    StatusChanged(CoreStatus),
    /// Runtime configuration was reloaded (profile selection / active update) or patched (Settings).
    ConfigChanged,
    /// All connections were closed outside the Connections page.
    ConnectionsClosed,
}

/// Changes to files managed by clashtui.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::tui) enum FileEvent {
    /// Profile list or metadata changed.
    ProfilesChanged,
    /// The active profile's files finished updating and should be re-applied through `Commands`.
    ActiveProfileUpdated(Profile),
}

/// Current state of the configured core, combining service and API status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::tui) enum CoreStatus {
    /// No confirmed result yet: at startup or awaiting confirmation after a service command.
    #[default]
    Unknown,
    /// The configured core service is stopped, so its API is unreachable.
    Stopped,
    /// The service is running or its state is unknown, but the API is unreachable.
    Unreachable { reason: String },
    /// The API returned data from a different core.
    Mismatch {
        running: CoreType,
        expected: CoreType,
    },
    /// The API is available and belongs to the configured core.
    Ready { version: String },
}

impl CoreStatus {
    /// `Ok` permits API requests; `Err` contains the reason the page should display.
    pub fn ready(&self) -> Result<(), String> {
        match self {
            Self::Ready { .. } => Ok(()),
            Self::Unknown => Err("Detecting core...".into()),
            Self::Stopped => Err("Core service is not running".into()),
            Self::Unreachable { reason } => Err(reason.clone()),
            Self::Mismatch { running, expected } => Err(format!(
                "API returned {running} data, but {expected} is configured"
            )),
        }
    }
}

/// Events that can be broadcast. Lifecycle events do not implement this, so `tx.emit(Event::Shown)` cannot compile.
pub(in crate::tui) trait Broadcast: Into<Event> + Send + 'static {}
impl Broadcast for CoreEvent {}
impl Broadcast for FileEvent {}
impl From<CoreEvent> for Event {
    fn from(e: CoreEvent) -> Self {
        Self::Core(e)
    }
}
impl From<FileEvent> for Event {
    fn from(e: FileEvent) -> Self {
        Self::File(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::tui) enum SignalEvent {
    #[cfg(unix)]
    Suspend,
    #[cfg(unix)]
    Continue,
    Shutdown,
}

/// Raw outcome of a background `/version` probe sent over `UiBus` to `App`.
#[derive(Clone, Debug)]
pub(in crate::tui) struct ProbeOutcome {
    pub result: Result<(CoreType, String), String>,
    pub settling: bool,
}

#[derive(Debug)]
pub(in crate::tui) struct ScriptTarget {
    pub core: CoreType,
    pub id: String,
    pub path: Option<PathBuf>,
    pub copy: bool,
    pub changes_service: bool,
}

#[derive(Debug)]
pub(in crate::tui) enum CommandEvent {
    Script {
        target: ScriptTarget,
        result: anyhow::Result<ActionResult>,
    },
    Status {
        core: CoreType,
        result: anyhow::Result<StatusReport>,
    },
    Checked {
        name: String,
        result: anyhow::Result<()>,
    },
    CoreSwitched {
        src: CoreType,
        dst: CoreType,
        result: anyhow::Result<()>,
    },
    ProfileApplied {
        core: CoreType,
        saved: bool,
        result: anyhow::Result<CoreReloadOutcome>,
    },
    Failed {
        error: String,
    },
}

#[derive(Clone, Debug)]
pub(in crate::tui) struct LogEntry {
    pub level: String,
    pub payload: String,
    pub time: String,
}

pub(in crate::tui) type ModeRestorer = Arc<dyn Fn() -> std::io::Result<()> + Send + Sync>;

pub(in crate::tui) struct LeaseReply {
    slot: Mutex<Option<CommandResult<ModeRestorer>>>,
    cvar: Condvar,
}

impl LeaseReply {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            slot: Mutex::new(None),
            cvar: Condvar::new(),
        })
    }

    pub fn send(&self, value: CommandResult<ModeRestorer>) -> bool {
        let mut slot = self.slot.lock().unwrap();
        if slot.is_some() {
            return false;
        }
        *slot = Some(value);
        self.cvar.notify_all();
        true
    }

    pub fn wait(&self, is_cancelled: impl Fn() -> bool) -> CommandResult<ModeRestorer> {
        let mut slot = self.slot.lock().unwrap();
        loop {
            if let Some(result) = slot.take() {
                return result;
            }
            if is_cancelled() {
                // Mark slot cancelled so a late handoff sees the request was abandoned.
                *slot = Some(Err(CommandError::cancelled()));
                return Err(CommandError::cancelled());
            }
            slot = self
                .cvar
                .wait_timeout(slot, Duration::from_millis(25))
                .unwrap()
                .0;
        }
    }
}

pub(in crate::tui) struct LeaseRequest {
    pub reply: Arc<LeaseReply>,
    pub released: oneshot::Receiver<()>,
}

impl LeaseRequest {
    pub fn cancel(self) {
        self.reply.send(Err(CommandError::cancelled()));
    }
}

pub(in crate::tui) enum Route {
    Keep,
    Send,
    Drop,
}

pub(in crate::tui) trait PopupView {
    fn handle_key_event(&mut self, kv: &Key) -> Route;
    fn handle_paste(&mut self, text: &str);
    fn render(&mut self, f: &mut Frame);
    fn is_fullscreen(&self) -> bool {
        false
    }
    fn send(self: Box<Self>);
}

pub(in crate::tui) type WrappedPopup = Box<dyn PopupView + Send>;

pub(in crate::tui) enum UiMsg {
    Broadcast(Event),
    Popup(WrappedPopup),
    Notice(String),
    CommandDone(CommandEvent),
    CoreProbed(ProbeOutcome),
    TerminalLease(LeaseRequest),
    Signal(SignalEvent),
    Logs {
        session_id: u64,
        entries: Vec<LogEntry>,
    },
}

#[derive(Clone)]
pub(in crate::tui) struct UiTx(UnboundedSender<UiMsg>);

pub(in crate::tui) struct UiRx(UnboundedReceiver<UiMsg>);

pub(in crate::tui) struct UiBus;

impl UiBus {
    pub fn channel() -> (UiTx, UiRx) {
        let (tx, rx) = unbounded_channel();
        (UiTx(tx), UiRx(rx))
    }
}

impl UiTx {
    pub fn send(&self, msg: UiMsg) {
        let _ = self.0.send(msg);
    }

    pub fn emit(&self, event: impl Broadcast) {
        let event = event.into();
        log::debug!("emit {event:?}");
        self.send(UiMsg::Broadcast(event));
    }

    pub fn popup(&self, wrapped: WrappedPopup) {
        self.send(UiMsg::Popup(wrapped));
    }

    pub fn notice(&self, message: impl Into<String>) {
        self.send(UiMsg::Notice(message.into()));
    }

    pub fn command_done(&self, event: CommandEvent) {
        self.send(UiMsg::CommandDone(event));
    }

    pub fn core_probed(&self, outcome: ProbeOutcome) {
        self.send(UiMsg::CoreProbed(outcome));
    }

    pub fn terminal_lease(&self, request: LeaseRequest) -> Result<(), LeaseRequest> {
        self.0.send(UiMsg::TerminalLease(request)).map_err(|err| {
            let UiMsg::TerminalLease(req) = err.0 else {
                unreachable!()
            };
            req
        })
    }

    pub fn signal(&self, signal: SignalEvent) {
        self.send(UiMsg::Signal(signal));
    }

    pub fn logs(&self, session_id: u64, entries: Vec<LogEntry>) {
        if !entries.is_empty() {
            self.send(UiMsg::Logs {
                session_id,
                entries,
            });
        }
    }

    #[cfg(test)]
    pub fn noop() -> Self {
        let (tx, _) = unbounded_channel();
        Self(tx)
    }
}

impl UiRx {
    pub async fn recv(&mut self) -> Option<UiMsg> {
        self.0.recv().await
    }

    pub fn try_recv(&mut self) -> Option<UiMsg> {
        self.0.try_recv().ok()
    }

    pub fn close(&mut self) {
        self.0.close();
    }
}
