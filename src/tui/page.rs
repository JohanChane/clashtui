//! Page runtime. Host owns the page, widget state, task sets, and Tick schedule.

mod split;

use std::future::Future;
use std::time::{Duration, Instant};

use ratatui::prelude::{Frame, Rect};

pub(in crate::tui) use split::{Side, Split};

use crate::tui::bus::UiTx;
use crate::tui::event::Event;
use crate::tui::monitor::{MonitorView, PollScope};

pub(in crate::tui) type CallBack<P> = Box<dyn FnOnce(&mut P) + Send>;
pub(in crate::tui) type FutureSet<P> = tokio::task::JoinSet<CallBack<P>>;

/// Read-only context passed into [`Page::render`].
pub(in crate::tui) struct RenderCx<'a> {
    pub monitor: &'a MonitorView,
    pub notice_active: bool,
}

/// A page with its own Action, key scope, and event handling.
pub(in crate::tui) trait Page: Sized + 'static {
    type Action: Copy;
    /// Widget state used for rendering, such as ListState or TableState.
    type State: Default;
    const TITLE: &'static str;
    /// Tick interval while visible. None disables periodic refreshes.
    const TICK: Option<Duration> = None;

    fn poll_scope(&self) -> PollScope {
        PollScope::CurrentOnFailure
    }

    fn tick_enabled(&self, _monitor: &MonitorView) -> bool {
        true
    }
    fn is_animating(&self) -> bool {
        false
    }

    fn on_event(&mut self, _event: &Event, _cx: &mut EventCx<'_, Self>) {}
    /// Delivered while the page is hidden for critical background status updates.
    fn on_background_event(&mut self, _event: &Event, _monitor: &MonitorView) {}
    fn on_action(
        &mut self,
        action: Self::Action,
        cx: &mut ActionCx<'_, Self>,
        state: &mut Self::State,
    );
    /// Single-page tabs always pass focused = true.
    fn render(
        &mut self,
        f: &mut Frame,
        area: Rect,
        state: &mut Self::State,
        focused: bool,
        cx: &RenderCx<'_>,
    );
}

/// Event-handler context: provides UI messaging, monitor view, and async task spawning,
/// without access to external command execution.
pub(in crate::tui) struct EventCx<'a, P> {
    tasks: &'a mut FutureSet<P>,
    ui: &'a UiTx,
    monitor: &'a MonitorView,
}

impl<P: 'static> EventCx<'_, P> {
    pub fn ui(&self) -> &UiTx {
        self.ui
    }
    pub fn monitor(&self) -> &MonitorView {
        self.monitor
    }
    pub fn spawn(&mut self, task: impl Future<Output = CallBack<P>> + Send + 'static) {
        self.tasks.spawn(task);
    }
}

/// Action-handler context: extends [`EventCx`] with access to external [`Commands`].
pub(in crate::tui) struct ActionCx<'a, P> {
    tasks: &'a mut FutureSet<P>,
    commands: &'a mut crate::tui::commands::Commands,
    ui: &'a UiTx,
    monitor: &'a MonitorView,
}

impl<P: 'static> ActionCx<'_, P> {
    pub fn commands(&mut self) -> &mut crate::tui::commands::Commands {
        self.commands
    }
    pub fn ui(&self) -> &UiTx {
        self.ui
    }
    pub fn monitor(&self) -> &MonitorView {
        self.monitor
    }
    pub fn spawn(&mut self, task: impl Future<Output = CallBack<P>> + Send + 'static) {
        self.tasks.spawn(task);
    }
    /// Borrow this context as an [`EventCx`] when invoking shared refresh helpers from an action.
    pub fn as_event(&mut self) -> EventCx<'_, P> {
        EventCx {
            tasks: self.tasks,
            ui: self.ui,
            monitor: self.monitor,
        }
    }
}

/// Shared spawning capability implemented by [`EventCx`] and [`ActionCx`].
pub(in crate::tui) trait TaskSpawner<P: 'static> {
    fn spawn_task(&mut self, task: impl Future<Output = CallBack<P>> + Send + 'static);
}

impl<P: 'static> TaskSpawner<P> for EventCx<'_, P> {
    fn spawn_task(&mut self, task: impl Future<Output = CallBack<P>> + Send + 'static) {
        self.spawn(task);
    }
}

impl<P: 'static> TaskSpawner<P> for ActionCx<'_, P> {
    fn spawn_task(&mut self, task: impl Future<Output = CallBack<P>> + Send + 'static) {
        self.spawn(task);
    }
}

