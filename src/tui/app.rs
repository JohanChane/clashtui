mod actions;

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
pub(in crate::tui) use actions::{Action, AppAction, load_keymaps};
#[cfg(test)]
pub(in crate::tui) use actions::{default_keymaps, keymaps_from_config};
use event::{
    CommandEvent, CoreEvent, Event, FileEvent, LeaseRequest, ProbeOutcome, ScriptTarget,
    SignalEvent, UiBus, UiMsg, UiTx,
};
use popup::{Confirm, PopUp};
use tab::Tab;
use widget::help::HelpPanel;

const ANIMATION_RATE: Duration = Duration::from_millis(100);
const NOTICE_DURATION: Duration = Duration::from_secs(4);
const MAX_INPUT_BATCH: usize = 128;
const LOGS_TAB_INDEX: usize = 4;

enum MsgOutcome {
    Unchanged,
    Changed,
    #[cfg(unix)]
    FullRedraw,
    #[cfg(unix)]
    Suspend,
    Lease(LeaseRequest),
}

pub(in crate::tui) struct App<'a> {
    tx: UiTx,
    tabs: [Tab; 7],
    shown: usize,
    monitor: monitor::CoreMonitor,
    commands: commands::Commands,
    notice: Option<(String, Instant)>,
    last_spinner_step: Instant,
    popup: PopUp,
    help: HelpPanel,
    input: key::Matcher<'a, Action>,
    keymaps: &'a key::Keymaps<Action>,
    switched_to: Option<crate::config::CoreType>,
    quit: bool,
}

impl<'a> App<'a> {
    fn new(
        core: crate::config::CoreType,
        scripts: Arc<crate::scripts::ScriptConfig>,
        monitor: monitor::CoreMonitor,
        commands: commands::Commands,
        tx: UiTx,
        keymaps: &'a key::Keymaps<Action>,
    ) -> Self {
        let view = monitor.view();
        Self {
            tabs: Tab::all(core, scripts, tx.clone(), view),
            shown: 0,
            monitor,
            commands,
            tx,
            notice: None,
            last_spinner_step: Instant::now(),
            popup: PopUp::default(),
            help: HelpPanel::default(),
            input: key::Matcher::new(keymaps),
            keymaps,
            switched_to: None,
            quit: false,
        }
    }

