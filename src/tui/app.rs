mod actions;
mod hub;

use hub::Hub;

use super::*;
#[cfg(test)]
pub(in crate::tui) use actions::TabTarget;
pub(in crate::tui) use actions::{AppAction, km};
use popup::{Confirm, PopUp};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use tab::TuiTab;
use widget::help::HelpPanel;

// 50fps
const TICK_RATE: std::time::Duration = std::time::Duration::from_millis(20);
const NOTICE_DURATION: std::time::Duration = std::time::Duration::from_secs(4);
pub(super) static FULL_RENDER: tokio::sync::Notify = tokio::sync::Notify::const_new();
pub(super) static SPINNER_FRAME: AtomicU8 = AtomicU8::new(0);
pub(crate) static QUIT: AtomicBool = AtomicBool::new(false);

pub struct App {
    hub: Hub,
    commands: commands::Commands,
    pending_apply: Option<crate::config::database::Profile>,
    status_due: [std::time::Instant; 2],
    next_status: usize,
    notice: Option<(String, std::time::Instant)>,
    popup: PopUp,
    help: HelpPanel,
    input: key::Matcher<'static>,
    switched_core: Option<crate::config::CoreType>,
}

impl App {
    fn new() -> Self {
        let scripts = std::sync::Arc::new(
            crate::scripts::config::load(&crate::config::config_dir_path())
                .map_err(|error| format!("{error:#}")),
        );
        if let Err(error) = scripts.as_ref() {
            log::warn!("{error}");
        }
        Self {
            hub: Hub::new(std::sync::Arc::clone(&scripts)),
            commands: commands::Commands::new(scripts),
            pending_apply: None,
            status_due: [std::time::Instant::now(); 2],
            next_status: crate::config::CONFIG.core_type().index(),
            notice: None,
            popup: PopUp::default(),
            help: HelpPanel::default(),
            input: key::Matcher::new(key::keymaps()),
            switched_core: None,
        }
    }
    #[tokio::main]
    pub async fn serve() -> anyhow::Result<()> {
        let mut inbox = event::Inbox::open();
        let mut app = Self::new();
        app.hub.start();
        let cancel = app.commands.cancellation();
        let mut signals = signals::Signals::start(cancel.clone())?;
        let mut coordinator = term::Coordinator::register()?;
        let mut events = input::InputReader::start();
        let mut invt = tokio::time::interval(TICK_RATE);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(std::io::stdout()))?;

