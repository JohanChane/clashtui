//! Continuously probe service and API status, combine them into CoreStatus, and publish changes.

use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::config::CoreType;
use crate::functions::restful::core_detect;
use crate::scripts::{ServiceState, StatusReport};
use crate::tui::bus::UiTx;
use crate::tui::event::{CoreEvent, CoreStatus, Event};

const PERIOD: Duration = Duration::from_secs(2);
const STATUS_POLL_PERIOD: Duration = Duration::from_secs(5);
/// Confirmation window after a service command: probe rapidly without treating Unreachable as final.
const SETTLE: Duration = Duration::from_secs(3);
const SETTLE_PERIOD: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::tui) enum PollScope {
    None,
    CurrentOnFailure,
    Both,
}

#[derive(Default)]
struct MonitorSnapshot {
    status: CoreStatus,
    service_status: [Option<Result<ServiceState, ()>>; 2],
    api_unreachable: bool,
}

/// Lightweight read-only handle shared with pages to query core and service status.
#[derive(Clone, Default)]
pub(in crate::tui) struct MonitorView(Arc<RwLock<MonitorSnapshot>>);

impl MonitorView {
    pub fn status(&self) -> CoreStatus {
        self.0.read().unwrap().status.clone()
    }

    pub fn service_status(&self, core: CoreType) -> Option<Result<ServiceState, ()>> {
        self.0.read().unwrap().service_status[core.index()]
    }

    #[cfg(test)]
    pub fn api_unreachable(&self) -> bool {
        self.0.read().unwrap().api_unreachable
    }

    #[cfg(test)]
    pub fn set_status(&self, status: CoreStatus) {
        self.0.write().unwrap().status = status;
    }

    #[cfg(test)]
    pub fn set_api_unreachable(&self, unreachable: bool) {
        self.0.write().unwrap().api_unreachable = unreachable;
    }

    #[cfg(test)]
    pub fn set_service_status(
        &self,
        core: CoreType,
        status: Option<Result<ServiceState, ()>>,
    ) -> bool {
        let mut snap = self.0.write().unwrap();
        let slot = &mut snap.service_status[core.index()];
        let changed = *slot != status;
        *slot = status;
        changed
    }
}

/// Raw outcome of a background `/version` probe sent over `UiBus` to `App`.
#[derive(Clone, Debug)]
pub(in crate::tui) struct ProbeOutcome {
    result: Result<(CoreType, String), String>,
    settling: bool,
}

/// Reasons to wake the background probe task.
enum Wake {
    /// A service command ran: enter the rapid confirmation window.
    Service,
    /// Runtime configuration changed: probe immediately.
    Config,
    /// Service status changed while API was unreachable: re-evaluate immediately.
    Status,
}

/// Foreground handle for CoreMonitor, owned by App. The run task probes in the background.
pub(in crate::tui) struct CoreMonitor {
    core: CoreType,
    view: MonitorView,
    wake: UnboundedSender<Wake>,
    task: Option<JoinHandle<()>>,
    status_due: [Instant; 2],
    next_status: usize,
    last_error: Option<String>,
}

impl CoreMonitor {
    pub fn start(core: CoreType, tx: UiTx) -> Self {
        Self::start_with(core, tx, move || core_detect::probe_core(core))
    }

    pub fn start_with(
        core: CoreType,
        tx: UiTx,
        probe_fn: impl Fn() -> anyhow::Result<(CoreType, String)> + Send + Sync + 'static,
    ) -> Self {
        let (wake, woken) = unbounded_channel();
        let probe_fn: Arc<dyn Fn() -> anyhow::Result<(CoreType, String)> + Send + Sync> =
            Arc::new(probe_fn);
        let task = tokio::runtime::Handle::try_current()
            .ok()
            .map(|rt| rt.spawn(run(woken, tx, probe_fn)));
        Self {
            core,
            view: MonitorView::default(),
            wake,
            task,
            status_due: [Instant::now(); 2],
            next_status: core.index(),
            last_error: None,
        }
    }

    #[cfg(test)]
    pub fn idle(core: CoreType) -> Self {
        let (wake, _woken) = unbounded_channel();
        Self {
            core,
            view: MonitorView::default(),
            wake,
            task: None,
            status_due: [Instant::now(); 2],
            next_status: core.index(),
            last_error: None,
        }
    }

    pub fn view(&self) -> MonitorView {
        self.view.clone()
    }

    /// App forwards broadcast events here.
    pub fn on_event(&self, event: &Event) {
        if matches!(event, Event::Core(CoreEvent::ConfigChanged)) {
            let _ = self.wake.send(Wake::Config);
        }
    }

