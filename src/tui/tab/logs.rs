use super::dev::*;
use crate::config::CONFIG;
use ratatui::text::Line;
use ratatui::widgets::{List, ListItem};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

struct LogEntry {
    type_: String,
    payload: String,
    time: String,
}

fn timestamp() -> String {
    let (y, mo, dd, hh, mm, ss) = crate::utc_now_parts();
    format!("{:02}-{mo:02}-{dd:02} {hh:02}:{mm:02}:{ss:02}", y % 100)
}

newtype_tab!(LogsTab(Logs), Logs);

key_map!(
    Logs,
    Action,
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
            ]
        )
);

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
    entries: [Option<BufferedEntry>; LOG_BUFFER_SIZE],
    next_id: u64,
    tail: isize,
    len: usize,
}

impl LogBuffer {
    fn new() -> Self {
        const NONE: Option<BufferedEntry> = None;
        Self {
            entries: [NONE; LOG_BUFFER_SIZE],
            next_id: 0,
            tail: -1,
            len: 0,
        }
    }

    fn push(&mut self, entry: LogEntry) {
        let formatted = format!("{} {} {}", entry.time, entry.type_, entry.payload);
        self.tail = (self.tail + 1) % LOG_BUFFER_SIZE as isize;
        self.entries[self.tail as usize] = Some(BufferedEntry {
            id: self.next_id,
            formatted,
        });
        self.next_id = self.next_id.wrapping_add(1);
        if self.len < LOG_BUFFER_SIZE {
            self.len += 1;
        }
    }

    fn clear(&mut self) {
        // Keep IDs unique across clears so an open finder cannot target a replacement log.
        self.tail = -1;
        self.len = 0;
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[cfg(test)]
    fn count(&self) -> usize {
        self.len
    }

    fn iter_entries(&self) -> impl Iterator<Item = &BufferedEntry> {
        let start = if self.len < LOG_BUFFER_SIZE {
            0
        } else {
            ((self.tail + 1) % LOG_BUFFER_SIZE as isize) as usize
        };
        let count = self.len;
        (0..count).filter_map(move |i| {
            let idx = (start + i) % LOG_BUFFER_SIZE;
            self.entries[idx].as_ref()
        })
    }

    #[cfg(test)]
    fn iter_formatted(&self) -> impl Iterator<Item = &str> {
        self.iter_entries().map(|b| b.formatted.as_str())
    }

    fn iter_with_ids(&self) -> impl Iterator<Item = (u64, &str)> {
        self.iter_entries().map(|b| (b.id, b.formatted.as_str()))
    }
}

struct LogControl {
    paused: bool,
    ready: bool,
    visible: bool,
    shutdown: bool,
    level: String,
}

impl Default for LogControl {
    fn default() -> Self {
        Self {
            paused: true,
            ready: false,
            visible: false,
            shutdown: false,
            level: "info".to_owned(),
        }
    }
}

impl LogControl {
    fn can_connect(&self) -> bool {
        !self.shutdown && !self.paused && self.ready && self.visible
    }

