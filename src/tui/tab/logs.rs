use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::JoinHandle;
use std::time::Duration;

use ratatui::text::Line;
use ratatui::widgets::{List, ListItem};

use super::dev::*;
use crate::config::CONFIG;
use crate::tui::event::LogEntry;

fn timestamp() -> String {
    let (y, mo, dd, hh, mm, ss) = crate::utc_now_parts();
    format!("{:02}-{mo:02}-{dd:02} {hh:02}:{mm:02}:{ss:02}", y % 100)
}

pub(in crate::tui) fn default_bindings() -> DefaultBindings<Action> {
    DefaultBindings::new()
        .with_keys([
            (KeyCode::Up, Action::MoveUp),
            (KeyCode::Down, Action::MoveDown),
            (KeyCode::Char('k'), Action::MoveUp),
            (KeyCode::Char('j'), Action::MoveDown),
            (KeyCode::Char('G'), Action::GoBottom),
            (KeyCode::Char('/'), Action::Search),
            (KeyCode::Char('p'), Action::TogglePause),
            (KeyCode::Char('f'), Action::FzfFind),
            (KeyCode::Char('c'), Action::Clear),
        ])
        .with_chords(KeyCode::Char('g'), [(KeyCode::Char('g'), Action::GoTop)])
        .with_chords(
            KeyCode::Char('t'),
            [
                (KeyCode::Char('d'), Action::ToggleDebug),
                (KeyCode::Char('i'), Action::ToggleInfo),
                (KeyCode::Char('w'), Action::ToggleWarning),
                (KeyCode::Char('e'), Action::ToggleError),
            ],
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(in crate::tui) enum Action {
    MoveUp,
    MoveDown,
    GoTop,
    GoBottom,
    Search,
    TogglePause,
    FzfFind,
    Clear,
    ToggleDebug,
    ToggleInfo,
    ToggleWarning,
    ToggleError,
}

impl Document for Action {
    fn get_doc(&self) -> &'static str {
        use crate::tui::key::consts::*;
        match self {
            Self::MoveUp => MOVE_UP,
            Self::MoveDown => MOVE_DOWN,
            Self::GoTop => GO_TOP,
            Self::GoBottom => GO_BOTTOM,
            Self::Search => FILTER,
            Self::TogglePause => PAUSE,
            Self::FzfFind => "Find",
            Self::Clear => "Clear logs",
            Self::ToggleDebug => "Toggle Debug",
            Self::ToggleInfo => "Toggle Info",
            Self::ToggleWarning => "Toggle Warning",
            Self::ToggleError => "Toggle Error",
        }
    }
}

const LOG_BUFFER_SIZE: usize = 300;

struct BufferedEntry {
    id: u64,
    formatted: String,
}

struct LogBuffer {
    entries: VecDeque<BufferedEntry>,
    next_id: u64,
}

impl LogBuffer {
    fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(LOG_BUFFER_SIZE),
            next_id: 0,
        }
    }

    fn push(&mut self, entry: LogEntry) {
        if self.entries.len() == LOG_BUFFER_SIZE {
            self.entries.pop_front();
        }
        self.entries.push_back(BufferedEntry {
            id: self.next_id,
            formatted: format!("{} {} {}", entry.time, entry.level, entry.payload),
        });
        self.next_id = self.next_id.wrapping_add(1);
    }

    fn clear(&mut self) {
        // Keep IDs monotonic across clears so an open finder never jumps to a replacement log.
        self.entries.clear();
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(test)]
    fn count(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn iter_formatted(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|b| b.formatted.as_str())
    }

    fn iter_with_ids(&self) -> impl Iterator<Item = (u64, &str)> {
        self.entries.iter().map(|b| (b.id, b.formatted.as_str()))
    }
}

struct SessionHandle {
    active: Arc<AtomicBool>,
    level: String,
    worker: JoinHandle<()>,
}

pub(in crate::tui) struct Logs {
    buffer: LogBuffer,
    list: FilteredList<u64>,
    error: Option<String>,
    unsupported_error: Option<String>,
    controller: String,
    secret: Option<String>,
    connect_timeout: Duration,
    ui: Option<UiTx>,
    paused: bool,
    visible: bool,
    ready: bool,
    level: String,
    session_id: u64,
    session: Option<SessionHandle>,
}