        let result = async {
            while !QUIT.load(Ordering::Relaxed) && !crate::command::shutdown_requested() {
                app.sync();
                terminal.draw(|f| app.render(f))?;

                let ev = {
                    // this tick here ensures that fps is stable
                    let mut tick = Box::pin(invt.tick());
                    let ev = tokio::select! {
                        ev = events.next_event() => match ev {
                            Some(ev) => ev?,
                            None => anyhow::bail!("Terminal input reader stopped"),
                        },
                        _ = &mut tick => continue,
                        Some(event) = inbox.recv() => { app.on_event(event); continue; },
                        Some(request) = coordinator.next() => {
                            coordinator.handoff(request, &mut events, &cancel).await?;
                            terminal.clear()?;
                            continue;
                        },
                        // if we switch between screens
                        _ = FULL_RENDER.notified() => {
                            terminal.clear()?;
                            continue
                        },
                    };
                    tick.await;
                    ev
                };

                use crossterm::event::Event;
                match ev {
                    Event::Key(key_event) if key_event.kind.is_press() => {
                        #[cfg(debug_assertions)]
                        the_egg(key_event.code);
                        let key = key_event.into();
                        app.handle_key_event(&key);
                    }
                    Event::Resize(..) => terminal.autoresize()?,
                    _ => (),
                }
            }

            Ok::<(), anyhow::Error>(())
        }
        .await;
        events.begin_shutdown();
        app.commands.begin_shutdown();
        coordinator.close();
        while !app.commands.is_drained() {
            if let Some(event) = app.commands.poll() {
                app.commands.acknowledge(event.task());
            }
            tokio::time::sleep(TICK_RATE).await;
        }
        if events.has_worker() {
            std::future::poll_fn(|cx| events.poll_finished(cx)).await;
        }
        signals.shutdown().await;
        log::trace!("App Exit");
        result
    }

    /// Popups capture text input; all page/global shortcuts share one compiled map.
    /// Help can start a global-only chord, which retains its candidates until completion.
    fn handle_key_event(&mut self, kv: &Key) {
        log::debug!("K: {kv:?}");
        // This final notice owns every key, including Tab, Esc and Ctrl-C.
        if self.switched_core.is_some() {
            QUIT.store(true, Ordering::Relaxed);
            return;
        }
        if kv.code == crossterm::event::KeyCode::Char('c')
            && kv
                .modifiers
                .contains(crossterm::event::KeyModifiers::CONTROL)
        {
            self.commands.cancel();
            return;
        }
        if self.popup.check() {
            self.input.cancel();
            self.popup.handle_key_event(kv);
            return;
        }
        let scope = self.hub.shown().input_scope();
        let map_scope = if self.help.is_active() {
            self.input.cancel();
            if !self.input.starts_chord(key::Scope::App, kv) {
                self.help.handle_key_event(kv);
                return;
            }
            self.help.dismiss();
            key::Scope::App
        } else {
            scope
        };
        if let key::Match::Execute(action) = self.input.feed(kv, scope, map_scope) {
            match action {
                key::Action::App(action) => self.handle_action(action),
                action => self.hub.shown().handle_action(action, &mut self.commands),
            }
        }
    }
    fn render(&mut self, f: &mut ratatui::Frame) {
        use ratatui::prelude::{Constraint, Layout};

        let chunks = Layout::default()
            .constraints([Constraint::Length(3), Constraint::Fill(1)])
            .split(f.area());

        let scope = self.hub.shown().input_scope();
        let maps = key::keymaps();
        let hints = self.input.hints(scope);
        let shown = self.hub.shown_index() as u8;
        render_tabbar(tab_titles(self.hub.titles()), shown, f, chunks[0]);

        self.hub.shown().render(f, chunks[1]);

        if let Some((message, until)) = &self.notice
            && *until > std::time::Instant::now()
        {
            let area = f.area();
            let notice =
                ratatui::layout::Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1);
            f.render_widget(ratatui::widgets::Clear, notice);
            f.render_widget(
                ratatui::widgets::Paragraph::new(message.as_str())
                    .style(theme::Theme::get().popup.text),
                notice,
            );
        }

        if let Some(hints) = hints {
            widget::which::render(f, &hints);
        }
        if self.help.is_active() {
            self.help.render(f, self.hub.shown().title(), maps, scope);
        }

        if self.popup.check() {
            self.popup.render(f);
        }
        if let Some(core) = self.switched_core {
            render_core_switched(core, f);
        }
    }

    fn switch_tab(&mut self, new_index: u8) {
        if new_index as usize == self.hub.shown_index() {
            return;
        }
        self.input.cancel();
        self.hub.show(new_index as usize);
    }

    fn on_event(&mut self, event: event::Event) {
        if self.switched_core.is_some() {
            return;
        }
        if let event::Event::File(event::FileEvent::ActiveProfileUpdated(profile)) = event {
            if self.commands.is_busy() {
                self.pending_apply = Some(profile);
            } else if let Err(error) = self.commands.apply_profile(profile, false) {
                Confirm::err(format!("Apply failed: {error:#}"));
            }
            return;
        }
        self.hub.dispatch(&event);
    }

    fn handle_action(&mut self, action: AppAction) {
        match action {
            AppAction::Tab(target) => self.switch_tab(target as u8),
            AppAction::TabNext | AppAction::TabPrev => {
                let count = self.hub.len();
                let offset = if action == AppAction::TabPrev {
                    count - 1
                } else {
                    1
                };
                self.switch_tab(((self.hub.shown_index() + offset) % count) as u8);
            }
            AppAction::Quit => {
                QUIT.store(true, Ordering::Relaxed);
            }
            AppAction::Help => self.help.toggle(),
            AppAction::Global(action) => {
                if let Err(error) = action.execute(&mut self.commands) {
                    Confirm::err(format!("{error:#}"));
                }
            }
        }
    }

    fn is_srvctl_shown(&self) -> bool {
        self.hub.shown_index() == actions::TabTarget::CoreSrvCtl as usize
    }

    fn should_poll_status(&self, core: crate::config::CoreType) -> bool {
        self.is_srvctl_shown()
            || (core == crate::config::CONFIG.core_type() && monitor::is_api_unreachable())
    }

    fn invalidate_service_status(&mut self, core: crate::config::CoreType) {
        self.status_due[core.index()] = std::time::Instant::now();
        monitor::set_service_status(core, None);
        monitor::clear_api_unreachable();
        event::emit(event::CoreEvent::ServiceCommandDone);
    }

    fn show_notice(&mut self, message: impl Into<String>) {
        self.notice = Some((message.into(), std::time::Instant::now() + NOTICE_DURATION));
    }

    fn finish_script_action(
        &mut self,
        target: &commands::ScriptTarget,
        result: &anyhow::Result<crate::scripts::ActionResult>,
    ) -> anyhow::Result<()> {
        if target.changes_service {
            self.invalidate_service_status(target.core);
        }
        if let Some(message) = commands::present(target, result)? {
            self.show_notice(message);
        }
        Ok(())
    }

    fn profile_applied(
        &mut self,
        core: crate::config::CoreType,
        saved: bool,
        result: &anyhow::Result<crate::functions::service::CoreReloadOutcome>,
    ) {
        if saved {
            event::emit(event::FileEvent::ProfilesChanged);
        }
        match result {
            Ok(crate::functions::service::CoreReloadOutcome::Saved) => {
                self.show_notice(format!("Profile saved ({core} service is not running)"));
            }
            Ok(crate::functions::service::CoreReloadOutcome::ReloadedApi) => {
                event::emit(event::CoreEvent::ConfigChanged);
            }
            Ok(crate::functions::service::CoreReloadOutcome::ReloadedScript(action_result)) => {
                self.invalidate_service_status(core);
                let target = commands::ScriptTarget {
                    core,
                    id: crate::scripts::id::RELOAD_CORE.into(),
                    path: None,
                    copy: false,
                    changes_service: true,
                };
                match commands::present_action(&target, action_result) {
                    Ok(_) => event::emit(event::CoreEvent::ConfigChanged),
                    Err(error) => Confirm::err(format!(
                        "Config saved, but {} reload_core failed: {error:#}",
                        core.id()
                    )),
                }
            }
            Err(error) => Confirm::err(commands::error_text(error)),
        }
    }

    fn sync(&mut self) {
        if self.switched_core.is_some() {
            return;
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, until)| *until <= std::time::Instant::now())
        {
            self.notice = None;
        }
        SPINNER_FRAME.fetch_add(1, Ordering::Relaxed);
        while let Some(event) = self.commands.poll() {
            use commands::CommandEvent;
            match &event {
                CommandEvent::CoreSwitched {
                    src, dst, result, ..
                } => self.core_switch_done(*src, *dst, result),
                CommandEvent::ProfileApplied {
                    core,
                    saved,
                    result,
                    ..
                } => self.profile_applied(*core, *saved, result),
                CommandEvent::Script { target, result, .. } => {
                    if let Err(error) = self.finish_script_action(target, result) {
                        Confirm::err(format!("{error:#}"));
                    }
                }
                CommandEvent::Checked { name, result, .. } => match result {
                    Ok(()) => {
                        Confirm::title("Check Passed".into())
                            .with_prompt(name.clone())
                            .build_and_send();
                    }
                    Err(error) => Confirm::err(commands::error_text(error)),
                },
                CommandEvent::Failed { error, .. } => Confirm::err(error.clone()),
                CommandEvent::Status { core, result, .. } => {
                    match result {
                        Ok(report) => {
                            if let Some(diagnostic) = &report.diagnostic {
                                log::warn!("{core}: status_core: {diagnostic}");
                            }
                        }
                        Err(error) => {
                            log::warn!("{core}: status_core: {}", commands::error_text(error));
                        }
                    }
                    if self.should_poll_status(*core) {
                        let status =
                            Some(result.as_ref().map(|report| report.state).map_err(|_| ()));
                        if monitor::set_service_status(*core, status)
                            && *core == crate::config::CONFIG.core_type()
                            && monitor::is_api_unreachable()
                        {
                            self.hub.notify_service_status();
                        }
                    }
                }
            }
            self.commands.acknowledge(event.task());
        }
        if self.switched_core.is_some() {
            return;
        }
        let now = std::time::Instant::now();
        if !self.is_srvctl_shown() {
            self.next_status = crate::config::CONFIG.core_type().index();
        }
        for core in crate::config::CoreType::ALL {
            if !self.should_poll_status(core) {
                monitor::set_service_status(core, None);
                self.status_due[core.index()] = now;
            }
        }
        if !self.commands.is_busy() {
            if let Some(profile) = self.pending_apply.take() {
                if let Err(error) = self.commands.apply_profile(profile, false) {
                    Confirm::err(format!("Apply failed: {error:#}"));
                }
            } else if let Some(core) = (0..2)
                .map(|offset| crate::config::CoreType::ALL[(self.next_status + offset) % 2])
                .find(|core| self.should_poll_status(*core) && self.status_due[core.index()] <= now)
            {
                self.next_status = (core.index() + 1) % 2;
                self.status_due[core.index()] = now + std::time::Duration::from_secs(5);
                if let Err(error) = self
                    .commands
                    .submit(core, crate::scripts::ActionRequest::Status)
                {
                    log::warn!("{error:#}");
                }
            }
        }
        self.popup.sync();
        if self.popup.check() {
            self.input.cancel();
        }
        self.hub.sync();
    }

    fn core_switch_done(
        &mut self,
        src: crate::config::CoreType,
        dst: crate::config::CoreType,
        result: &anyhow::Result<()>,
    ) {
        self.invalidate_service_status(src);
        match result {
            Ok(()) => {
                self.switched_core = Some(dst);
                self.input.cancel();
                self.commands.begin_shutdown();
            }
            Err(error) => Confirm::err(format!(
                "Failed to switch core to {dst}: {}",
                commands::error_text(error)
            )),
        }
    }
}