    fn active_for(&self, connected_level: &str) -> bool {
        self.can_connect() && self.level == connected_level
    }
}

impl Default for Logs {
    fn default() -> Self {
        Self {
            buffer: LogBuffer::new(),
            jump_target: None,
            error: None,
            unsupported_error: None,
            filter: Filter::default(),
            control: Arc::new((Mutex::new(LogControl::default()), Condvar::new())),
            ws_pending: None,
            worker: None,
        }
    }
}

struct Logs {
    buffer: LogBuffer,
    jump_target: Option<u64>,
    error: Option<String>,
    unsupported_error: Option<String>,
    filter: Filter,
    control: Arc<(Mutex<LogControl>, Condvar)>,
    ws_pending: Option<Arc<Mutex<Vec<LogEntry>>>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Logs {
    fn drop(&mut self) {
        {
            let (lock, cvar) = &*self.control;
            lock.lock().unwrap().shutdown = true;
            cvar.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(serde::Deserialize)]
struct RawLogMessage {
    #[serde(rename = "type")]
    type_: Option<String>,
    payload: Option<String>,
}

fn queue_log_message(
    text: &str,
    pending: &Mutex<Vec<LogEntry>>,
    control: &Mutex<LogControl>,
    ui: &UiTx,
) {
    // Do not retain messages while paused, hidden, shutting down, or when the core is not ready.
    if !control.lock().unwrap().can_connect() {
        return;
    }
    if let Ok(msg) = serde_json::from_str::<RawLogMessage>(text) {
        let type_ = msg.type_.unwrap_or_else(|| "unknown".to_owned());
        let payload = msg.payload.unwrap_or_default();
        let entry = LogEntry {
            type_,
            payload,
            time: timestamp(),
        };
        // Lock order: pending -> control (never reversed anywhere else).
        let mut queue = pending.lock().unwrap();
        if !control.lock().unwrap().can_connect() {
            return;
        }
        queue.push(entry);
        if queue.len() > LOG_BUFFER_SIZE {
            let overflow = queue.len() - LOG_BUFFER_SIZE;
            queue.drain(..overflow);
        }
        drop(queue);
        ui.logs_arrived();
    }
}

fn read_log_messages(
    mut read: impl FnMut() -> tungstenite::Result<tungstenite::Message>,
    control: &Mutex<LogControl>,
    connected_level: &str,
    pending: &Mutex<Vec<LogEntry>>,
    ui: &UiTx,
) {
    loop {
        // Exit immediately if paused, hidden, shutting down, core unavailable, or level changed.
        if !control.lock().unwrap().active_for(connected_level) {
            return;
        }
        match read() {
            Ok(tungstenite::Message::Text(text)) => {
                if !control.lock().unwrap().active_for(connected_level) {
                    return;
                }
                queue_log_message(&text, pending, control, ui);
            }
            Ok(tungstenite::Message::Close(_)) => return,
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => {
                if control.lock().unwrap().active_for(connected_level) {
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

fn spawn_ws_logs(
    controller: String,
    secret: Option<String>,
    connect_timeout: Duration,
    pending: Arc<Mutex<Vec<LogEntry>>>,
    control: Arc<(Mutex<LogControl>, Condvar)>,
    monitor: MonitorView,
    ui: UiTx,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let (lock, cvar) = &*control;
        loop {
            let current_level = {
                let guard = lock.lock().unwrap();
                let guard = cvar
                    .wait_while(guard, |ctrl| !ctrl.shutdown && !ctrl.can_connect())
                    .unwrap();
                if guard.shutdown {
                    return;
                }
                guard.level.clone()
            };

            if monitor.status().ready().is_err() {
                // Reflect core unavailability without mutating the user's `paused` preference.
                lock.lock().unwrap().ready = false;
                continue;
            }

            let (socket_target, request) =
                match build_ws_logs_request(&controller, secret.as_deref(), &current_level) {
                    Ok(pair) => pair,
                    Err(msg) => {
                        log::error!("{msg}");
                        return;
                    }
                };

            match connect_ws_logs(&socket_target, request, connect_timeout) {
                Ok(mut ws) => {
                    read_log_messages(|| ws.read(), lock, &current_level, &pending, &ui);
                    let _ = ws.close(None);
                }
                Err(e) => {
                    if lock.lock().unwrap().can_connect() && monitor.status().ready().is_ok() {
                        log::warn!("WebSocket connect error: {e}");
                    }
                }
            }
            let guard = lock.lock().unwrap();
            if guard.shutdown {
                return;
            }
            if !guard.active_for(&current_level) {
                continue;
            }
            let _ = cvar
                .wait_timeout_while(guard, Duration::from_secs(2), |ctrl| {
                    !ctrl.shutdown && ctrl.active_for(&current_level)
                })
                .unwrap();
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
            Event::Init => self.connect(cx.monitor().clone(), cx.ui().clone()),
            Event::Shown => {
                {
                    let (lock, cvar) = &*self.control;
                    lock.lock().unwrap().visible = true;
                    cvar.notify_all();
                }
                self.check_core(cx.monitor());
            }
            Event::Hidden => {
                let (lock, cvar) = &*self.control;
                lock.lock().unwrap().visible = false;
                cvar.notify_all();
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
        self.drain(state);
        match action {
            Action::MoveUp => {
                let len = self.visible_len();
                filter::move_list_cursor(state, len, CursorMove::Up);
            }
            Action::MoveDown => {
                let len = self.visible_len();
                filter::move_list_cursor(state, len, CursorMove::Down);
            }
            Action::GoTop => {
                let len = self.visible_len();
                filter::move_list_cursor(state, len, CursorMove::First);
            }
            Action::GoBottom => {
                let len = self.visible_len();
                filter::move_list_cursor(state, len, CursorMove::Last);
            }
            Action::Search => {
                let ui = cx.ui().clone();
                async move {
                    let filter = tri!(Input::prompt_filter(&ui).await, or_cancel);
                    wrapper(move |content: &mut Logs| {
                        content.filter = filter;
                    })
                }
                .spawn_at(cx);
            }
            Action::TogglePause => {
                let now_paused = {
                    let (lock, cvar) = &*self.control;
                    let mut ctrl = lock.lock().unwrap();
                    ctrl.ready = cx.monitor().status().ready().is_ok();
                    ctrl.paused = !ctrl.paused;
                    let now_paused = ctrl.paused;
                    drop(ctrl);
                    cvar.notify_all();
                    now_paused
                };
                if now_paused {
                    self.drain(state);
                }
            }
            Action::FzfFind => {
                let (names, ids) = self.finder_snapshot(state);
                let ui = cx.ui().clone();
                async move {
                    let selected = FzfFinder::new(names)
                        .with_title("Find Log")
                        .send(&ui)
                        .await
                        .unwrap_or_default();
                    wrapper(move |content: &mut Logs| {
                        content.jump_target = selected.and_then(|index| ids.get(index).copied());
                    })
                }
                .spawn_at(cx);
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
        self.drain(state);

        let (level, paused) = {
            let ctrl = self.control.0.lock().unwrap();
            (ctrl.level.clone(), ctrl.paused)
        };
        let block = Footer::new()
            .filter(&self.filter)
            .paused(paused)
            .right_text(level)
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
            .filter(|(_, line)| self.filter.matches(line))
            .collect();

        // Pending arrivals may have shifted or evicted entries while the finder was open.
        if let Some(id) = self.jump_target.take()
            && let Some(index) = visible.iter().position(|(candidate, _)| *candidate == id)
        {
            state.select(Some(index));
        }

        filter::clamp_list_state(state, visible.len());

        let visible_lines: Vec<ListItem> = visible
            .into_iter()
            .map(|(_, line)| ListItem::new(Line::raw(line)))
            .collect();

        let highlight_style = Theme::get().logs.highlight;
        let list = List::new(visible_lines)
            .block(block)
            .highlight_style(highlight_style);

        f.render_stateful_widget(list, area, state);
    }
}

impl Logs {
    fn visible_len(&self) -> usize {
        self.buffer
            .iter_with_ids()
            .filter(|(_, line)| self.filter.matches(line))
            .count()
    }

    fn finder_snapshot(&mut self, state: &mut ListState) -> (Vec<String>, Vec<u64>) {
        // Include pending logs without changing the user's capture state.
        self.drain(state);
        self.buffer
            .iter_with_ids()
            .filter(|&(_, line)| self.filter.matches(line))
            .map(|(id, line)| (line.to_owned(), id))
            .unzip()
    }

    fn connect(&mut self, monitor: MonitorView, ui: UiTx) {
        if self.ws_pending.is_some() {
            return;
        }
        let pending = Arc::new(Mutex::new(Vec::new()));
        self.ws_pending = Some(Arc::clone(&pending));
        let controller = CONFIG.controller_for_core().to_owned();
        if controller.starts_with("https://") {
            let msg = format!(
                "HTTPS external-controller '{controller}' is not supported for WebSocket logs; only plain http:// controllers are supported"
            );
            log::error!("{msg}");
            self.unsupported_error = Some(msg.clone());
            self.error = Some(msg);
            return;
        }
        let secret = CONFIG.secret_for_core().map(|s| s.to_owned());
        let connect_timeout = Duration::from_secs(CONFIG.http_timeout().max(1));
        self.control.0.lock().unwrap().ready = monitor.status().ready().is_ok();
        let control = Arc::clone(&self.control);
        self.worker = Some(spawn_ws_logs(
            controller,
            secret,
            connect_timeout,
            pending,
            control,
            monitor,
            ui,
        ));
        self.error = Some("Log capture is paused".to_owned());
    }

    fn drain(&mut self, state: &mut ListState) {
        let Some(pending) = &self.ws_pending else {
            return;
        };
        let entries: Vec<LogEntry> = pending.lock().unwrap().drain(..).collect();
        if entries.is_empty() {
            return;
        }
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
    /// When unavailable, clear logs and set `ready = false`; when ready, wake the worker.
    fn check_core(&mut self, monitor: &MonitorView) {
        let (lock, cvar) = &*self.control;
        if let Some(ref msg) = self.unsupported_error {
            lock.lock().unwrap().ready = false;
            cvar.notify_all();
            self.error = Some(msg.clone());
            return;
        }
        if let Err(reason) = monitor.status().ready() {
            lock.lock().unwrap().ready = false;
            cvar.notify_all();
            if let Some(pending) = &self.ws_pending {
                pending.lock().unwrap().clear();
            }
            self.buffer.clear();
            self.error = Some(reason);
        } else {
            let became_ready = {
                let mut ctrl = lock.lock().unwrap();
                let became_ready = !ctrl.ready;
                ctrl.ready = true;
                became_ready
            };
            if became_ready {
                cvar.notify_all();
            }
            self.error = None;
        }
    }

    fn toggle_log_level(&mut self, level: &str) {
        let (lock, cvar) = &*self.control;
        let mut ctrl = lock.lock().unwrap();
        if ctrl.level != level {
            ctrl.level = level.to_owned();
            drop(ctrl);
            cvar.notify_all();
        }
    }

    #[cfg(test)]
    fn is_paused(&self) -> bool {
        self.control.0.lock().unwrap().paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active_control(level: &str) -> Mutex<LogControl> {
        Mutex::new(LogControl {
            paused: false,
            ready: true,
            visible: true,
            shutdown: false,
            level: level.to_owned(),
        })
    }

    fn set_capture(logs: &Logs, paused: bool, ready: bool) {
        let (lock, cvar) = &*logs.control;
        let mut ctrl = lock.lock().unwrap();
        ctrl.paused = paused;
        ctrl.ready = ready;
        ctrl.visible = true;
        drop(ctrl);
        cvar.notify_all();
    }

    #[test]
    fn unavailable_core_discards_stream_messages() {
        let pending = Mutex::new(Vec::new());
        let control = active_control("info");
        let ui = UiTx::noop();
        read_log_messages(
            || {
                // Core transitions to unavailable while read() is returning a frame.
                control.lock().unwrap().ready = false;
                Ok(tungstenite::Message::Text(
                    r#"{"type":"info","payload":"stale"}"#.into(),
                ))
            },
            &control,
            "info",
            &pending,
            &ui,
        );
        assert!(pending.lock().unwrap().is_empty());
    }

    fn logs_with_pending(pending: &Arc<Mutex<Vec<LogEntry>>>) -> Logs {
        let mut logs = Logs::default();
        logs.ws_pending = Some(Arc::clone(pending));
        logs
    }

    #[test]
    fn unavailable_core_clears_pending_logs_without_changing_pause_or_subscription() {
        let monitor = MonitorView::default();
        assert!(monitor.status().ready().is_err());
        let pending = Arc::new(Mutex::new(Vec::new()));
        let mut logs = logs_with_pending(&pending);
        let mut state = ListState::default();
        set_capture(&logs, false, true);
        logs.toggle_log_level("debug");
        queue("buffered", &pending, &logs.control.0);
        logs.drain(&mut state);
        queue("pending", &pending, &logs.control.0);

        logs.check_core(&monitor);

        assert!(logs.buffer.is_empty());
        assert!(pending.lock().unwrap().is_empty());
        // Core unavailability must NOT overwrite the user's `paused` preference.
        assert!(!logs.is_paused());
        assert!(!logs.control.0.lock().unwrap().ready);
        assert!(!logs.control.0.lock().unwrap().can_connect());
        assert!(logs.error.is_some());
        assert_eq!(logs.control.0.lock().unwrap().level, "debug");
    }

    #[test]
    fn hidden_and_background_status_updates_disconnect_without_mutating_pause() {
        crate::test_support::block_on(async {
            let monitor = MonitorView::default();
            monitor.set_status(CoreStatus::Ready {
                version: "1.0".into(),
            });
            let mut host =
                crate::tui::page::Host::<Logs>::default_with(UiTx::noop(), monitor.clone());
            let (tx, _rx) = crate::tui::bus::UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx,
                client,
            );

            host.deliver(&Event::Shown);
            host.handle_action(Action::TogglePause, &mut commands);
            assert!(!host.page().is_paused());
            assert!(host.page().control.0.lock().unwrap().can_connect());

            // Switching away disables streaming via `visible = false`, preserving user `paused`.
            host.deliver(&Event::Hidden);
            assert!(!host.page().is_paused());
            assert!(!host.page().control.0.lock().unwrap().can_connect());

            // Core going offline while hidden updates `ready = false` via background delivery.
            monitor.set_status(CoreStatus::Stopped);
            host.deliver_background(&Event::Core(CoreEvent::StatusChanged(CoreStatus::Stopped)));
            assert!(!host.page().is_paused());
            assert!(!host.page().control.0.lock().unwrap().ready);
        });
    }

    #[test]
    fn subscription_level_survives_tab_and_core_config_events() {
        crate::test_support::block_on(async {
            let mut host =
                crate::tui::page::Host::<Logs>::default_with(UiTx::noop(), MonitorView::default());
            let (tx, _rx) = crate::tui::bus::UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx,
                client,
            );
            assert_eq!(host.page().control.0.lock().unwrap().level, "info");
            host.handle_action(Action::ToggleDebug, &mut commands);
            for event in [
                Event::Hidden,
                Event::Shown,
                Event::Core(CoreEvent::ConfigChanged),
            ] {
                host.deliver(&event);
                assert_eq!(host.page().control.0.lock().unwrap().level, "debug");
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
        logs.filter.set("tun");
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

        logs.filter.clear();
        set_capture(&logs, false, true);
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
        let ui = UiTx::noop();
        for response in [
            Ok(Message::Text(r#"{"type":"info","payload":"busy"}"#.into())),
            Ok(Message::Ping(Vec::new().into())),
            Err(Error::Io(std::io::ErrorKind::TimedOut.into())),
            Err(Error::Io(std::io::ErrorKind::WouldBlock.into())),
        ] {
            let control = active_control("info");
            let pending = Mutex::new(Vec::new());
            let mut response = Some(response);
            let mut reads = 0;
            read_log_messages(
                || {
                    reads += 1;
                    assert_eq!(
                        reads, 1,
                        "must reconnect before reading the old stream again"
                    );
                    control.lock().unwrap().level = "debug".into();
                    response.take().unwrap()
                },
                &control,
                "info",
                &pending,
                &ui,
            );
            assert_eq!(reads, 1);
            assert!(!control.lock().unwrap().paused);
        }

        // Pausing mid-stream also stops reading immediately and discards the frame.
        let control = active_control("info");
        let pending = Mutex::new(Vec::new());
        let mut reads = 0;
        read_log_messages(
            || {
                reads += 1;
                control.lock().unwrap().paused = true;
                Ok(Message::Text(r#"{"type":"info","payload":"late"}"#.into()))
            },
            &control,
            "info",
            &pending,
            &ui,
        );
        assert_eq!(reads, 1);
        assert!(pending.lock().unwrap().is_empty());
    }

    #[test]
    fn state_changed_during_connect_is_detected_before_reading() {
        let ui = UiTx::noop();
        for ctrl in [
            LogControl {
                paused: false,
                ready: true,
                visible: true,
                shutdown: false,
                level: "debug".into(),
            },
            LogControl {
                paused: true,
                ready: true,
                visible: true,
                shutdown: false,
                level: "info".into(),
            },
            LogControl {
                paused: false,
                ready: false,
                visible: true,
                shutdown: false,
                level: "info".into(),
            },
            LogControl {
                paused: false,
                ready: true,
                visible: false,
                shutdown: false,
                level: "info".into(),
            },
        ] {
            read_log_messages(
                || panic!("must not read when control state already changed"),
                &Mutex::new(ctrl),
                "info",
                &Mutex::new(Vec::new()),
                &ui,
            );
        }
    }

    #[test]
    fn worker_never_dials_while_paused_or_offline_and_exits_cleanly_on_drop() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let control = Arc::new((Mutex::new(LogControl::default()), Condvar::new()));
        let pending = Arc::new(Mutex::new(Vec::new()));

        let worker = spawn_ws_logs(
            format!("http://{addr}"),
            None,
            Duration::from_secs(1),
            Arc::clone(&pending),
            Arc::clone(&control),
            MonitorView::default(),
            UiTx::noop(),
        );
        let mut logs = logs_with_pending(&pending);
        logs.control = Arc::clone(&control);
        logs.worker = Some(worker);

        // Paused + offline (startup default), and unpaused+visible while still offline: zero dials.
        std::thread::sleep(Duration::from_millis(40));
        assert!(listener.accept().is_err());

        {
            let (lock, cvar) = &*control;
            let mut ctrl = lock.lock().unwrap();
            ctrl.paused = false;
            ctrl.visible = true;
            cvar.notify_all();
        }
        std::thread::sleep(Duration::from_millis(40));
        assert!(listener.accept().is_err());

        // Dropping `Logs` sets `shutdown = true`, wakes the condvar, and joins the worker thread.
        drop(logs);
        assert!(control.0.lock().unwrap().shutdown);
    }

    fn queue(payload: &str, pending: &Mutex<Vec<LogEntry>>, control: &Mutex<LogControl>) {
        let text = serde_json::json!({"type": "info", "payload": payload}).to_string();
        queue_log_message(&text, pending, control, &UiTx::noop());
    }

    #[test]
    fn paused_messages_are_discarded_without_replay() {
        let logs = Logs::default();
        let pending = Mutex::new(Vec::new());

        queue("initially paused", &pending, &logs.control.0);
        assert!(pending.lock().unwrap().is_empty());

        set_capture(&logs, false, true);
        queue("before pause", &pending, &logs.control.0);
        set_capture(&logs, true, true);
        for _ in 0..1000 {
            queue("during pause", &pending, &logs.control.0);
        }
        let entries = std::mem::take(&mut *pending.lock().unwrap());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].payload, "before pause");

        set_capture(&logs, false, true);
        queue("after resume", &pending, &logs.control.0);
        let entries = pending.lock().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].payload, "after resume");
    }

    #[test]
    fn drain_keeps_entries_queued_before_pause() {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let mut logs = logs_with_pending(&pending);
        let mut state = ListState::default();
        set_capture(&logs, false, true);
        queue("before pause", &pending, &logs.control.0);
        logs.drain(&mut state);
        set_capture(&logs, true, true);
        queue("during pause", &pending, &logs.control.0);

        assert!(pending.lock().unwrap().is_empty());
        assert_eq!(logs.buffer.count(), 1);
        assert!(
            logs.buffer
                .iter_formatted()
                .next()
                .unwrap()
                .ends_with("before pause")
        );
    }

    #[test]
    fn empty_drain_preserves_the_finder_selection_while_paused() {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let mut logs = logs_with_pending(&pending);
        let mut state = ListState::default();
        set_capture(&logs, false, true);
        queue("first", &pending, &logs.control.0);
        queue("second", &pending, &logs.control.0);
        set_capture(&logs, true, true);
        logs.finder_snapshot(&mut state);
        state.select(Some(0));
        logs.drain(&mut state);
        assert_eq!(state.selected(), Some(0));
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
            logs.buffer.push(LogEntry {
                type_: "info".into(),
                payload,
                time: "00:00:00".into(),
            });
        }
        logs.filter.set("needle");
        draw(&mut logs, &mut state);
        assert_eq!(state.selected(), Some(0));

        // Moving down once reaches the second (last) match; moving up returns immediately to 0.
        let len = logs.visible_len();
        assert_eq!(len, 2);
        filter::move_list_cursor(&mut state, len, CursorMove::Last);
        assert_eq!(state.selected(), Some(1));
        filter::move_list_cursor(&mut state, len, CursorMove::Up);
        assert_eq!(state.selected(), Some(0));

        // Clear removes buffered logs without dropping the active filter.
        let (tx, _rx) = crate::tui::bus::UiBus::channel();
        let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
        let mut commands = crate::tui::commands::Commands::new_for_test(
            crate::scripts::ScriptConfig::test_config(),
            tx.clone(),
            client,
        );
        let mut host = crate::tui::page::Host::new(logs, tx, MonitorView::default());
        host.handle_action(Action::Clear, &mut commands);
        assert!(host.page().buffer.is_empty());
        assert_eq!(host.page().filter.raw(), "needle");
    }

    #[test]
    fn finder_preserves_capture_state_on_open_confirm_and_cancel() {
        for paused in [false, true] {
            let pending = Arc::new(Mutex::new(Vec::new()));
            let mut logs = logs_with_pending(&pending);
            let mut state = ListState::default();
            set_capture(&logs, false, true);
            queue("before finder", &pending, &logs.control.0);
            set_capture(&logs, paused, true);
            let (names, ids) = logs.finder_snapshot(&mut state);
            assert_eq!(names.len(), 1);
            assert!(names[0].ends_with("before finder"));
            assert_eq!(logs.is_paused(), paused);

            queue("during finder", &pending, &logs.control.0);
            logs.drain(&mut state);
            assert_eq!(logs.buffer.count(), if paused { 1 } else { 2 });
            logs.jump_target = Some(ids[0]);
            draw(&mut logs, &mut state);
            assert_eq!(state.selected(), Some(0));
            assert_eq!(logs.is_paused(), paused);

            logs.jump_target = None;
            draw(&mut logs, &mut state);
            assert_eq!(state.selected(), Some(0));
            assert_eq!(logs.is_paused(), paused);
        }
    }

    #[test]
    fn finder_tracks_duplicate_logs_through_overflow_until_render() {
        let mut logs = Logs::default();
        let mut state = ListState::default();
        for _ in 0..LOG_BUFFER_SIZE {
            logs.buffer.push(LogEntry {
                type_: "info".into(),
                payload: "same message".into(),
                time: "same time".into(),
            });
        }
        let (_, ids) = logs.finder_snapshot(&mut state);
        logs.jump_target = Some(ids[20]);
        // Simulate new logs arriving after the finder callback, before the next render.
        for _ in 0..10 {
            logs.buffer.push(LogEntry {
                type_: "info".into(),
                payload: "same message".into(),
                time: "same time".into(),
            });
        }
        draw(&mut logs, &mut state);
        assert_eq!(state.selected(), Some(10));
        assert_eq!(logs.buffer.iter_with_ids().nth(10).unwrap().0, ids[20]);

        // An evicted target must not redirect the cursor to a replacement row.
        logs.jump_target = Some(ids[0]);
        draw(&mut logs, &mut state);
        assert_eq!(state.selected(), Some(10));
    }

    #[test]
    fn finder_target_does_not_survive_clear_and_refill() {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let mut logs = logs_with_pending(&pending);
        let mut state = ListState::default();
        set_capture(&logs, false, true);
        queue("old first", &pending, &logs.control.0);
        queue("old second", &pending, &logs.control.0);
        let (_, ids) = logs.finder_snapshot(&mut state);
        logs.jump_target = Some(ids[1]);
        logs.buffer.clear();
        queue("new first", &pending, &logs.control.0);
        queue("new second", &pending, &logs.control.0);
        logs.drain(&mut state);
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
            logs.buffer.push(LogEntry {
                type_: "info".into(),
                payload: payload.into(),
                time: "12:00:00".into(),
            });
        }
        logs.filter.set("tun");

        let (names, ids) = logs.finder_snapshot(&mut state);
        assert_eq!(names.len(), 2);
        assert!(names[0].ends_with("TUN alpha"));
        assert!(names[1].ends_with("tun beta"));

        logs.jump_target = Some(ids[1]);
        draw(&mut logs, &mut state);
        assert_eq!(logs.filter.raw(), "tun");
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn pending_queue_keeps_only_the_latest_entries() {
        let pending = Mutex::new(Vec::new());
        let control = active_control("info");
        for i in 0..(LOG_BUFFER_SIZE + 25) {
            queue(&format!("m{i}"), &pending, &control);
        }
        let entries = pending.lock().unwrap();
        assert_eq!(entries.len(), LOG_BUFFER_SIZE);
        assert_eq!(entries[0].payload, "m25");
        assert_eq!(
            entries.last().unwrap().payload,
            format!("m{}", LOG_BUFFER_SIZE + 24)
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