/// Preserve the suffix syntax: `async { .. }.spawn_at(cx)`
pub(in crate::tui) trait FutureSetExt<P: 'static>:
    Future<Output = CallBack<P>> + Send + Sized + 'static
{
    fn spawn_at(self, cx: &mut impl TaskSpawner<P>) {
        cx.spawn_task(self);
    }
}

impl<F, P> FutureSetExt<P> for F
where
    F: Future<Output = CallBack<P>> + Send + 'static,
    P: 'static,
{
}

/// Wrap a closure to [`CallBack`], used to wrap the return function of a future.
pub(in crate::tui) fn wrapper<P>(f: impl FnOnce(&mut P) + 'static + Send) -> CallBack<P> {
    Box::new(f)
}

pub(in crate::tui) fn do_nothing<P>() -> CallBack<P> {
    wrapper(|_| ())
}

/// Page runtime.
pub(in crate::tui) struct Host<P: Page> {
    page: P,
    state: P::State,
    ui: UiTx,
    monitor: MonitorView,
    /// Tasks spawned by on_event. The next Tick waits for all of them to finish.
    event_tasks: FutureSet<P>,
    /// Tasks spawned by on_action (popups, latency tests, etc.). They do not affect Tick.
    action_tasks: FutureSet<P>,
    shown: bool,
    next_tick: Option<Instant>,
}

impl<P: Page> Host<P> {
    pub fn new(page: P, ui: UiTx, monitor: MonitorView) -> Self {
        Self {
            page,
            state: P::State::default(),
            ui,
            monitor,
            event_tasks: FutureSet::new(),
            action_tasks: FutureSet::new(),
            shown: false,
            next_tick: None,
        }
    }

    pub fn default_with(ui: UiTx, monitor: MonitorView) -> Self
    where
        P: Default,
    {
        Self::new(P::default(), ui, monitor)
    }

    pub fn poll_scope(&self) -> PollScope {
        self.page.poll_scope()
    }

    /// Deliver a lifecycle or broadcast event.
    pub fn deliver(&mut self, event: &Event) {
        if let Event::Shown | Event::Hidden = event {
            self.shown = *event == Event::Shown;
            self.next_tick = None;
        }
        if !self.shown && matches!(event, Event::Core(_) | Event::File(_)) {
            return;
        }
        let mut cx = EventCx {
            tasks: &mut self.event_tasks,
            ui: &self.ui,
            monitor: &self.monitor,
        };
        self.page.on_event(event, &mut cx);
    }

    /// Deliver a background notification when the host is hidden.
    pub fn deliver_background(&mut self, event: &Event) {
        if !self.shown {
            self.page.on_background_event(event, &self.monitor);
        }
    }

    pub fn handle_action(
        &mut self,
        action: P::Action,
        commands: &mut crate::tui::commands::Commands,
    ) {
        let mut cx = ActionCx {
            tasks: &mut self.action_tasks,
            commands,
            ui: &self.ui,
            monitor: &self.monitor,
        };
        self.page.on_action(action, &mut cx, &mut self.state);
    }

    pub fn render(&mut self, f: &mut Frame, area: Rect, focused: bool, notice_active: bool) {
        let cx = RenderCx {
            monitor: &self.monitor,
            notice_active,
        };
        self.page.render(f, area, &mut self.state, focused, &cx);
    }

    /// Called each frame: apply completed task callbacks, then check whether Tick is due.
    pub fn sync(&mut self, now: Instant) {
        for tasks in [&mut self.event_tasks, &mut self.action_tasks] {
            while let Some(done) = tasks.try_join_next() {
                // As before, only cancellation or panic causes a task error.
                done.unwrap()(&mut self.page);
            }
        }
        self.poll_tick(now);
    }

    /// Fixed delay: while visible, wait TICK after all on_event tasks finish before delivering Tick.
    /// Use two task sets instead of tagging tasks: Tick only checks whether event_tasks is empty.
    fn poll_tick(&mut self, now: Instant) {
        let Some(period) = P::TICK else { return };
        if !self.shown || !self.page.tick_enabled(&self.monitor) || !self.event_tasks.is_empty() {
            self.next_tick = None;
            return;
        }
        match self.next_tick {
            None => self.next_tick = Some(now + period),
            Some(due) if now >= due => {
                self.next_tick = None;
                self.deliver(&Event::Tick);
                if self.shown
                    && self.page.tick_enabled(&self.monitor)
                    && self.event_tasks.is_empty()
                {
                    self.next_tick = Some(now + period);
                }
            }
            Some(_) => {}
        }
    }