    pub fn serve(
        scripts: Arc<crate::scripts::ScriptConfig>,
        keymaps: &'a key::Keymaps<Action>,
    ) -> anyhow::Result<()> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        let res = rt.block_on(Self::serve_async(scripts, keymaps));
        rt.shutdown_background();
        res
    }

    async fn serve_async(
        scripts: Arc<crate::scripts::ScriptConfig>,
        keymaps: &'a key::Keymaps<Action>,
    ) -> anyhow::Result<()> {
        let (tx, mut rx) = UiBus::channel();
        let (mut coordinator, term_client) = term::Coordinator::new(tx.clone());
        let cancel = term::CancelToken::new();
        let signals = signals::Signals::start(
            cancel.clone(),
            tx.clone(),
            #[cfg(unix)]
            coordinator.external_flag(),
        )?;
        let mut session = match term::TerminalSession::enter() {
            Ok(session) => session,
            Err(err)
                if term::is_startup_terminal_disconnected(&err)
                    || crate::command::shutdown_requested() =>
            {
                signals.finish_for_exit();
                return Ok(());
            }
            Err(err) => return Err(err),
        };

        let core = crate::config::CONFIG.current_core();
        let sections = [
            crate::config::CONFIG.cfg_file.mihomo.clone(),
            crate::config::CONFIG.cfg_file.singbox.clone(),
        ];
        let monitor = monitor::CoreMonitor::start(core, tx.clone());
        let commands = commands::Commands::new(
            Arc::clone(&scripts),
            sections,
            tx.clone(),
            term_client,
            cancel.clone(),
        );
        let mut app = Self::new(core, scripts, monitor, commands, tx, keymaps);
        app.start_tabs();

        let mut events = input::InputReader::start();
        let loop_res = match term::SyncTerminal::new() {
            Ok(mut terminal) => {
                let res = Self::run_event_loop(
                    &mut app,
                    &mut rx,
                    &mut coordinator,
                    &cancel,
                    &mut events,
                    &mut terminal,
                )
                .await;
                drop(terminal);
                res
            }
            Err(err)
                if term::is_io_terminal_disconnected(&err)
                    || crate::command::shutdown_requested() =>
            {
                Ok(true)
            }
            Err(err) => Err(err.into()),
        };

        events.begin_shutdown();
        coordinator.close();
        app.commands.shutdown(&mut rx).await;
        rx.close();
        events.shutdown();
        signals.finish_for_exit();
        let restore_res = session.restore();
        log::trace!("App Exit");

        let terminal_disconnected = loop_res?;
        if let Err(err) = restore_res
            && !terminal_disconnected
            && !term::is_terminal_disconnected(&err)
            && !crate::command::shutdown_requested()
        {
            return Err(err);
        }
        if !terminal_disconnected && let Some(dst) = app.switched_to {
            let _ = outln!("Switched to {dst}. Open clashtui again to use {dst}.");
        }
        Ok(())
    }

    /// Run the main TUI event loop; returns `Ok(true)` when exiting due to terminal disconnect.
    async fn run_event_loop<S: term::FrameSink>(
        app: &mut Self,
        rx: &mut event::UiRx,
        coordinator: &mut term::Coordinator,
        cancel: &term::CancelToken,
        events: &mut input::InputReader,
        terminal: &mut term::SyncTerminal<S>,
    ) -> anyhow::Result<bool> {
        match Self::drive_event_loop(app, rx, coordinator, cancel, events, terminal).await {
            Ok(()) => Ok(false),
            Err(err)
                if term::is_terminal_disconnected(&err) || crate::command::shutdown_requested() =>
            {
                log::info!("Terminal disconnected, exiting TUI: {err:#}");
                Ok(true)
            }
            Err(err) => Err(err),
        }
    }

    async fn drive_event_loop<S: term::FrameSink>(
        app: &mut Self,
        rx: &mut event::UiRx,
        coordinator: &mut term::Coordinator,
        cancel: &term::CancelToken,
        events: &mut input::InputReader,
        terminal: &mut term::SyncTerminal<S>,
    ) -> anyhow::Result<()> {
        let mut dirty = true;
        while !app.quit && !crate::command::shutdown_requested() {
            if dirty {
                app.sync();
                terminal.draw(|f| app.render(f))?;
                dirty = false;
            }

            enum LoopWake {
                Input(Option<std::io::Result<crossterm::event::Event>>),
                Msg(UiMsg),
                Tick,
            }

            let next_wake = app.next_wakeup(Instant::now());
            let wake = {
                use std::future::Future;
                use std::task::Poll;

                let mut ev_fut = std::pin::pin!(events.next_event());
                let mut msg_fut = std::pin::pin!(rx.recv());
                let mut sleep_fut = std::pin::pin!(async move {
                    match next_wake {
                        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
                        None => std::future::pending().await,
                    }
                });
                std::future::poll_fn(|cx| {
                    if let Poll::Ready(ev) = ev_fut.as_mut().poll(cx) {
                        return Poll::Ready(LoopWake::Input(ev));
                    }
                    if let Poll::Ready(Some(msg)) = msg_fut.as_mut().poll(cx) {
                        return Poll::Ready(LoopWake::Msg(msg));
                    }
                    if sleep_fut.as_mut().poll(cx).is_ready() || app.poll_tasks(cx).is_ready() {
                        return Poll::Ready(LoopWake::Tick);
                    }
                    Poll::Pending
                })
                .await
            };

            match wake {
                LoopWake::Input(ev) => match ev {
                    Some(ev) => {
                        let mut current = ev?;
                        let mut resized = false;
                        for _ in 0..MAX_INPUT_BATCH {
                            let keep_draining =
                                app.handle_terminal_event(current, &mut resized, &mut dirty);
                            if !keep_draining || app.quit || crate::command::shutdown_requested() {
                                break;
                            }
                            match events.try_next_event() {
                                Some(next) => current = next?,
                                None => break,
                            }
                        }
                        if resized && !app.quit && !crate::command::shutdown_requested() {
                            terminal.autoresize()?;
                        }
                    }
                    None => {
                        let err = events.take_terminal_error().unwrap_or_else(|| {
                            std::io::Error::new(
                                std::io::ErrorKind::UnexpectedEof,
                                "Terminal input reader stopped",
                            )
                        });
                        return Err(err.into());
                    }
                },
                LoopWake::Msg(msg) => {
                    let mut batch_dirty = false;
                    #[cfg(unix)]
                    let mut full_redraw = false;
                    #[cfg(unix)]
                    let mut suspend_req = false;
                    let mut lease_req = None;
                    let mut next_msg = Some(msg);
                    while let Some(current) = next_msg {
                        match app.handle_ui_msg(current) {
                            MsgOutcome::Unchanged => {}
                            MsgOutcome::Changed => batch_dirty = true,
                            #[cfg(unix)]
                            MsgOutcome::FullRedraw => {
                                full_redraw = true;
                                batch_dirty = true;
                            }
                            #[cfg(unix)]
                            MsgOutcome::Suspend => {
                                suspend_req = true;
                                batch_dirty = true;
                                break;
                            }
                            MsgOutcome::Lease(request) => {
                                lease_req = Some(request);
                                batch_dirty = true;
                                break;
                            }
                        }
                        next_msg = rx.try_recv();
                    }
                    if app.quit || crate::command::shutdown_requested() {
                        if let Some(request) = lease_req {
                            request.cancel();
                        }
                        break;
                    }
                    let mut reset_terminal = false;
                    if let Some(request) = lease_req {
                        coordinator.handoff(request, events, cancel).await?;
                        reset_terminal = true;
                    } else {
                        #[cfg(unix)]
                        if suspend_req {
                            if let Err(error) = coordinator.suspend(events).await {
                                if term::is_terminal_disconnected(&error)
                                    || crate::command::shutdown_requested()
                                {
                                    return Err(error);
                                }
                                log::warn!("Could not suspend terminal: {error:#}");
                            }
                            reset_terminal = true;
                        } else if full_redraw {
                            reset_terminal = true;
                        }
                    }
                    if reset_terminal {
                        terminal.autoresize()?;
                        terminal.clear()?;
                    }
                    if batch_dirty || reset_terminal {
                        dirty = true;
                    }
                }
                LoopWake::Tick => {
                    dirty = true;
                }
            }
        }

        Ok(())
    }

    fn start_tabs(&mut self) {
        for tab in &mut self.tabs {
            tab.deliver(&Event::Init);
        }
        self.tabs[self.shown].deliver(&Event::Shown);
    }

    fn dispatch_event(&mut self, event: &Event) {
        debug_assert!(matches!(event, Event::Core(_) | Event::File(_)));
        self.tabs[self.shown].deliver(event);
    }

    fn poll_tasks(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        for tab in &mut self.tabs {
            if tab.poll_tasks(cx).is_ready() {
                return std::task::Poll::Ready(());
            }
        }
        std::task::Poll::Pending
    }

    /// Handle one `UiMsg` inside a drained batch.
    fn handle_ui_msg(&mut self, msg: UiMsg) -> MsgOutcome {
        let changed = match msg {
            UiMsg::Broadcast(event) => {
                self.on_event(event);
                true
            }
            UiMsg::Popup(wrapped) => {
                self.popup.push(wrapped);
                self.input.cancel();
                true
            }
            UiMsg::Notice(message) => {
                self.show_notice(message);
                true
            }
            UiMsg::CommandDone(event) => self.on_command_done(event),
            UiMsg::CoreProbed(outcome) => self.on_core_probed(outcome),
            UiMsg::TerminalLease(request) => return MsgOutcome::Lease(request),
            UiMsg::Signal(sig) => match sig {
                #[cfg(unix)]
                SignalEvent::Suspend => return MsgOutcome::Suspend,
                #[cfg(unix)]
                SignalEvent::Continue => return MsgOutcome::FullRedraw,
                SignalEvent::Shutdown => {
                    self.quit = true;
                    true
                }
            },
            UiMsg::Logs {
                session_id,
                entries,
            } => self.tabs[LOGS_TAB_INDEX].append_logs(session_id, entries),
        };
        if changed {
            MsgOutcome::Changed
        } else {
            MsgOutcome::Unchanged
        }
    }

    fn on_core_probed(&mut self, outcome: ProbeOutcome) -> bool {
        let applied = self.monitor.apply_probe(outcome);
        if let Some(status) = applied.status_changed {
            self.on_event(Event::Core(CoreEvent::StatusChanged(status)));
            return true;
        }
        if applied.became_unreachable {
            self.schedule_due_poll(Instant::now());
        }
        false
    }

    fn on_command_done(&mut self, event: CommandEvent) -> bool {
        let Some(event) = self.commands.finish(event) else {
            return false;
        };
        let mut changed = true;
        match event {
            CommandEvent::CoreSwitched { src, dst, result } => {
                self.core_switch_done(src, dst, &result);
            }
            CommandEvent::ProfileApplied {
                core,
                saved,
                result,
            } => self.profile_applied(core, saved, result),
            CommandEvent::Script { target, result } => {
                if let Err(error) = self.finish_script_action(&target, result) {
                    Confirm::err(&self.tx, crate::command::format_error(&error));
                }
            }
            CommandEvent::Checked { name, result } => match result {
                Ok(()) => {
                    Confirm::title("Check Passed".into())
                        .with_prompt(name)
                        .send(&self.tx);
                }
                Err(error) => Confirm::err(&self.tx, crate::command::format_error(&error)),
            },
            CommandEvent::Failed { error } => Confirm::err(&self.tx, error),
            CommandEvent::Status { core, result } => {
                let recorded = self.monitor.record_status(core, self.poll_scope(), &result);
                if let Some(status) = recorded.status_changed {
                    self.on_event(Event::Core(CoreEvent::StatusChanged(status)));
                } else {
                    changed = recorded.service_changed;
                }
            }
        }
        self.commands.start_pending();
        if !changed {
            self.schedule_due_poll(Instant::now());
        }
        changed
    }

    fn handle_terminal_event(
        &mut self,
        ev: crossterm::event::Event,
        resized: &mut bool,
        dirty: &mut bool,
    ) -> bool {
        use crossterm::event::Event;
        let popup_depth = self.popup.len();
        match ev {
            Event::Key(key_event) if key_event.kind.is_press() => {
                let key = key_event.into();
                self.handle_key_event(&key);
                *dirty = true;
                self.keep_draining_popup(popup_depth)
            }
            Event::Paste(text) => {
                if self.handle_paste(&text) {
                    *dirty = true;
                }
                self.keep_draining_popup(popup_depth)
            }
            Event::Resize(..) => {
                *resized = true;
                *dirty = true;
                true
            }
            _ => true,
        }
    }

    fn keep_draining_popup(&self, initial_popup_depth: usize) -> bool {
        !self.quit && initial_popup_depth > 0 && self.popup.len() == initial_popup_depth
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        if self.popup.check() {
            self.input.cancel();
            self.popup.handle_paste(text);
            return true;
        }
        false
    }

    /// Popups capture text input; all page/global shortcuts share one compiled map.
    fn handle_key_event(&mut self, kv: &Key) {
        log::debug!("K: {kv:?}");
        if kv.is_ctrl_c() && self.commands.cancel_user_command() {
            self.input.cancel();
            return;
        }
        if self.popup.check() {
            self.input.cancel();
            self.popup.handle_key_event(kv);
            return;
        }
        if self.help.is_active() {
            self.input.cancel();
            self.help.handle_key_event(kv);
            return;
        }
        let scope = self.tabs[self.shown].input_scope();
        if let key::Match::Execute(action) = self.input.feed(kv, scope) {
            match action {
                Action::App(action) => self.handle_action(action),
                action => self.tabs[self.shown].handle_action(action, &mut self.commands),
            }
        }
    }

    fn render(&mut self, f: &mut ratatui::Frame) {
        use ratatui::prelude::{Constraint, Layout};

        let chunks = Layout::default()
            .constraints([Constraint::Length(3), Constraint::Fill(1)])
            .split(f.area());

        let scope = self.tabs[self.shown].input_scope();
        let maps = self.keymaps;
        let hints = self.input.hints(scope);
        render_tabbar(
            tab_titles(self.tabs.iter().map(Tab::title)),
            self.shown,
            f,
            chunks[0],
        );

        let now = Instant::now();
        let active_notice = self
            .notice
            .as_ref()
            .filter(|(message, until)| *until > now && !message.trim().is_empty())
            .map(|(message, _)| message.as_str());

        self.tabs[self.shown].render(f, chunks[1], active_notice.is_some());

        if let Some(message) = active_notice {
            widget::footer::render_notice(f, chunks[1], message);
        }
        if let Some(hints) = hints {
            widget::which::render(f, &hints);
        }
        if self.help.is_active() {
            self.help
                .render(f, self.tabs[self.shown].title(), maps, scope);
        }
        if self.popup.check() {
            self.popup.render(f);
        }
    }

    fn switch_tab(&mut self, new_index: usize) {
        if new_index == self.shown {
            return;
        }
        self.input.cancel();
        self.tabs[self.shown].deliver(&Event::Hidden);
        self.shown = new_index;
        self.tabs[self.shown].deliver(&Event::Shown);
    }

    fn on_event(&mut self, event: Event) {
        if let Event::File(FileEvent::ActiveProfileUpdated(profile)) = event {
            if let Err(error) = self.commands.apply_profile_background(profile) {
                Confirm::err(&self.tx, format!("Apply failed: {error:#}"));
            }
            return;
        }
        self.monitor.on_event(&event);
        self.dispatch_event(&event);
    }

    fn handle_action(&mut self, action: AppAction) {
        if let Some(target) = action.tab_index() {
            self.switch_tab(target);
            return;
        }
        match action {
            AppAction::TabNext | AppAction::TabPrev => {
                let count = self.tabs.len();
                let offset = if action == AppAction::TabPrev {
                    count - 1
                } else {
                    1
                };
                self.switch_tab((self.shown + offset) % count);
            }
            AppAction::Quit => self.quit = true,
            AppAction::Suspend => {
                #[cfg(unix)]
                self.tx.signal(SignalEvent::Suspend);
                #[cfg(windows)]
                self.show_notice("Suspend is not supported on Windows");
                #[cfg(not(any(unix, windows)))]
                self.show_notice("Suspend is not supported on this platform");
            }
            AppAction::Help => self.help.toggle(),
            AppAction::OpenClashtuiCoreDir
            | AppAction::OpenCoreConfigDir
            | AppAction::RestartCoreService
            | AppAction::CloseAllConnections => {
                if let Err(error) = action.execute_global(&mut self.commands, &self.tx) {
                    Confirm::err(&self.tx, format!("{error:#}"));
                }
            }
            _ => unreachable!(),
        }
    }

    fn poll_scope(&self) -> monitor::PollScope {
        self.tabs[self.shown].poll_scope()
    }

    fn show_notice(&mut self, message: impl Into<String>) {
        self.notice = Some((message.into(), Instant::now() + NOTICE_DURATION));
    }

    fn invalidate_monitor(&mut self, core: crate::config::CoreType) {
        if let Some(status) = self.monitor.invalidate(core) {
            self.on_event(Event::Core(CoreEvent::StatusChanged(status)));
        }
    }

    fn finish_script_action(
        &mut self,
        target: &ScriptTarget,
        result: anyhow::Result<crate::scripts::ActionResult>,
    ) -> anyhow::Result<()> {
        if target.changes_service {
            self.invalidate_monitor(target.core);
        }
        if let Some(message) = commands::present(&self.tx, target, result)? {
            self.show_notice(message);
        }
        Ok(())
    }

    fn profile_applied(
        &mut self,
        core: crate::config::CoreType,
        saved: bool,
        result: anyhow::Result<crate::service::CoreReloadOutcome>,
    ) {
        if saved {
            self.tx.emit(FileEvent::ProfilesChanged);
        }
        match result {
            Ok(crate::service::CoreReloadOutcome::Saved) => {
                self.show_notice(format!("Profile saved ({core} service is not running)"));
            }
            Ok(crate::service::CoreReloadOutcome::ReloadedApi) => {
                self.tx.emit(CoreEvent::ConfigChanged);
            }
            Ok(crate::service::CoreReloadOutcome::ReloadedScript(action_result)) => {
                self.invalidate_monitor(core);
                let target = ScriptTarget {
                    core,
                    id: crate::scripts::id::RELOAD_CORE.into(),
                    path: None,
                    copy: false,
                    changes_service: true,
                };
                match commands::present(&self.tx, &target, Ok(action_result)) {
                    Ok(_) => self.tx.emit(CoreEvent::ConfigChanged),
                    Err(error) => Confirm::err(
                        &self.tx,
                        format!(
                            "Config saved, but {core} reload_core failed: {}",
                            crate::command::format_error(&error)
                        ),
                    ),
                }
            }
            Err(error) => Confirm::err(&self.tx, crate::command::format_error(&error)),
        }
    }

    fn next_wakeup(&self, now: Instant) -> Option<Instant> {
        let anim = self.tabs[self.shown].is_animating().then(|| {
            (self.last_spinner_step + ANIMATION_RATE).max(now + Duration::from_millis(16))
        });
        let notice = self.notice.as_ref().map(|(_, until)| *until);
        let tick = self.tabs[self.shown].next_tick();
        let poll = (!self.commands.is_busy())
            .then(|| self.monitor.next_poll_due(self.poll_scope()))
            .flatten();
        [anim, notice, tick, poll].into_iter().flatten().min()
    }

    fn schedule_due_poll(&mut self, now: Instant) {
        let poll_scope = self.poll_scope();
        self.monitor.sync_cache(now, poll_scope);
        if !self.commands.is_busy()
            && let Some(core) = self.monitor.next_due_poll(now, poll_scope)
            && let Err(error) = self
                .commands
                .submit(core, crate::scripts::ActionRequest::Status)
        {
            log::warn!("{error:#}");
        }
    }

    fn sync(&mut self) {
        let now = Instant::now();
        if self.notice.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.notice = None;
        }
        self.schedule_due_poll(now);
        for tab in &mut self.tabs {
            tab.sync(now);
        }
        if self.tabs[self.shown].is_animating()
            && now.duration_since(self.last_spinner_step) >= ANIMATION_RATE
        {
            self.last_spinner_step = now;
        }
        if self.popup.check() {
            self.input.cancel();
        }
    }

    fn core_switch_done(
        &mut self,
        src: crate::config::CoreType,
        dst: crate::config::CoreType,
        result: &anyhow::Result<()>,
    ) {
        self.invalidate_monitor(src);
        match result {
            Ok(()) => {
                self.switched_to = Some(dst);
                self.quit = true;
                self.input.cancel();
                self.commands.begin_shutdown();
            }
            Err(error) => Confirm::err(
                &self.tx,
                format!(
                    "Failed to switch core to {dst}: {}",
                    crate::command::format_error(error)
                ),
            ),
        }
    }
}

fn tab_titles(titles: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    titles
        .into_iter()
        .enumerate()
        .map(|(index, title)| format!("{} {title}", index + 1))
        .collect()
}

fn render_tabbar(
    titles: impl IntoIterator<Item = String>,
    selected: usize,
    f: &mut ratatui::Frame,
    area: ratatui::layout::Rect,
) {
    use crate::tui::theme::Theme;
    use ratatui::style::Styled;
    use ratatui::widgets::{Block, Tabs};

    let theme = Theme::get();
    let block = Block::bordered()
        .title(" Clashtui ")
        .border_style(theme.border);
    let titles = titles.into_iter().map(|title| title.set_style(theme.muted));
    let widget = Tabs::new(titles)
        .block(block)
        .style(theme.text)
        .divider(ratatui::text::Span::styled(
            ratatui::symbols::line::VERTICAL,
            theme.muted,
        ))
        .highlight_style(theme.accent)
        .select(Some(selected));
    f.render_widget(widget, area);
}

#[cfg(test)]
mod keymap_tests;
#[cfg(test)]
mod tests;
