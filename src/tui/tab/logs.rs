use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::JoinHandle;
use std::time::Duration;

use ratatui::text::{Line, Span};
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
    time_len: usize,
    level_len: usize,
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
            time_len: entry.time.len(),
            level_len: entry.level.len(),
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

    fn iter_entries(&self) -> impl Iterator<Item = &BufferedEntry> {
        self.entries.iter()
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
        self.stop_session();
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
    let rest = match controller.strip_prefix("http://") {
        Some(rest) => rest,
        None if !controller.contains("://") => controller,
        None => return Err(format!("Invalid WebSocket log controller '{controller}'")),
    }
    .trim_end_matches('/');
    let (addr, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if addr.is_empty() || addr.contains(['?', '#']) || base_path.contains(['?', '#']) {
        return Err(format!("Invalid WebSocket log controller '{controller}'"));
    }
    let socket_target = if let Some(after_bracket) = addr.strip_prefix('[') {
        let Some((host_inside, suffix)) = after_bracket.split_once(']') else {
            return Err(format!("Invalid WebSocket log controller '{controller}'"));
        };
        if host_inside.is_empty() {
            return Err(format!("Invalid WebSocket log controller '{controller}'"));
        }
        if suffix.is_empty() {
            format!("{addr}:80")
        } else if suffix.starts_with(':') && suffix.len() > 1 {
            addr.to_owned()
        } else {
            return Err(format!("Invalid WebSocket log controller '{controller}'"));
        }
    } else if addr.contains(':') {
        addr.to_owned()
    } else {
        format!("{addr}:80")
    };

    let url_str = format!("ws://{addr}{base_path}/logs?level={level}");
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
    let _ = stream.set_read_timeout(Some(connect_timeout));
    let _ = stream.set_write_timeout(Some(connect_timeout));
    let (mut ws, _) = tungstenite::client(request, stream).map_err(|e| e.to_string())?;
    // Short post-handshake read timeout keeps pause/hide/level/shutdown transitions responsive.
    let _ = ws
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(250)));
    Ok(ws)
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
            Event::Core(CoreEvent::ConfigChanged) => {
                if let Some(cfg) = crate::config::try_config() {
                    let ui = self.ui.clone().unwrap_or_else(|| cx.ui().clone());
                    self.configure_with(
                        ui,
                        cx.monitor(),
                        cfg.controller_for_core(),
                        cfg.secret_for_core(),
                        Duration::from_secs(cfg.http_timeout().max(1)),
                    );
                }
                self.check_core(cx.monitor());
            }
            Event::Core(CoreEvent::StatusChanged(_)) => {
                self.check_core(cx.monitor());
            }
            _ => {}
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
        let theme = Theme::get();
        let block = Footer::new()
            .filter(&self.list.filter)
            .paused(self.paused)
            .right_text(self.level.as_str())
            .apply(
                Block::bordered()
                    .style(theme.text)
                    .border_style(theme.border)
                    .title(Self::TITLE),
                cx.notice_active,
            );

        let empty_msg = self
            .error
            .as_deref()
            .filter(|e| !e.is_empty())
            .or_else(|| self.paused.then_some("Log capture is paused"));
        if self.buffer.is_empty()
            && let Some(msg) = empty_msg
        {
            let widget = ratatui::widgets::Paragraph::new(msg)
                .style(theme.muted)
                .block(block);
            f.render_widget(widget, area);
            return;
        }

        let visible: Vec<&BufferedEntry> = self
            .buffer
            .iter_entries()
            .filter(|entry| self.list.filter.matches(&entry.formatted))
            .collect();

        // Streamed arrivals may have shifted or evicted entries while the finder was open.
        if let Some(id) = self.list.jump_target.take()
            && let Some(index) = visible.iter().position(|candidate| candidate.id == id)
        {
            state.select(Some(index));
        }

        filter::clamp_list_state(state, visible.len());

        let visible_lines: Vec<ListItem> = visible
            .into_iter()
            .map(|entry| {
                let time = &entry.formatted[..entry.time_len];
                let level_start = entry.time_len + 1;
                let level_end = level_start + entry.level_len;
                let level = &entry.formatted[level_start..level_end];
                let rest = &entry.formatted[level_end..];
                ListItem::new(Line::from(vec![
                    Span::styled(time, theme.muted),
                    Span::raw(" "),
                    Span::styled(level, theme.log_level_style(level)),
                    Span::styled(rest, theme.text),
                ]))
            })
            .collect();

        let list = List::new(visible_lines)
            .block(block)
            .style(theme.text)
            .highlight_style(theme.selection);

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
        self.configure_with(
            ui,
            monitor,
            CONFIG.controller_for_core(),
            CONFIG.secret_for_core(),
            Duration::from_secs(CONFIG.http_timeout().max(1)),
        );
    }

    fn configure_with(
        &mut self,
        ui: UiTx,
        monitor: &MonitorView,
        controller: String,
        secret: Option<String>,
        connect_timeout: Duration,
    ) {
        let endpoint_changed = self.controller != controller || self.secret != secret;
        self.ui = Some(ui);
        self.controller = controller;
        self.secret = secret;
        self.connect_timeout = connect_timeout;
        if endpoint_changed {
            self.stop_session();
        }
        if let Err(msg) =
            build_ws_logs_request(&self.controller, self.secret.as_deref(), &self.level)
        {
            log::error!("{msg}");
            self.unsupported_error = Some(msg.clone());
            self.ready = false;
            self.stop_session();
            self.error = Some(msg);
            return;
        }
        self.unsupported_error = None;
        self.ready = monitor.status().ready().is_ok();
        self.error = None;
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
    /// Returns `true` if entries were appended, or `false` if discarded.
    pub fn append_logs(
        &mut self,
        session_id: u64,
        entries: Vec<LogEntry>,
        state: &mut ListState,
    ) -> bool {
        if session_id != self.session_id || !self.can_connect() || entries.is_empty() {
            return false;
        }
        if entries.len() > LOG_BUFFER_SIZE {
            let skip = entries.len() - LOG_BUFFER_SIZE;
            self.push_batch(entries.into_iter().skip(skip), state);
        } else {
            self.push_batch(entries, state);
        }
        true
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
    use crate::tui::{
        TestUi,
        event::{UiBus, UiMsg},
    };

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
    fn stream_reader_stops_immediately_when_deactivated_on_messages_or_timeouts() {
        use tungstenite::{Error, Message};
        for response in [
            Ok(Message::Text(r#"{"type":"info","payload":"stale"}"#.into())),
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
    fn session_lifecycle_discards_paused_stale_and_offline_messages_and_preserves_level() {
        crate::test_support::block_on(async {
            let monitor = MonitorView::default();
            let mut logs = Logs::default();
            let mut state = ListState::default();

            // Initially paused: incoming logs are discarded.
            logs.append_logs(0, vec![entry("initially paused")], &mut state);
            assert!(logs.buffer.is_empty());

            // Unpaused + ready accepts logs for current session.
            set_capture(&mut logs, false, true);
            logs.toggle_log_level("debug");
            let sid1 = logs.session_id;
            logs.append_logs(sid1, vec![entry("before pause")], &mut state);
            assert_eq!(logs.buffer.count(), 1);

            // Pausing stops session; resuming bumps session_id and rejects old sid1 messages.
            set_capture(&mut logs, true, true);
            logs.append_logs(sid1, vec![entry("during pause")], &mut state);
            set_capture(&mut logs, false, true);
            logs.append_logs(sid1, vec![entry("stale session")], &mut state);
            assert_eq!(logs.buffer.count(), 1);

            let sid2 = logs.session_id;
            logs.append_logs(sid2, vec![entry("after resume")], &mut state);
            assert_eq!(logs.buffer.count(), 2);

            // Core going offline clears buffered logs without altering pause or level.
            logs.check_core(&monitor);
            logs.append_logs(sid2, vec![entry("late")], &mut state);
            assert!(logs.buffer.is_empty());
            assert!(!logs.paused && !logs.ready && !logs.can_connect());
            assert!(logs.error.is_some());
            assert_eq!(logs.level, "debug");

            // Host visibility, background core status, and level persistence across events.
            monitor.set_status(CoreStatus::Ready {
                version: "1.0".into(),
            });
            let mut ui = TestUi::new();
            let mut host = Host::<Logs>::default_with(UiTx::noop(), monitor.clone());
            assert!(host.page().session.is_none());
            host.handle_action(Action::ToggleDebug, &mut ui.commands);
            host.deliver(&Event::Shown);
            host.handle_action(Action::TogglePause, &mut ui.commands);
            assert!(!host.page().paused && host.page().can_connect());

            host.deliver(&Event::Hidden);
            assert!(!host.page().paused && !host.page().can_connect());
            assert!(host.page().session.is_none());

            monitor.set_status(CoreStatus::Stopped);
            host.deliver(&Event::Shown);
            assert!(!host.page().paused && !host.page().ready);
            host.deliver(&Event::Core(CoreEvent::ConfigChanged));
            assert_eq!(host.page().level, "debug");
        });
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

        logs.sync_worker();
        assert!(logs.session.is_none());
        assert!(listener.accept().is_err());

        logs.visible = true;
        logs.paused = false;
        logs.sync_worker();
        assert!(logs.session.is_none());
        assert!(listener.accept().is_err());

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
    }

    #[test]
    fn filtered_navigation_finder_and_ring_buffer_cap_work_together() {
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
        assert_eq!(logs.visible_len(), 2);

        let (names, ids): (Vec<_>, Vec<_>) = logs.finder_candidates().into_iter().unzip();
        assert_eq!(names.len(), 2);
        logs.list.jump_target = Some(ids[1]);
        draw(&mut logs, &mut state);
        assert_eq!(state.selected(), Some(1));
        assert_eq!(logs.list.filter.raw(), "needle");

        let mut ui = TestUi::new();
        let mut host = Host::new(logs, ui.tx, MonitorView::default());
        host.handle_action(Action::Clear, &mut ui.commands);
        assert!(host.page().buffer.is_empty());
        assert_eq!(host.page().list.filter.raw(), "needle");

        // Duplicate entries and ring-buffer eviction preserve unique entry IDs.
        let mut overflow = Logs::default();
        let mut st = ListState::default();
        set_capture(&mut overflow, false, true);
        let sid = overflow.session_id;
        let batch: Vec<LogEntry> = (0..(LOG_BUFFER_SIZE + 25))
            .map(|i| entry(&format!("m{i}")))
            .collect();
        overflow.append_logs(sid, batch, &mut st);
        assert_eq!(overflow.buffer.count(), LOG_BUFFER_SIZE);
        assert!(
            overflow
                .buffer
                .iter_formatted()
                .next()
                .unwrap()
                .ends_with("m25")
        );

        let (_, cur_ids): (Vec<_>, Vec<_>) = overflow.finder_candidates().into_iter().unzip();
        overflow.list.jump_target = Some(cur_ids[20]);
        overflow.append_logs(sid, (0..10).map(|_| entry("dup")).collect(), &mut st);
        draw(&mut overflow, &mut st);
        assert_eq!(st.selected(), Some(10));
        // Evicted target ID must not jump cursor.
        overflow.list.jump_target = Some(cur_ids[0]);
        draw(&mut overflow, &mut st);
        assert_eq!(st.selected(), Some(10));
    }

    #[test]
    #[allow(clippy::result_large_err)]
    fn ws_request_supports_path_prefix_delayed_handshake_and_surfaces_validation_errors() {
        let err = build_ws_logs_request("https://127.0.0.1:9090", None, "info").unwrap_err();
        assert!(err.contains("plain http://"));
        assert!(build_ws_logs_request("http://", None, "info").is_err());
        assert!(build_ws_logs_request("http://[::1:9090", None, "info").is_err());

        let (ipv6_target, ipv6_req) =
            build_ws_logs_request("http://[::1]/clash/api/", None, "info").unwrap();
        assert_eq!(ipv6_target, "[::1]:80");
        assert_eq!(
            ipv6_req.uri().to_string(),
            "ws://[::1]/clash/api/logs?level=info"
        );
        assert_eq!(ipv6_req.headers()["Host"], "[::1]");

        let (target, req) = build_ws_logs_request(
            "http://127.0.0.1:9090/clash/",
            Some("sec&ret=1?#/token"),
            "warning",
        )
        .unwrap();
        assert_eq!(target, "127.0.0.1:9090");
        assert_eq!(
            req.uri().to_string(),
            "ws://127.0.0.1:9090/clash/logs?level=warning"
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

        // Non-HTTPS validation failures (e.g. control bytes in secret) must populate
        // unsupported_error so check_core keeps the error visible and never spawns workers.
        let monitor = MonitorView::default();
        monitor.set_status(CoreStatus::Ready {
            version: "1.0".into(),
        });
        let mut bad_logs = Logs::default();
        bad_logs.visible = true;
        bad_logs.paused = false;
        bad_logs.configure_with(
            UiTx::noop(),
            &monitor,
            "http://127.0.0.1:9090".into(),
            Some("bad\x7fsecret".into()),
            Duration::from_secs(1),
        );
        bad_logs.check_core(&monitor);
        assert!(bad_logs.unsupported_error.is_some());
        assert!(
            bad_logs
                .error
                .as_deref()
                .is_some_and(|e| e.contains("Invalid secret"))
        );
        assert!(!bad_logs.can_connect());
        bad_logs.sync_worker();
        assert!(bad_logs.session.is_none());

        // Upgrade handshake taking >250ms must honor connect_timeout, then switch to 250ms reads.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_millis(350));
            let mut ws = tungstenite::accept_hdr(
                stream,
                |req: &tungstenite::handshake::server::Request, resp| {
                    assert_eq!(
                        req.uri().path_and_query().unwrap().as_str(),
                        "/clash/logs?level=debug"
                    );
                    assert_eq!(req.headers()["Host"], addr.to_string());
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
            build_ws_logs_request(&format!("http://{addr}/clash"), Some("top-secret"), "debug")
                .unwrap();
        let mut client_ws =
            connect_ws_logs(&sock_target, client_req, Duration::from_secs(2)).unwrap();
        assert_eq!(
            client_ws.get_ref().read_timeout().unwrap(),
            Some(Duration::from_millis(250))
        );
        let msg = client_ws.read().unwrap();
        assert_eq!(
            msg,
            tungstenite::Message::Text(r#"{"type":"debug","payload":"ok"}"#.into())
        );
        server.join().unwrap();
    }

    #[test]
    fn renders_timestamps_and_log_levels_with_semantic_colors() {
        use ratatui::style::Modifier;

        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut logs = Logs::default();
        let mut state = ListState::default();
        set_capture(&mut logs, false, true);
        let sid = logs.session_id;
        logs.append_logs(
            sid,
            vec![
                LogEntry {
                    time: "12:00:01".into(),
                    level: "debug".into(),
                    payload: "d-msg".into(),
                },
                LogEntry {
                    time: "12:00:02".into(),
                    level: "info".into(),
                    payload: "i-msg".into(),
                },
                LogEntry {
                    time: "12:00:03".into(),
                    level: "warning".into(),
                    payload: "w-msg".into(),
                },
                LogEntry {
                    time: "12:00:04".into(),
                    level: "error".into(),
                    payload: "e-msg".into(),
                },
                LogEntry {
                    time: "12:00:05".into(),
                    level: "info".into(),
                    payload: "selected-msg".into(),
                },
            ],
            &mut state,
        );
        // `append_logs` pins selection to the bottom (row index 4), leaving rows 0..4 unselected.
        assert_eq!(state.selected(), Some(4));

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 8)).unwrap();
        terminal
            .draw(|frame| logs.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        let buf = terminal.backend().buffer();
        let cell_at = |y: u16, needle: &str| {
            let row: String = (0..60).map(|x| buf[(x, y)].symbol()).collect();
            let col = row[..row.find(needle).unwrap()].chars().count() as u16;
            &buf[(col, y)]
        };
        let theme = Theme::get();
        assert_eq!(Some(cell_at(1, "12:00:01").fg), theme.muted.fg);
        assert_eq!(Some(cell_at(1, "debug").fg), theme.muted.fg);
        assert_eq!(Some(cell_at(2, "info").fg), theme.info.fg);
        assert_eq!(Some(cell_at(3, "warning").fg), theme.warn.fg);
        assert_eq!(Some(cell_at(4, "error").fg), theme.error.fg);

        let selected_level = cell_at(5, "info");
        assert_eq!(Some(selected_level.fg), theme.info.fg);
        assert_eq!(Some(selected_level.bg), theme.selection.bg);
        assert!(selected_level.modifier.contains(Modifier::BOLD));
    }
}
