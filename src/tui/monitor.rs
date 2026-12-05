//! Continuously probe service and API status, combine them into CoreStatus, and broadcast changes.

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::config::{CONFIG, CoreType};
use crate::functions::restful::core_detect;
use crate::scripts::{ServiceState, StatusReport};
use crate::tui::event::{CoreEvent, CoreStatus, Event, emit};

static SERVICE_STATUS: RwLock<[Option<Result<ServiceState, ()>>; 2]> = RwLock::new([None; 2]);
static API_UNREACHABLE: AtomicBool = AtomicBool::new(false);

fn api_unreachable() -> bool {
    API_UNREACHABLE.load(Ordering::Acquire)
}

fn clear_api_unreachable() {
    API_UNREACHABLE.store(false, Ordering::Release);
}

/// Update cached service status; write and return true only when the value changed.
fn update_service_status(core: CoreType, status: Option<Result<ServiceState, ()>>) -> bool {
    if SERVICE_STATUS.read().unwrap()[core.index()] == status {
        return false;
    }
    let slot = &mut SERVICE_STATUS.write().unwrap()[core.index()];
    let changed = *slot != status;
    *slot = status;
    changed
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::tui) enum PollScope {
    None,
    CurrentOnFailure,
    Both,
}

fn should_poll(core: CoreType, scope: PollScope) -> bool {
    match scope {
        PollScope::None => false,
        PollScope::CurrentOnFailure => core == CONFIG.current_core() && api_unreachable(),
        PollScope::Both => true,
    }
}

#[cfg(test)]
pub(in crate::tui) fn is_api_unreachable() -> bool {
    api_unreachable()
}

#[cfg(test)]
pub(in crate::tui) fn set_api_unreachable(unreachable: bool) {
    API_UNREACHABLE.store(unreachable, Ordering::Release);
}

#[cfg(test)]
pub(in crate::tui) fn set_service_status(
    core: CoreType,
    status: Option<Result<ServiceState, ()>>,
) -> bool {
    update_service_status(core, status)
}

pub(in crate::tui) fn service_status(core: CoreType) -> Option<Result<ServiceState, ()>> {
    SERVICE_STATUS.read().unwrap()[core.index()]
}

const PERIOD: Duration = Duration::from_secs(2);
const STATUS_POLL_PERIOD: Duration = Duration::from_secs(5);
/// Confirmation window after a service command: probe rapidly without treating Unreachable as final.
const SETTLE: Duration = Duration::from_secs(3);
const SETTLE_PERIOD: Duration = Duration::from_millis(300);

/// Latest core status. Only the run task writes it.
static STATUS: RwLock<CoreStatus> = RwLock::new(CoreStatus::Unknown);

/// Core status snapshot, updated before StatusChanged is emitted.
pub fn status() -> CoreStatus {
    STATUS.read().unwrap().clone()
}

#[cfg(test)]
pub(in crate::tui) fn set_status(status: CoreStatus) {
    *STATUS.write().unwrap() = status;
}

/// Reasons to wake the background task.
enum Wake {
    /// A service command ran: publish Unknown and enter the confirmation window.
    Service,
    /// Runtime configuration changed: probe immediately.
    Config,
    /// Service status changed while API was unreachable: re-evaluate immediately.
    Status,
}

/// Foreground handle for CoreMonitor, owned by App. The run task probes in the background.
pub(in crate::tui) struct CoreMonitor {
    wake: UnboundedSender<Wake>,
    status_due: [Instant; 2],
    next_status: usize,
}

impl CoreMonitor {
    pub fn start() -> Self {
        let (wake, woken) = unbounded_channel();
        tokio::spawn(run(woken));
        Self {
            wake,
            status_due: [Instant::now(); 2],
            next_status: CONFIG.current_core().index(),
        }
    }

    /// App forwards broadcast events here. Only the run task writes STATUS.
    pub fn on_event(&self, event: &Event) {
        if matches!(event, Event::Core(CoreEvent::ConfigChanged)) {
            let _ = self.wake.send(Wake::Config);
        }
    }

    /// Invalidate cached status after a service-mutating command and wake the probe loop.
    pub fn invalidate(&mut self, core: CoreType) {
        self.status_due[core.index()] = Instant::now();
        update_service_status(core, None);
        clear_api_unreachable();
        let _ = self.wake.send(Wake::Service);
    }

    pub fn record_status(
        &self,
        core: CoreType,
        scope: PollScope,
        result: &anyhow::Result<StatusReport>,
    ) {
        match result {
            Ok(report) => report.log_diagnostic(core),
            Err(error) => {
                log::warn!(
                    "{core}: status_core: {}",
                    crate::command::format_error(error)
                );
            }
        }
        if should_poll(core, scope) {
            let status = Some(result.as_ref().map(|report| report.state).map_err(|_| ()));
            if update_service_status(core, status)
                && core == CONFIG.current_core()
                && api_unreachable()
            {
                let _ = self.wake.send(Wake::Status);
            }
        }
    }