fn render_core_switched(core: crate::config::CoreType, f: &mut ratatui::Frame) {
    use ratatui::{
        layout::{Constraint, Layout},
        widgets::{Block, Clear, Paragraph, Wrap},
    };
    let [_, row, _] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(7),
        Constraint::Fill(1),
    ])
    .areas(f.area());
    let [_, area, _] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(54),
        Constraint::Fill(1),
    ])
    .areas(row);
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(format!(
            "Switched to {core}.\n\nPress any key to exit clashtui.\nOpen clashtui again to use {core}."
        ))
        .centered()
        .wrap(Wrap { trim: false })
        .block(Block::bordered().title("Core Switched")
            .border_style(theme::Theme::get().popup.border)),
        area,
    );
}

fn tab_titles(titles: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    titles
        .into_iter()
        .enumerate()
        .map(|(index, title)| format!("{} {title}", index + 1))
        .collect()
}

/// each item should represent for one tab
fn render_tabbar(
    titles: impl IntoIterator<Item = String>,
    selected: u8,
    f: &mut ratatui::Frame,
    area: ratatui::layout::Rect,
) {
    use crate::tui::theme::Theme;
    use ratatui::style::Styled;
    use ratatui::widgets::{Block, Tabs};

    let theme = Theme::get();
    let block = Block::bordered().title(" Clashtui ");
    let titles = titles
        .into_iter()
        .map(|title| title.set_style(theme.tabbar.text));
    let widget = Tabs::new(titles)
        .block(block)
        .highlight_style(theme.tabbar.highlight)
        .select(Some(selected as usize));
    f.render_widget(widget, area);
}

/// Ha! Magic Code!
#[cfg(debug_assertions)]
fn the_egg(key: crossterm::event::KeyCode) {
    use crossterm::event::KeyCode;
    static INSTANCE: std::sync::Mutex<u8> = std::sync::Mutex::new(0);
    let mut current = INSTANCE.lock().unwrap();
    match *current {
        0 | 1 if matches!(key, KeyCode::Up) => (),
        2 | 3 if matches!(key, KeyCode::Down) => (),
        4 | 6 if matches!(key, KeyCode::Left) => (),
        5 | 7 if matches!(key, KeyCode::Right) => (),
        8 | 10 if matches!(key, KeyCode::Char('b') | KeyCode::Char('B')) => (),
        9 | 11 if matches!(key, KeyCode::Char('a') | KeyCode::Char('A')) => (),
        _ => {
            *current = 0;
            return;
        }
    }
    *current += 1;
    if *current == 12 {
        log::debug!("You've found the egg!")
    }
}

#[cfg(test)]
mod tests;