    /// Invalidate cached status after a service-mutating command and wake the probe loop.
    /// Returns `Some(CoreStatus::Unknown)` if status transitioned.
    pub fn invalidate(&mut self, core: CoreType) -> Option<CoreStatus> {
        self.status_due[core.index()] = Instant::now();
        self.last_error = None;
        let changed = {
            let mut snap = self.view.0.write().unwrap();
            snap.service_status[core.index()] = None;
            snap.api_unreachable = false;
            if snap.status != CoreStatus::Unknown {
                snap.status = CoreStatus::Unknown;
                true
            } else {
                false
            }
        };
        let _ = self.wake.send(Wake::Service);
        changed.then_some(CoreStatus::Unknown)
    }

    /// Apply a background probe result on the UI thread; returns `Some(new_status)` on transition.
    pub fn apply_probe(&mut self, outcome: ProbeOutcome) -> Option<CoreStatus> {
        let mut snap = self.view.0.write().unwrap();
        let next_status = match outcome.result {
            Ok((running, _)) if running != self.core => {
                snap.api_unreachable = false;
                self.last_error = None;
                CoreStatus::Mismatch {
                    running,
                    expected: self.core,
                }
            }
            Ok((_, version)) => {
                snap.api_unreachable = false;
                self.last_error = None;
                CoreStatus::Ready { version }
            }
            Err(reason) => {
                snap.api_unreachable = true;
                self.last_error = Some(reason.clone());
                match snap.service_status[self.core.index()] {
                    Some(Ok(ServiceState::Inactive | ServiceState::Missing)) => CoreStatus::Stopped,
                    _ => CoreStatus::Unreachable { reason },
                }
            }
        };
        // During confirmation, treat a running/unknown service with unreachable API as still starting.
        if outcome.settling && matches!(next_status, CoreStatus::Unreachable { .. }) {
            return None;
        }
        if snap.status == next_status {
            return None;
        }
        snap.status = next_status.clone();
        Some(next_status)
    }

    /// Record a `status_core` result. Returns `Some(new_status)` if `CoreStatus` immediately transitions.
    pub fn record_status(
        &mut self,
        core: CoreType,
        scope: PollScope,
        result: &anyhow::Result<StatusReport>,
    ) -> Option<CoreStatus> {
        match result {
            Ok(report) => report.log_diagnostic(core),
            Err(error) => {
                log::warn!(
                    "{core}: status_core: {}",
                    crate::command::format_error(error)
                );
            }
        }
        let mut snap = self.view.0.write().unwrap();
        if !should_keep_cache(core, scope, self.core, snap.api_unreachable) {
            return None;
        }
        let status = Some(result.as_ref().map(|report| report.state).map_err(|_| ()));
        let slot = &mut snap.service_status[core.index()];
        if *slot == status {
            return None;
        }
        *slot = status;
        if core == self.core && snap.api_unreachable {
            let next_status = match status {
                Some(Ok(ServiceState::Inactive | ServiceState::Missing)) => CoreStatus::Stopped,
                _ => CoreStatus::Unreachable {
                    reason: self
                        .last_error
                        .clone()
                        .unwrap_or_else(|| "API unreachable".to_owned()),
                },
            };
            let _ = self.wake.send(Wake::Status);
            if snap.status != next_status {
                snap.status = next_status.clone();
                return Some(next_status);
            }
        }
        None
    }

    pub fn sync_cache(&mut self, now: Instant, scope: PollScope) {
        if scope != PollScope::Both {
            self.next_status = self.core.index();
        }
        let mut snap = self.view.0.write().unwrap();
        for core in CoreType::ALL {
            if !should_keep_cache(core, scope, self.core, snap.api_unreachable) {
                snap.service_status[core.index()] = None;
                self.status_due[core.index()] = now;
            }
        }
    }

    pub fn next_due_poll(
        &mut self,
        now: Instant,
        scope: PollScope,
        has_scripts: bool,
    ) -> Option<CoreType> {
        let snap = self.view.0.read().unwrap();
        let core = (0..2)
            .map(|offset| CoreType::ALL[(self.next_status + offset) % 2])
            .find(|&core| {
                should_schedule_poll(
                    core,
                    scope,
                    self.core,
                    snap.api_unreachable,
                    &snap.service_status,
                    has_scripts,
                ) && self.status_due[core.index()] <= now
            })?;
        drop(snap);
        self.next_status = (core.index() + 1) % 2;
        self.status_due[core.index()] = now + STATUS_POLL_PERIOD;
        Some(core)
    }

