//! Single-channel cross-thread / cross-task UI event bus.

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::{commands, event, monitor, popup, signals, term};

pub(in crate::tui) enum UiMsg {
    Broadcast(event::Event),
    Popup(popup::Wrapped),
    Notice(String),
    CommandDone(commands::CommandEvent),
    CoreProbed(monitor::ProbeOutcome),
    TerminalLease(term::LeaseRequest),
    Signal(signals::SignalEvent),
    LogsArrived,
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

    pub fn emit(&self, event: impl event::Broadcast) {
        let event = event.into();
        log::debug!("emit {event:?}");
        self.send(UiMsg::Broadcast(event));
    }

    pub fn popup(&self, wrapped: popup::Wrapped) {
        self.send(UiMsg::Popup(wrapped));
    }

    pub fn notice(&self, message: impl Into<String>) {
        self.send(UiMsg::Notice(message.into()));
    }

    pub fn command_done(&self, event: commands::CommandEvent) {
        self.send(UiMsg::CommandDone(event));
    }

    pub fn core_probed(&self, outcome: monitor::ProbeOutcome) {
        self.send(UiMsg::CoreProbed(outcome));
    }

    pub fn terminal_lease(&self, request: term::LeaseRequest) -> Result<(), term::LeaseRequest> {
        self.0.send(UiMsg::TerminalLease(request)).map_err(|err| {
            let UiMsg::TerminalLease(req) = err.0 else {
                unreachable!()
            };
            req
        })
    }

    pub fn signal(&self, signal: signals::SignalEvent) {
        self.send(UiMsg::Signal(signal));
    }

    pub fn logs_arrived(&self) {
        self.send(UiMsg::LogsArrived);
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