    pub fn next_tick(&self) -> Option<Instant> {
        self.next_tick
    }

    pub fn is_animating(&self) -> bool {
        self.shown && self.page.is_animating()
    }

    pub fn poll_tasks(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        for tasks in [&mut self.event_tasks, &mut self.action_tasks] {
            if let std::task::Poll::Ready(Some(done)) = tasks.poll_join_next(cx) {
                done.unwrap()(&mut self.page);
                return std::task::Poll::Ready(());
            }
        }
        std::task::Poll::Pending
    }

    #[cfg(test)]
    pub fn page(&self) -> &P {
        &self.page
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Probe {
        ticks: usize,
        broadcasts: usize,
        completed: bool,
    }

    impl Page for Probe {
        type Action = ();
        type State = ();
        const TITLE: &'static str = "Probe";
        const TICK: Option<Duration> = Some(Duration::from_secs(1));

        fn on_event(&mut self, event: &Event, _: &mut EventCx<'_, Self>) {
            match event {
                Event::Tick => self.ticks += 1,
                Event::Core(_) | Event::File(_) => self.broadcasts += 1,
                _ => {}
            }
        }

        fn on_action(&mut self, _: (), _: &mut ActionCx<'_, Self>, _: &mut ()) {}

        fn render(&mut self, _: &mut Frame, _: Rect, _: &mut (), _: bool, _: &RenderCx<'_>) {}
    }

    #[test]
    fn ticks_only_while_shown() {
        crate::test_support::block_on(async {
            let t0 = Instant::now();
            let mut host = Host::<Probe>::default_with(UiTx::noop(), MonitorView::default());
            host.sync(t0 + Duration::from_secs(5));
            assert_eq!(host.page().ticks, 0);

            host.deliver(&Event::Shown);
            host.sync(t0);
            host.sync(t0 + Duration::from_secs(1));
            assert_eq!(host.page().ticks, 1);

            host.deliver(&Event::Hidden);
            host.sync(t0 + Duration::from_secs(9));
            assert_eq!(host.page().ticks, 1);
        });
    }

    #[test]
    fn hidden_pages_ignore_broadcasts_and_ticks() {
        crate::test_support::block_on(async {
            use crate::tui::event::{CoreEvent, FileEvent};

            let now = Instant::now();
            let mut host = Host::<Probe>::default_with(UiTx::noop(), MonitorView::default());
            host.deliver(&Event::Shown);
            host.deliver(&Event::Core(CoreEvent::ConnectionsClosed));
            assert_eq!(host.page().broadcasts, 1);

            host.sync(now);
            host.deliver(&Event::Hidden);
            host.deliver(&Event::Core(CoreEvent::ConnectionsClosed));
            host.deliver(&Event::File(FileEvent::ProfilesChanged));
            host.sync(now + Duration::from_secs(10));

            assert_eq!(host.page().broadcasts, 1);
            assert_eq!(host.page().ticks, 0);
        });
    }

    #[test]
    fn event_tasks_delay_ticks_but_action_tasks_do_not() {
        crate::test_support::block_on(async {
            let now = Instant::now();
            let mut host = Host::<Probe>::default_with(UiTx::noop(), MonitorView::default());
            host.deliver(&Event::Shown);
            host.sync(now);

            let (finish, wait) = tokio::sync::oneshot::channel::<()>();
            host.event_tasks.spawn(async move {
                wait.await.unwrap();
                wrapper(|page: &mut Probe| page.completed = true)
            });
            host.action_tasks.spawn(std::future::pending());
            let completed_at = now + Duration::from_secs(10);
            host.sync(completed_at);
            assert_eq!(host.page().ticks, 0);

            finish.send(()).unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                while !host.page().completed {
                    tokio::task::yield_now().await;
                    host.sync(completed_at);
                }
            })
            .await
            .unwrap();
            assert_eq!(host.page().ticks, 0);
            host.sync(completed_at + Duration::from_millis(999));
            assert_eq!(host.page().ticks, 0);
            host.sync(completed_at + Duration::from_secs(1));
            assert_eq!(host.page().ticks, 1);
            assert!(!host.action_tasks.is_empty());
        });
    }
}