impl Default for Logs {
    fn default() -> Self {
        Self {
            buffer: LogBuffer::new(),
            list: FilteredList::default(),
            error: None,
            unsupported_error: None,
            controller: String::new(),
            secret: None,
            connect_timeout: Duration::from_secs(5),
            ui: None,
            paused: true,
            visible: false,
            ready: false,
            level: "info".to_owned(),
            session_id: 0,
            session: None,
        }
    }
}

impl Drop for Logs {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            session.active.store(false, Ordering::Release);
            let _ = session.worker.join();
        }
    }
}

#[derive(serde::Deserialize)]
struct RawLogMessage {
    #[serde(rename = "type")]
    type_: Option<String>,
    payload: Option<String>,
}

fn parse_log_message(text: &str) -> Option<LogEntry> {
    let msg: RawLogMessage = serde_json::from_str(text).ok()?;
    Some(LogEntry {
        level: msg.type_.unwrap_or_else(|| "unknown".to_owned()),
        payload: msg.payload.unwrap_or_default(),
        time: timestamp(),
    })
}

fn read_log_messages(
    mut read: impl FnMut() -> tungstenite::Result<tungstenite::Message>,
    active: &AtomicBool,
    session_id: u64,
    ui: &UiTx,
) {
    while active.load(Ordering::Acquire) {
        match read() {
            Ok(tungstenite::Message::Text(text)) => {
                if !active.load(Ordering::Acquire) {
                    return;
                }
                if let Some(entry) = parse_log_message(&text) {
                    ui.logs(session_id, vec![entry]);
                }
            }
            Ok(tungstenite::Message::Close(_)) => return,
            Err(tungstenite::Error::Io(ref e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => {
                if active.load(Ordering::Acquire) {
                    log::warn!("WebSocket read error: {e}");
                }
                return;
            }
            _ => {}
        }
    }
}

fn build_ws_logs_request(
    controller: &str,
    secret: Option<&str>,
    level: &str,
) -> Result<(String, tungstenite::handshake::client::Request), String> {
    use tungstenite::handshake::client::{Request, generate_key};
    use tungstenite::http::header::{AUTHORIZATION, HeaderValue};

    if controller.starts_with("https://") {
        return Err(format!(
            "HTTPS external-controller '{controller}' is not supported for WebSocket logs; only plain http:// controllers are supported"
        ));
    }
    let addr = controller
        .strip_prefix("http://")
        .unwrap_or(controller)
        .trim_end_matches('/');
    if addr.is_empty() || addr.contains('/') {
        return Err(format!("Invalid WebSocket log controller '{controller}'"));
    }
    let socket_target = if addr.starts_with('[') {
        if addr.contains("]:") {
            addr.to_owned()
        } else {
            format!("{addr}:80")
        }
    } else if addr.contains(':') {
        addr.to_owned()
    } else {
        format!("{addr}:80")
    };

    let url_str = format!("ws://{addr}/logs?level={level}");
    let mut request = Request::builder()
        .method("GET")
        .uri(&url_str)
        .header("Host", addr)
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", generate_key())
        .body(())
        .map_err(|e| format!("Invalid WebSocket log URL '{url_str}': {e}"))?;
    if let Some(s) = secret.filter(|s| !s.is_empty()) {
        let value = HeaderValue::from_str(&format!("Bearer {s}"))
            .map_err(|e| format!("Invalid secret for Authorization header: {e}"))?;
        request.headers_mut().insert(AUTHORIZATION, value);
    }
    Ok((socket_target, request))
}

fn connect_ws_logs(
    socket_target: &str,
    request: tungstenite::handshake::client::Request,
    connect_timeout: Duration,
) -> Result<tungstenite::WebSocket<std::net::TcpStream>, String> {
    use std::net::{TcpStream, ToSocketAddrs};

    let addrs = socket_target
        .to_socket_addrs()
        .map_err(|e| format!("Failed to resolve '{socket_target}': {e}"))?;
    let mut last_err = None;
    let mut stream_opt = None;
    for sock_addr in addrs {
        match TcpStream::connect_timeout(&sock_addr, connect_timeout) {
            Ok(s) => {
                stream_opt = Some(s);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    let stream = stream_opt.ok_or_else(|| {
        last_err
            .map(|e| format!("TCP connect to '{socket_target}' failed: {e}"))
            .unwrap_or_else(|| format!("No socket addresses resolved for '{socket_target}'"))
    })?;
    // Short read timeout keeps pause/hide/level/shutdown transitions responsive.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_write_timeout(Some(connect_timeout));
    tungstenite::client(request, stream)
        .map(|(ws, _)| ws)
        .map_err(|e| e.to_string())
}

fn spawn_ws_session(
    controller: String,
    secret: Option<String>,
    level: String,
    connect_timeout: Duration,
    session_id: u64,
    active: Arc<AtomicBool>,
    ui: UiTx,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        while active.load(Ordering::Acquire) {
            let (socket_target, request) =
                match build_ws_logs_request(&controller, secret.as_deref(), &level) {
                    Ok(pair) => pair,
                    Err(msg) => {
                        log::error!("{msg}");
                        return;
                    }
                };
            match connect_ws_logs(&socket_target, request, connect_timeout) {
                Ok(mut ws) => {
                    read_log_messages(|| ws.read(), &active, session_id, &ui);
                    let _ = ws.close(None);
                }
                Err(e) => {
                    if active.load(Ordering::Acquire) {
                        log::warn!("WebSocket connect error: {e}");
                    }
                }
            }
            // Wait up to 2s before reconnecting, waking within 50ms when cancelled.
            for _ in 0..40 {
                if !active.load(Ordering::Acquire) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    })
}

impl Page for Logs {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "Logs";
    const TICK: Option<Duration> = None;

    fn on_event(&mut self, event: &Event, cx: &mut EventCx<'_, Self>) {
        match event {
            Event::Init => {
                self.configure(cx.ui().clone(), cx.monitor());
            }
            Event::Shown => {
                self.ui.get_or_insert_with(|| cx.ui().clone());
                self.visible = true;
                self.check_core(cx.monitor());
            }
            Event::Hidden => {
                self.visible = false;
                self.sync_worker();
            }
            Event::Core(CoreEvent::StatusChanged(_) | CoreEvent::ConfigChanged) => {
                self.check_core(cx.monitor());
            }
            _ => {}
        }
    }

    fn on_background_event(&mut self, event: &Event, monitor: &MonitorView) {
        if matches!(event, Event::Core(CoreEvent::StatusChanged(_))) {
            self.check_core(monitor);
        }
    }

    fn on_action(&mut self, action: Action, cx: &mut ActionCx<'_, Self>, state: &mut Self::State) {
        match action {
            Action::MoveUp => filter::move_list_cursor(state, self.visible_len(), CursorMove::Up),
            Action::MoveDown => {
                filter::move_list_cursor(state, self.visible_len(), CursorMove::Down)
            }
            Action::GoTop => filter::move_list_cursor(state, self.visible_len(), CursorMove::First),
            Action::GoBottom => {
                filter::move_list_cursor(state, self.visible_len(), CursorMove::Last)
            }
            Action::Search => FilteredList::prompt_search(cx, |l| &mut l.list),
            Action::TogglePause => {
                self.ui.get_or_insert_with(|| cx.ui().clone());
                self.ready = cx.monitor().status().ready().is_ok();
                self.paused = !self.paused;
                self.sync_worker();
            }
            Action::FzfFind => {
                let candidates = self.finder_candidates();
                FilteredList::prompt_fzf(cx, "Find Log", candidates, |l| &mut l.list);
            }
            Action::Clear => {
                self.buffer.clear();
                state.select(None);
            }
            Action::ToggleDebug => self.toggle_log_level("debug"),
            Action::ToggleInfo => self.toggle_log_level("info"),
            Action::ToggleWarning => self.toggle_log_level("warning"),
            Action::ToggleError => self.toggle_log_level("error"),
        }
    }

    fn render(
        &mut self,
        f: &mut Frame,
        area: Rect,
        state: &mut Self::State,
        _focused: bool,
        cx: &RenderCx<'_>,
    ) {
        let block = Footer::new()
            .filter(&self.list.filter)
            .paused(self.paused)
            .right_text(self.level.as_str())
            .apply(
                Block::bordered()
                    .border_style(Theme::get().logs.border)
                    .title(Self::TITLE),
                cx.notice_active,
            );

        if !self.error.as_deref().unwrap_or("").is_empty() && self.buffer.is_empty() {
            let widget =
                ratatui::widgets::Paragraph::new(self.error.as_deref().unwrap_or("")).block(block);
            f.render_widget(widget, area);
            return;
        }

        let visible: Vec<(u64, &str)> = self
            .buffer
            .iter_with_ids()
            .filter(|(_, line)| self.list.filter.matches(line))
            .collect();

        // Streamed arrivals may have shifted or evicted entries while the finder was open.
        if let Some(id) = self.list.jump_target.take()
            && let Some(index) = visible.iter().position(|(candidate, _)| *candidate == id)
        {
            state.select(Some(index));
        }

        filter::clamp_list_state(state, visible.len());

        let visible_lines: Vec<ListItem> = visible
            .into_iter()
            .map(|(_, line)| ListItem::new(Line::raw(line)))
            .collect();

        let list = List::new(visible_lines)
            .block(block)
            .highlight_style(Theme::get().logs.highlight);

        f.render_stateful_widget(list, area, state);
    }
}

impl Logs {
    fn can_connect(&self) -> bool {
        self.visible && !self.paused && self.ready && self.unsupported_error.is_none()
    }

    fn visible_len(&self) -> usize {
        self.buffer
            .iter_with_ids()
            .filter(|(_, line)| self.list.filter.matches(line))
            .count()
    }

    fn finder_candidates(&self) -> Vec<(String, u64)> {
        self.buffer
            .iter_with_ids()
            .filter(|&(_, line)| self.list.filter.matches(line))
            .map(|(id, line)| (line.to_owned(), id))
            .collect()
    }

    fn configure(&mut self, ui: UiTx, monitor: &MonitorView) {
        self.ui = Some(ui);
        self.controller = CONFIG.controller_for_core().to_owned();
        if self.controller.starts_with("https://") {
            let msg = format!(
                "HTTPS external-controller '{}' is not supported for WebSocket logs; only plain http:// controllers are supported",
                self.controller
            );
            log::error!("{msg}");
            self.unsupported_error = Some(msg.clone());
            self.error = Some(msg);
            return;
        }
        self.secret = CONFIG.secret_for_core().map(str::to_owned);
        self.connect_timeout = Duration::from_secs(CONFIG.http_timeout().max(1));
        self.ready = monitor.status().ready().is_ok();
        self.error = Some("Log capture is paused".to_owned());
    }

    fn stop_session(&mut self) {
        self.session_id = self.session_id.wrapping_add(1);
        if let Some(session) = self.session.take() {
            session.active.store(false, Ordering::Release);
            if session.worker.is_finished() {
                let _ = session.worker.join();
            }
        }
    }

    /// Lazily spawn a WebSocket worker only when `visible && !paused && ready`,
    /// and cancel it whenever any condition stops holding or `level` changes.
    fn sync_worker(&mut self) {
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.worker.is_finished())
            && let Some(done) = self.session.take()
        {
            let _ = done.worker.join();
        }
        if !self.can_connect() || self.controller.is_empty() {
            self.stop_session();
            return;
        }
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.level == self.level && s.active.load(Ordering::Acquire))
        {
            return;
        }
        let Some(ui) = self.ui.clone() else {
            return;
        };
        self.stop_session();
        let active = Arc::new(AtomicBool::new(true));
        let worker = spawn_ws_session(
            self.controller.clone(),
            self.secret.clone(),
            self.level.clone(),
            self.connect_timeout,
            self.session_id,
            Arc::clone(&active),
            ui,
        );
        self.session = Some(SessionHandle {
            active,
            level: self.level.clone(),
            worker,
        });
    }

    /// Append a batch of `LogEntry` items delivered via `UiMsg::Logs`, keeping `ListState`
    /// pinned to the bottom only if it was already at the bottom.
    pub fn append_logs(&mut self, session_id: u64, entries: Vec<LogEntry>, state: &mut ListState) {
        if session_id != self.session_id || !self.can_connect() || entries.is_empty() {
            return;
        }
        if entries.len() > LOG_BUFFER_SIZE {
            let skip = entries.len() - LOG_BUFFER_SIZE;
            self.push_batch(entries.into_iter().skip(skip), state);
        } else {
            self.push_batch(entries, state);
        }
    }

    fn push_batch(&mut self, entries: impl IntoIterator<Item = LogEntry>, state: &mut ListState) {
        let prev_visible = self.visible_len();
        let follow_bottom =
            prev_visible == 0 || state.selected().is_none_or(|idx| idx + 1 >= prev_visible);
        for entry in entries {
            self.buffer.push(entry);
        }
        let new_visible = self.visible_len();
        if follow_bottom || state.selected().is_some_and(|idx| idx >= new_visible) {
            state.select(new_visible.checked_sub(1));
        }
    }

    /// Keep user `paused` and subscription `level` independent of core availability.
    fn check_core(&mut self, monitor: &MonitorView) {
        if let Some(msg) = self.unsupported_error.clone() {
            self.ready = false;
            self.stop_session();
            self.error = Some(msg);
            return;
        }
        if let Err(reason) = monitor.status().ready() {
            self.ready = false;
            self.stop_session();
            self.buffer.clear();
            self.error = Some(reason);
        } else {
            self.ready = true;
            self.error = None;
            self.sync_worker();
        }
    }

    fn toggle_log_level(&mut self, level: &str) {
        if self.level != level {
            self.level = level.to_owned();
            self.sync_worker();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::event::{UiBus, UiMsg};

    fn entry(payload: &str) -> LogEntry {
        LogEntry {
            level: "info".into(),
            payload: payload.into(),
            time: "00:00:00".into(),
        }
    }

    fn set_capture(logs: &mut Logs, paused: bool, ready: bool) {
        logs.paused = paused;
        logs.ready = ready;
        logs.visible = true;
        if !logs.can_connect() {
            logs.stop_session();
        }
    }

    #[test]
    fn unavailable_core_discards_stream_messages() {
        let active = AtomicBool::new(true);
        let (ui, mut rx) = UiBus::channel();
        read_log_messages(
            || {
                active.store(false, Ordering::Release);
                Ok(tungstenite::Message::Text(
                    r#"{"type":"info","payload":"stale"}"#.into(),
                ))
            },
            &active,
            1,
            &ui,
        );
        assert!(rx.try_recv().is_none());
    }

    #[test]
    fn unavailable_core_clears_buffered_and_stale_logs_without_changing_pause_or_subscription() {
        let monitor = MonitorView::default();
        assert!(monitor.status().ready().is_err());
        let mut logs = Logs::default();
        let mut state = ListState::default();
        set_capture(&mut logs, false, true);
        logs.toggle_log_level("debug");
        let stale_session = logs.session_id;
        logs.append_logs(stale_session, vec![entry("buffered")], &mut state);
        assert_eq!(logs.buffer.count(), 1);

        logs.check_core(&monitor);
        // Late UiMsg::Logs from previous session must be ignored.
        logs.append_logs(stale_session, vec![entry("late")], &mut state);

        assert!(logs.buffer.is_empty());
        assert!(!logs.paused);
        assert!(!logs.ready);
        assert!(!logs.can_connect());
        assert!(logs.error.is_some());
        assert_eq!(logs.level, "debug");
    }

    #[test]
    fn hidden_and_background_status_updates_disconnect_without_mutating_pause_and_init_spawns_no_thread()
     {
        crate::test_support::block_on(async {
            let monitor = MonitorView::default();
            monitor.set_status(CoreStatus::Ready {
                version: "1.0".into(),
            });
            let mut host = Host::<Logs>::default_with(UiTx::noop(), monitor.clone());
            let (tx, _rx) = UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx,
                client,
            );

            // Init while paused/hidden spawns zero background worker threads.
            assert!(host.page().session.is_none());

            host.deliver(&Event::Shown);
            assert!(host.page().session.is_none());
            host.handle_action(Action::TogglePause, &mut commands);
            assert!(!host.page().paused);
            assert!(host.page().can_connect());

            // Switching away disables streaming via `visible = false`, preserving user `paused`.
            host.deliver(&Event::Hidden);
            assert!(!host.page().paused);
            assert!(!host.page().can_connect());
            assert!(host.page().session.is_none());

            // Core going offline while hidden updates `ready = false` via background delivery.
            monitor.set_status(CoreStatus::Stopped);
            host.deliver_background(&Event::Core(CoreEvent::StatusChanged(CoreStatus::Stopped)));
            assert!(!host.page().paused);
            assert!(!host.page().ready);
        });
    }

    #[test]
    fn subscription_level_survives_tab_and_core_config_events() {
        crate::test_support::block_on(async {
            let mut host = Host::<Logs>::default_with(UiTx::noop(), MonitorView::default());
            let (tx, _rx) = UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx,
                client,
            );
            assert_eq!(host.page().level, "info");
            host.handle_action(Action::ToggleDebug, &mut commands);
            for event in [
                Event::Hidden,
                Event::Shown,
                Event::Core(CoreEvent::ConfigChanged),
            ] {
                host.deliver(&event);
                assert_eq!(host.page().level, "debug");
            }

            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 10)).unwrap();
            terminal
                .draw(|frame| host.render(frame, frame.area(), true, false))
                .unwrap();
            let footer = crate::tui::buffer_row(&terminal, 9);
            assert!(footer.ends_with("─  PAUSED  debug ┘"), "footer: {footer:?}");
            assert!(!footer.contains("silent"));
            let col = |needle: &str| footer[..footer.find(needle).unwrap()].chars().count() as u16;
            assert!(
                !terminal.backend().buffer()[(col("debug"), 9)]
                    .modifier
                    .contains(ratatui::style::Modifier::REVERSED)
            );
            assert!(
                terminal.backend().buffer()[(col(" PAUSED "), 9)]
                    .modifier
                    .contains(ratatui::style::Modifier::REVERSED)
            );
        });
    }

    #[test]
    fn footer_separates_filter_and_paused_badges_from_plain_level() {
        use ratatui::style::Modifier;

        let mut logs = Logs::default();
        logs.list.filter.set("tun");
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut state = ListState::default();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|frame| logs.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        let buf = terminal.backend().buffer();
        let bottom = crate::tui::buffer_row(&terminal, 9);
        assert!(
            bottom.ends_with("─  / tun   PAUSED  info ┘"),
            "bottom: {bottom:?}"
        );
        let col = |needle: &str| bottom[..bottom.find(needle).unwrap()].chars().count() as u16;
        assert!(
            buf[(col(" / tun "), 9)]
                .modifier
                .contains(Modifier::REVERSED)
        );
        assert!(
            buf[(col(" PAUSED "), 9)]
                .modifier
                .contains(Modifier::REVERSED)
        );
        assert!(!buf[(col("info"), 9)].modifier.contains(Modifier::REVERSED));

        logs.list.filter.clear();
        set_capture(&mut logs, false, true);
        terminal
            .draw(|frame| logs.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        let buf = terminal.backend().buffer();
        let bottom = crate::tui::buffer_row(&terminal, 9);
        assert!(bottom.ends_with("─ info ┘"), "bottom: {bottom:?}");
        let info_x = bottom[..bottom.find("info").unwrap()].chars().count() as u16;
        assert!(!buf[(info_x, 9)].modifier.contains(Modifier::REVERSED));
    }

    #[test]
    fn stream_state_changes_are_detected_on_messages_and_timeouts() {
        use tungstenite::{Error, Message};
        for response in [
            Ok(Message::Text(r#"{"type":"info","payload":"busy"}"#.into())),
            Ok(Message::Ping(Vec::new().into())),
            Err(Error::Io(std::io::ErrorKind::TimedOut.into())),
            Err(Error::Io(std::io::ErrorKind::WouldBlock.into())),
        ] {
            let active = AtomicBool::new(true);
            let (ui, mut rx) = UiBus::channel();
            let mut response = Some(response);
            let mut reads = 0;
            read_log_messages(
                || {
                    reads += 1;
                    assert_eq!(reads, 1);
                    active.store(false, Ordering::Release);
                    response.take().unwrap()
                },
                &active,
                1,
                &ui,
            );
            assert_eq!(reads, 1);
            assert!(rx.try_recv().is_none());
        }
    }

    #[test]
    fn lazy_session_never_dials_until_visible_unpaused_and_ready_and_exits_on_drop() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();

        let (ui, mut rx) = UiBus::channel();
        let mut logs = Logs::default();
        logs.controller = format!("http://{addr}");
        logs.connect_timeout = Duration::from_secs(1);
        logs.ui = Some(ui);

        // Paused + hidden + offline: zero threads spawned, zero dials.
        logs.sync_worker();
        assert!(logs.session.is_none());
        assert!(listener.accept().is_err());

        // Visible + unpaused while still offline: still zero threads spawned!
        logs.visible = true;
        logs.paused = false;
        logs.sync_worker();
        assert!(logs.session.is_none());
        assert!(listener.accept().is_err());

        // Once core becomes ready while visible & unpaused, session worker starts and dials.
        let server_listener = listener;
        let server = std::thread::spawn(move || {
            server_listener.set_nonblocking(false).unwrap();
            let (stream, _) = server_listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            ws.send(tungstenite::Message::Text(
                r#"{"type":"info","payload":"hello-lazy"}"#.into(),
            ))
            .unwrap();
            let _ = ws.close(None);
        });

        logs.ready = true;
        logs.sync_worker();
        assert!(logs.session.is_some());

        server.join().unwrap();
        let msg = crate::test_support::block_on(async {
            tokio::time::timeout(Duration::from_secs(1), rx.recv())
                .await
                .unwrap()
                .unwrap()
        });
        let UiMsg::Logs {
            session_id,
            entries,
        } = msg
        else {
            panic!("expected UiMsg::Logs");
        };
        let mut state = ListState::default();
        logs.append_logs(session_id, entries, &mut state);
        assert_eq!(logs.buffer.count(), 1);
        assert!(
            logs.buffer
                .iter_formatted()
                .next()
                .unwrap()
                .ends_with("hello-lazy")
        );

        drop(logs);
    }

    #[test]
    fn paused_and_stale_session_messages_are_discarded_without_replay() {
        let mut logs = Logs::default();
        let mut state = ListState::default();

        logs.append_logs(0, vec![entry("initially paused")], &mut state);
        assert!(logs.buffer.is_empty());

        set_capture(&mut logs, false, true);
        let active_sid = logs.session_id;
        logs.append_logs(active_sid, vec![entry("before pause")], &mut state);
        assert_eq!(logs.buffer.count(), 1);

        set_capture(&mut logs, true, true);
        logs.append_logs(active_sid, vec![entry("during pause")], &mut state);
        assert_eq!(logs.buffer.count(), 1);

        set_capture(&mut logs, false, true);
        // Stale message from old session ID is still rejected after resume!
        logs.append_logs(active_sid, vec![entry("stale session")], &mut state);
        assert_eq!(logs.buffer.count(), 1);

        let new_sid = logs.session_id;
        logs.append_logs(new_sid, vec![entry("after resume")], &mut state);
        assert_eq!(logs.buffer.count(), 2);
    }

    fn draw(logs: &mut Logs, state: &mut ListState) {
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|frame| logs.render(frame, frame.area(), state, true, &cx))
            .unwrap();
    }

    #[test]
    fn filtered_navigation_uses_visible_count_and_clear_preserves_filter() {
        let mut logs = Logs::default();
        let mut state = ListState::default();
        for i in 0..100 {
            let payload = if i == 10 || i == 90 {
                format!("NEEDLE-{i}")
            } else {
                format!("noise-{i}")
            };
            logs.buffer.push(entry(&payload));
        }
        logs.list.filter.set("needle");
        draw(&mut logs, &mut state);
        assert_eq!(state.selected(), Some(0));

        let len = logs.visible_len();
        assert_eq!(len, 2);
        filter::move_list_cursor(&mut state, len, CursorMove::Last);
        assert_eq!(state.selected(), Some(1));
        filter::move_list_cursor(&mut state, len, CursorMove::Up);
        assert_eq!(state.selected(), Some(0));

        let (tx, _rx) = UiBus::channel();
        let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
        let mut commands = crate::tui::commands::Commands::new_for_test(
            crate::scripts::ScriptConfig::test_config(),
            tx.clone(),
            client,
        );
        let mut host = Host::new(logs, tx, MonitorView::default());
        host.handle_action(Action::Clear, &mut commands);
        assert!(host.page().buffer.is_empty());
        assert_eq!(host.page().list.filter.raw(), "needle");
    }

    #[test]
    fn finder_preserves_capture_state_and_tracks_duplicate_logs_through_overflow() {
        let mut logs = Logs::default();
        let mut state = ListState::default();
        for _ in 0..LOG_BUFFER_SIZE {
            logs.buffer.push(LogEntry {
                level: "info".into(),
                payload: "same message".into(),
                time: "same time".into(),
            });
        }
        let (_, ids): (Vec<_>, Vec<_>) = logs.finder_candidates().into_iter().unzip();
        logs.list.jump_target = Some(ids[20]);
        for _ in 0..10 {
            logs.buffer.push(LogEntry {
                level: "info".into(),
                payload: "same message".into(),
                time: "same time".into(),
            });
        }
        draw(&mut logs, &mut state);
        assert_eq!(state.selected(), Some(10));
        assert_eq!(logs.buffer.iter_with_ids().nth(10).unwrap().0, ids[20]);

        // An evicted target must not redirect the cursor to a replacement row.
        logs.list.jump_target = Some(ids[0]);
        draw(&mut logs, &mut state);
        assert_eq!(state.selected(), Some(10));
    }

    #[test]
    fn finder_target_does_not_survive_clear_and_refill() {
        let mut logs = Logs::default();
        let mut state = ListState::default();
        set_capture(&mut logs, false, true);
        let sid = logs.session_id;
        logs.append_logs(
            sid,
            vec![entry("old first"), entry("old second")],
            &mut state,
        );
        let (_, ids): (Vec<_>, Vec<_>) = logs.finder_candidates().into_iter().unzip();
        logs.list.jump_target = Some(ids[1]);
        logs.buffer.clear();
        logs.append_logs(
            sid,
            vec![entry("new first"), entry("new second")],
            &mut state,
        );
        state.select(Some(0));
        draw(&mut logs, &mut state);
        assert_eq!(state.selected(), Some(0));
        assert!(
            logs.buffer
                .iter_with_ids()
                .all(|(id, _)| !ids.contains(&id))
        );
    }

    #[test]
    fn filtered_finder_scopes_logs_and_preserves_filter_on_jump() {
        let mut logs = Logs::default();
        let mut state = ListState::default();
        for payload in ["noise 0", "TUN alpha", "noise 1", "tun beta", "noise 2"] {
            logs.buffer.push(entry(payload));
        }
        logs.list.filter.set("tun");

        let (names, ids): (Vec<_>, Vec<_>) = logs.finder_candidates().into_iter().unzip();
        assert_eq!(names.len(), 2);
        assert!(names[0].ends_with("TUN alpha"));
        assert!(names[1].ends_with("tun beta"));

        logs.list.jump_target = Some(ids[1]);
        draw(&mut logs, &mut state);
        assert_eq!(logs.list.filter.raw(), "tun");
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn append_logs_caps_buffer_to_latest_entries() {
        let mut logs = Logs::default();
        let mut state = ListState::default();
        set_capture(&mut logs, false, true);
        let sid = logs.session_id;
        let batch: Vec<LogEntry> = (0..(LOG_BUFFER_SIZE + 25))
            .map(|i| entry(&format!("m{i}")))
            .collect();
        logs.append_logs(sid, batch, &mut state);
        assert_eq!(logs.buffer.count(), LOG_BUFFER_SIZE);
        assert!(
            logs.buffer
                .iter_formatted()
                .next()
                .unwrap()
                .ends_with("m25")
        );
        assert!(
            logs.buffer
                .iter_formatted()
                .last()
                .unwrap()
                .ends_with(&format!("m{}", LOG_BUFFER_SIZE + 24))
        );
    }

    #[test]
    #[allow(clippy::result_large_err)]
    fn ws_request_rejects_https_and_handshakes_over_tcp_with_bearer_header() {
        let err = build_ws_logs_request("https://127.0.0.1:9090", None, "info").unwrap_err();
        assert!(err.contains("plain http://"));

        let (target, req) = build_ws_logs_request(
            "http://127.0.0.1:9090/",
            Some("sec&ret=1?#/token"),
            "warning",
        )
        .unwrap();
        assert_eq!(target, "127.0.0.1:9090");
        assert_eq!(
            req.uri().to_string(),
            "ws://127.0.0.1:9090/logs?level=warning"
        );
        assert_eq!(req.headers()["Host"], "127.0.0.1:9090");
        assert_eq!(
            req.headers()
                .get(tungstenite::http::header::AUTHORIZATION)
                .unwrap()
                .to_str()
                .unwrap(),
            "Bearer sec&ret=1?#/token"
        );

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept_hdr(
                stream,
                |req: &tungstenite::handshake::server::Request, resp| {
                    assert_eq!(
                        req.uri().path_and_query().unwrap().as_str(),
                        "/logs?level=debug"
                    );
                    assert_eq!(
                        req.headers()[tungstenite::http::header::AUTHORIZATION],
                        "Bearer top-secret"
                    );
                    Ok(resp)
                },
            )
            .unwrap();
            ws.send(tungstenite::Message::Text(
                r#"{"type":"debug","payload":"ok"}"#.into(),
            ))
            .unwrap();
            let _ = ws.close(None);
        });

        let (sock_target, client_req) =
            build_ws_logs_request(&format!("http://{addr}"), Some("top-secret"), "debug").unwrap();
        let mut client_ws =
            connect_ws_logs(&sock_target, client_req, Duration::from_secs(2)).unwrap();
        let msg = client_ws.read().unwrap();
        assert_eq!(
            msg,
            tungstenite::Message::Text(r#"{"type":"debug","payload":"ok"}"#.into())
        );
        server.join().unwrap();
    }
}