    pub fn sync_cache(&mut self, now: Instant, scope: PollScope) {
        if scope != PollScope::Both {
            self.next_status = CONFIG.current_core().index();
        }
        for core in CoreType::ALL {
            if !should_poll(core, scope) {
                update_service_status(core, None);
                self.status_due[core.index()] = now;
            }
        }
    }

    pub fn next_due_poll(&mut self, now: Instant, scope: PollScope) -> Option<CoreType> {
        let core = (0..2)
            .map(|offset| CoreType::ALL[(self.next_status + offset) % 2])
            .find(|core| should_poll(*core, scope) && self.status_due[core.index()] <= now)?;
        self.next_status = (core.index() + 1) % 2;
        self.status_due[core.index()] = now + STATUS_POLL_PERIOD;
        Some(core)
    }

    pub fn next_poll_due(&self, scope: PollScope) -> Option<Instant> {
        CoreType::ALL
            .into_iter()
            .filter(|core| should_poll(*core, scope))
            .map(|core| self.status_due[core.index()])
            .min()
    }

    #[cfg(test)]
    pub(in crate::tui) fn status_due(&self, core: CoreType) -> Instant {
        self.status_due[core.index()]
    }

    #[cfg(test)]
    pub(in crate::tui) fn set_status_due(&mut self, core: CoreType, due: Instant) {
        self.status_due[core.index()] = due;
    }

    #[cfg(test)]
    pub(in crate::tui) fn next_status_core(&self) -> CoreType {
        CoreType::ALL[self.next_status]
    }

    #[cfg(test)]
    pub(in crate::tui) fn set_next_status_core(&mut self, core: CoreType) {
        self.next_status = core.index();
    }
}

async fn run(mut woken: UnboundedReceiver<Wake>) {
    let mut settle_until: Option<Instant> = None;
    loop {
        let status = tokio::task::spawn_blocking(probe).await.unwrap();
        let settling = settle_until.is_some_and(|until| Instant::now() < until);
        // During confirmation, treat a running service with an unreachable API as still starting; do not publish.
        if !(settling && matches!(status, CoreStatus::Unreachable { .. })) {
            publish(status);
        }
        let period = if settling { SETTLE_PERIOD } else { PERIOD };
        tokio::select! {
            _ = tokio::time::sleep(period) => {}
            reason = woken.recv() => match reason {
                Some(Wake::Service) => {
                    // A service command invalidates the previous result; pages immediately stop using stale data.
                    // The next transition from Unknown refreshes pages even after a quick restart.
                    clear_api_unreachable();
                    publish(CoreStatus::Unknown);
                    settle_until = Some(Instant::now() + SETTLE);
                }
                Some(Wake::Config | Wake::Status) => {}
                None => break,
            }
        }
    }
}

/// Publish only on transitions; do nothing if the status is unchanged.
fn publish(status: CoreStatus) {
    {
        let mut current = STATUS.write().unwrap();
        if *current == status {
            return;
        }
        *current = status.clone();
    }
    crate::functions::restful::set_core_mismatch(matches!(status, CoreStatus::Mismatch { .. }));
    emit(CoreEvent::StatusChanged(status));
}

/// Run on a blocking thread. The mismatch guard in request() does not affect /version.
/// Probe the API first; use the command scheduler's service snapshot on failure.
fn probe() -> CoreStatus {
    match core_detect::probe() {
        Ok((running, _)) if running != CONFIG.current_core() => {
            API_UNREACHABLE.store(false, Ordering::Release);
            CoreStatus::Mismatch { running }
        }
        Ok((_, version)) => {
            API_UNREACHABLE.store(false, Ordering::Release);
            CoreStatus::Ready { version }
        }
        Err(error) => {
            if !API_UNREACHABLE.swap(true, Ordering::AcqRel) {
                crate::tui::app::WAKE_UI.notify_one();
            }
            match SERVICE_STATUS.read().unwrap()[CONFIG.current_core().index()] {
                Some(Ok(ServiceState::Inactive | ServiceState::Missing)) => CoreStatus::Stopped,
                // The service is running, or its state is unknown (e.g. system-level launchd on macOS).
                _ => CoreStatus::Unreachable {
                    reason: error.to_string(),
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_service_status_reports_only_changes() {
        let core = CoreType::Mihomo;
        set_service_status(core, None);
        assert!(!set_service_status(core, None));
        assert!(set_service_status(core, Some(Ok(ServiceState::Inactive))));
        assert_eq!(service_status(core), Some(Ok(ServiceState::Inactive)));
        assert!(!set_service_status(core, Some(Ok(ServiceState::Inactive))));
        assert!(set_service_status(core, Some(Ok(ServiceState::Active))));
        assert_eq!(service_status(core), Some(Ok(ServiceState::Active)));
        assert!(set_service_status(core, Some(Err(()))));
        assert!(!set_service_status(core, Some(Err(()))));
        assert!(set_service_status(core, None));
        assert!(!set_service_status(core, None));
    }
}