    pub fn next_poll_due(&self, scope: PollScope, has_scripts: bool) -> Option<Instant> {
        let snap = self.view.0.read().unwrap();
        CoreType::ALL
            .into_iter()
            .filter(|&core| {
                should_schedule_poll(
                    core,
                    scope,
                    self.core,
                    snap.api_unreachable,
                    &snap.service_status,
                    has_scripts,
                )
            })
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

impl Drop for CoreMonitor {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// Whether cached `service_status[core]` should be retained under `scope`.
fn should_keep_cache(
    core: CoreType,
    scope: PollScope,
    current_core: CoreType,
    api_unreachable: bool,
) -> bool {
    match scope {
        PollScope::None => false,
        PollScope::CurrentOnFailure => core == current_core && api_unreachable,
        PollScope::Both => true,
    }
}

/// Whether a new `status_core` command should be scheduled for `core`.
///
/// - Never schedules when `scripts.json` is unavailable (`!has_scripts`).
/// - Under `CurrentOnFailure`, probes ONCE when `api_unreachable && service_status[current].is_none()`,
///   then stays at 0 Hz while cached until API recovers or `invalidate()` resets the cache.
/// - Under `Both` (`CoreSrvCtl` tab), polls both cores every 5s.
fn should_schedule_poll(
    core: CoreType,
    scope: PollScope,
    current_core: CoreType,
    api_unreachable: bool,
    service_status: &[Option<Result<ServiceState, ()>>; 2],
    has_scripts: bool,
) -> bool {
    if !has_scripts {
        return false;
    }
    match scope {
        PollScope::None => false,
        PollScope::CurrentOnFailure => {
            core == current_core && api_unreachable && service_status[core.index()].is_none()
        }
        PollScope::Both => true,
    }
}

async fn run(
    mut woken: UnboundedReceiver<Wake>,
    tx: UiTx,
    probe_fn: Arc<dyn Fn() -> anyhow::Result<(CoreType, String)> + Send + Sync>,
) {
    let mut settle_until: Option<Instant> = None;
    loop {
        let probe = Arc::clone(&probe_fn);
        let result = match tokio::task::spawn_blocking(move || probe()).await {
            Ok(Ok(ok)) => Ok(ok),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => break,
        };
        let settling = settle_until.is_some_and(|until| Instant::now() < until);
        tx.core_probed(ProbeOutcome { result, settling });

        let period = if settling { SETTLE_PERIOD } else { PERIOD };
        tokio::select! {
            _ = tokio::time::sleep(period) => {}
            reason = woken.recv() => match reason {
                Some(Wake::Service) => {
                    settle_until = Some(Instant::now() + SETTLE);
                }
                Some(Wake::Config | Wake::Status) => {}
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_service_status_reports_only_changes() {
        let view = MonitorView::default();
        let core = CoreType::Mihomo;
        assert!(!view.set_service_status(core, None));
        assert!(view.set_service_status(core, Some(Ok(ServiceState::Inactive))));
        assert_eq!(view.service_status(core), Some(Ok(ServiceState::Inactive)));
        assert!(!view.set_service_status(core, Some(Ok(ServiceState::Inactive))));
        assert!(view.set_service_status(core, Some(Ok(ServiceState::Active))));
        assert_eq!(view.service_status(core), Some(Ok(ServiceState::Active)));
        assert!(view.set_service_status(core, Some(Err(()))));
        assert!(!view.set_service_status(core, Some(Err(()))));
        assert!(view.set_service_status(core, None));
        assert!(!view.set_service_status(core, None));
    }

    #[test]
    fn offline_current_on_failure_polls_once_then_zero_hz_and_never_without_scripts() {
        let mut monitor = CoreMonitor::idle(CoreType::Mihomo);
        let view = monitor.view();
        let now = Instant::now();

        // No scripts -> never schedules even if API is unreachable or on CoreSrvCtl.
        view.set_api_unreachable(true);
        assert_eq!(
            monitor.next_poll_due(PollScope::CurrentOnFailure, false),
            None
        );
        assert_eq!(monitor.next_poll_due(PollScope::Both, false), None);
        assert_eq!(
            monitor.next_due_poll(now, PollScope::CurrentOnFailure, false),
            None
        );

        // With scripts and unreachable API -> probes current core ONCE.
        assert_eq!(
            monitor.next_due_poll(now, PollScope::CurrentOnFailure, true),
            Some(CoreType::Mihomo)
        );
        monitor.record_status(
            CoreType::Mihomo,
            PollScope::CurrentOnFailure,
            &Ok(StatusReport {
                state: ServiceState::Inactive,
                diagnostic: None,
            }),
        );
        // Cached -> 0 Hz (no further poll scheduled while still offline).
        assert_eq!(
            monitor.next_poll_due(PollScope::CurrentOnFailure, true),
            None
        );
        assert_eq!(
            monitor.next_due_poll(
                now + Duration::from_secs(60),
                PollScope::CurrentOnFailure,
                true
            ),
            None
        );
    }
}
