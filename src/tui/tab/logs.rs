use super::dev::*;
use crate::config::CONFIG;
use ratatui::text::Line;
use ratatui::widgets::{List, ListItem};
use std::cell::Cell;
use std::fmt::Write as _;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

struct LogEntry {
    type_: String,
    payload: String,
    time: String,
}

fn timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs / 86400;
    let time_of_day = secs % 86400;
    let hh = time_of_day / 3600;
    let mm = (time_of_day % 3600) / 60;
    let ss = time_of_day % 60;

    let mut y: i64 = 1970;
    let mut remaining_days = days;
    loop {
        let days_in_year = if is_leap(y) { 366 } else { 365 };
        if remaining_days < days_in_year {
            break;
        }
        remaining_days -= days_in_year;
        y += 1;
    }
    let dims: &[i64] = if is_leap(y) {
        &[31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    } else {
        &[31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    };
    let mut mo = 1;
    for dim in dims {
        if remaining_days < *dim {
            break;
        }
        remaining_days -= dim;
        mo += 1;
    }
    let yy = y % 100;
    let dd = remaining_days + 1;
    format!("{yy:02}-{mo:02}-{dd:02} {hh:02}:{mm:02}:{ss:02}")
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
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

#[derive_aliases::derive(..Action, Debug)]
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
    level: String,
}

impl Default for LogControl {
    fn default() -> Self {
        Self {
            paused: true,
            ready: false,
            level: "info".to_owned(),
        }
    }
}

impl LogControl {
    fn can_connect(&self) -> bool {
        !self.paused && self.ready
    }

    fn active_for(&self, connected_level: &str) -> bool {
        !self.paused && self.ready && self.level == connected_level
    }
}

impl Default for Logs {
    fn default() -> Self {
        Self {
            buffer: LogBuffer::new(),
            scroll: Cell::new(0),
            jump_target: Cell::new(None),
            error: None,
            filter: None,
            control: Arc::new((Mutex::new(LogControl::default()), Condvar::new())),
            ws_pending: None,
        }
    }
}

struct Logs {
    buffer: LogBuffer,
    scroll: Cell<usize>,
    jump_target: Cell<Option<u64>>,
    error: Option<String>,
    filter: Option<String>,
    control: Arc<(Mutex<LogControl>, Condvar)>,
    ws_pending: Option<Arc<Mutex<Vec<LogEntry>>>>,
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
    // Do not retain messages while paused or when the core is not ready.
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
        // Exit immediately if paused, core became unavailable, or desired level changed.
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

fn spawn_ws_logs(
    controller: String,
    secret: Option<String>,
    pending: Arc<Mutex<Vec<LogEntry>>>,
    control: Arc<(Mutex<LogControl>, Condvar)>,
    monitor: MonitorView,
    ui: UiTx,
) {
    std::thread::spawn(move || {
        let ws_scheme = if controller.starts_with("https") {
            "wss"
        } else {
            "ws"
        };
        // Strip http(s):// prefix and trailing slash if any
        let addr = controller
            .strip_prefix("http://")
            .or_else(|| controller.strip_prefix("https://"))
            .unwrap_or(&controller)
            .trim_end_matches('/');

        let (lock, cvar) = &*control;
        loop {
            let current_level = {
                let guard = lock.lock().unwrap();
                let guard = cvar.wait_while(guard, |ctrl| !ctrl.can_connect()).unwrap();
                guard.level.clone()
            };

            if monitor.status().ready().is_err() {
                let mut ctrl = lock.lock().unwrap();
                ctrl.ready = false;
                ctrl.paused = true;
                continue;
            }

            let url_str = if let Some(ref s) = secret {
                format!("{ws_scheme}://{addr}/logs?token={s}&level={current_level}")
            } else {
                format!("{ws_scheme}://{addr}/logs?level={current_level}")
            };

            match tungstenite::connect(&url_str) {
                Ok((mut ws, _)) => {
                    // Set read timeout on inner TcpStream for responsive pause/level/status checks
                    if let tungstenite::stream::MaybeTlsStream::Plain(stream) = ws.get_mut() {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    }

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
            if !guard.active_for(&current_level) {
                continue;
            }
            let _ = cvar
                .wait_timeout_while(guard, Duration::from_secs(2), |ctrl| {
                    ctrl.active_for(&current_level)
                })
                .unwrap();
        }
    });
}

impl Page for Logs {
    type Action = Action;
    type State = ();
    const TITLE: &str = "Logs";
    const TICK: Option<Duration> = Some(Duration::from_secs(1));

    fn tick_enabled(&self, _monitor: &MonitorView) -> bool {
        !self.control.0.lock().unwrap().paused
    }

    fn on_event(&mut self, event: &Event, cx: &mut Cx<Self>) {
        match event {
            Event::Init => self.connect(cx.monitor().clone(), cx.ui().clone()),
            Event::Tick => self.drain(),
            Event::Shown | Event::Core(CoreEvent::StatusChanged(_) | CoreEvent::ConfigChanged) => {
                if cx.monitor().status().ready().is_ok() {
                    self.drain();
                }
                self.check_core(cx.monitor());
            }
            _ => {}
        }
    }

    fn on_action(&mut self, action: Action, cx: &mut Cx<Self>, _state: &mut Self::State) {
        match action {
            Action::MoveUp => {
                self.scroll.set(self.scroll.get().saturating_sub(1));
            }
            Action::MoveDown => {
                if self.scroll.get() + 1 < self.buffer.count() {
                    self.scroll.set(self.scroll.get() + 1);
                }
            }
            Action::GoTop => {
                self.scroll.set(0);
            }
            Action::GoBottom => {
                if !self.buffer.is_empty() {
                    self.scroll.set(self.buffer.count().saturating_sub(1));
                }
            }
            Action::Search => {
                let ui = cx.ui().clone();
                async move {
                    let filter = tri!(
                        Input::new().with_title("Filter".to_owned()).send(&ui).await,
                        or_cancel
                    );
                    wrapper(move |content: &mut Logs| {
                        content.filter = (!filter.is_empty()).then_some(filter);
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
                    self.drain();
                }
            }
            Action::FzfFind => {
                let (names, ids) = self.finder_snapshot();
                let ui = cx.ui().clone();
                async move {
                    let selected = FzfFinder::new(names)
                        .with_title("Find Log")
                        .send(&ui)
                        .await
                        .unwrap_or_default();
                    wrapper(move |content: &mut Logs| {
                        content
                            .set_finder_target(selected.and_then(|index| ids.get(index).copied()));
                    })
                }
                .spawn_at(cx);
            }
            Action::Clear => {
                self.buffer.clear();
                self.scroll.set(0);
                self.filter = None;
            }
            Action::ToggleDebug => self.toggle_log_level("debug"),
            Action::ToggleInfo => self.toggle_log_level("info"),
            Action::ToggleWarning => self.toggle_log_level("warning"),
            Action::ToggleError => self.toggle_log_level("error"),
        }
    }

    fn render(
        &self,
        f: &mut Frame,
        area: Rect,
        _state: &mut Self::State,
        _focused: bool,
        _monitor: &MonitorView,
    ) {
        // Tick and other callbacks may have changed the buffer after confirmation.
        if let Some(id) = self.jump_target.take()
            && let Some(index) = self
                .buffer
                .iter_with_ids()
                .position(|(candidate, _)| candidate == id)
        {
            self.scroll.set(index);
        }
        let block = Block::bordered()
            .border_style(Theme::get().section("logs").border)
            .title(Self::TITLE);

        let footer = {
            let ctrl = self.control.0.lock().unwrap();
            let mut s = ctrl.level.clone();
            if let Some(ref filter) = self.filter {
                let _ = write!(s, "  / {filter} ");
            }
            if ctrl.paused {
                s.push_str("  [PAUSED]");
            }
            s
        };
        let block = block.title_bottom(Line::raw(footer).right_aligned().reversed());

        if !self.error.as_deref().unwrap_or("").is_empty() && self.buffer.is_empty() {
            let widget =
                ratatui::widgets::Paragraph::new(self.error.as_deref().unwrap_or("")).block(block);
            f.render_widget(widget, area);
            return;
        }

        let visible_lines: Vec<ListItem> = self
            .buffer
            .iter_formatted()
            .filter(|line| self.filter.as_deref().is_none_or(|pat| line.contains(pat)))
            .map(|line| ListItem::new(Line::raw(line)))
            .collect();

        let highlight_style = Theme::get().section("logs").highlight;
        let list = List::new(visible_lines)
            .block(block)
            .highlight_style(highlight_style);

        let mut list_state =
            ratatui::widgets::ListState::default().with_selected(Some(self.scroll.get()));
        f.render_stateful_widget(list, area, &mut list_state);
    }
}

impl Logs {
    fn finder_snapshot(&mut self) -> (Vec<String>, Vec<u64>) {
        // Include pending logs without changing the user's capture state.
        self.drain();
        self.buffer
            .iter_with_ids()
            .map(|(id, line)| (line.to_owned(), id))
            .unzip()
    }

    fn set_finder_target(&mut self, id: Option<u64>) {
        self.jump_target.set(id);
        if id.is_some() {
            self.filter = None;
        }
    }

    fn connect(&mut self, monitor: MonitorView, ui: UiTx) {
        if self.ws_pending.is_some() {
            return;
        }
        let pending = Arc::new(Mutex::new(Vec::new()));
        self.ws_pending = Some(Arc::clone(&pending));
        let controller = CONFIG.controller_for_core().to_owned();
        let secret = CONFIG.secret_for_core().map(|s| s.to_owned());
        self.control.0.lock().unwrap().ready = monitor.status().ready().is_ok();
        let control = Arc::clone(&self.control);
        spawn_ws_logs(controller, secret, pending, control, monitor, ui);
        self.error = Some("Log capture is paused".to_owned());
    }

    fn drain(&mut self) {
        let Some(pending) = &self.ws_pending else {
            return;
        };
        let entries: Vec<LogEntry> = pending.lock().unwrap().drain(..).collect();
        if entries.is_empty() {
            return;
        }
        for entry in entries {
            self.buffer.push(entry);
        }
        if self.buffer.count() > 0 && self.scroll.get() + 1 >= self.buffer.count().saturating_sub(1)
        {
            self.scroll.set(self.buffer.count().saturating_sub(1));
        }
    }

    /// Keep the subscription level independent of core availability and configuration.
    /// When unavailable, clear logs and pause; when ready, clear the error.
    fn check_core(&mut self, monitor: &MonitorView) {
        let (lock, cvar) = &*self.control;
        if let Err(reason) = monitor.status().ready() {
            {
                let mut ctrl = lock.lock().unwrap();
                ctrl.ready = false;
                ctrl.paused = true;
            }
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
            level: level.to_owned(),
        })
    }

    fn set_capture(logs: &Logs, paused: bool, ready: bool) {
        let (lock, cvar) = &*logs.control;
        let mut ctrl = lock.lock().unwrap();
        ctrl.paused = paused;
        ctrl.ready = ready;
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

    #[test]
    fn unavailable_core_clears_pending_logs_without_changing_subscription() {
        let monitor = MonitorView::default();
        assert!(monitor.status().ready().is_err());
        let pending = Arc::new(Mutex::new(Vec::new()));
        let mut logs = Logs {
            ws_pending: Some(Arc::clone(&pending)),
            ..Logs::default()
        };
        set_capture(&logs, false, true);
        logs.toggle_log_level("debug");
        queue("buffered", &pending, &logs.control.0);
        logs.drain();
        queue("pending", &pending, &logs.control.0);

        logs.check_core(&monitor);

        assert!(logs.buffer.is_empty());
        assert!(pending.lock().unwrap().is_empty());
        assert!(logs.is_paused());
        assert!(!logs.control.0.lock().unwrap().ready);
        assert!(logs.error.is_some());
        assert_eq!(logs.control.0.lock().unwrap().level, "debug");
    }

    #[tokio::test]
    async fn subscription_level_survives_tab_and_core_config_events() {
        let mut host =
            crate::tui::page::Host::<Logs>::default_with(UiTx::noop(), MonitorView::default());
        let (tx, _rx) = crate::tui::bus::UiBus::channel();
        let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
        let mut commands = crate::tui::commands::Commands::new_for_test(
            Arc::new(Err("no scripts".into())),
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
            .draw(|frame| host.render(frame, frame.area(), true))
            .unwrap();
        let footer: String = (0..60)
            .map(|x| terminal.backend().buffer()[(x, 9)].symbol())
            .collect();
        assert!(footer.contains("debug"));
        assert!(!footer.contains("silent"));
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
                level: "debug".into(),
            },
            LogControl {
                paused: true,
                ready: true,
                level: "info".into(),
            },
            LogControl {
                paused: false,
                ready: false,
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
    fn worker_never_dials_while_paused_or_offline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let control = Arc::new((Mutex::new(LogControl::default()), Condvar::new()));
        let pending = Arc::new(Mutex::new(Vec::new()));

        spawn_ws_logs(
            format!("http://{addr}"),
            None,
            Arc::clone(&pending),
            Arc::clone(&control),
            MonitorView::default(),
            UiTx::noop(),
        );

        // Paused + offline (startup default), and unpaused while still offline: zero connections.
        std::thread::sleep(Duration::from_millis(60));
        assert!(listener.accept().is_err());

        {
            let (lock, cvar) = &*control;
            lock.lock().unwrap().paused = false;
            cvar.notify_all();
        }
        std::thread::sleep(Duration::from_millis(60));
        assert!(listener.accept().is_err());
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
    fn tick_drain_keeps_entries_queued_before_pause() {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let mut logs = Logs {
            ws_pending: Some(Arc::clone(&pending)),
            ..Logs::default()
        };
        set_capture(&logs, false, true);
        queue("before pause", &pending, &logs.control.0);
        logs.drain();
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
    fn empty_tick_preserves_the_finder_selection_while_paused() {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let mut logs = Logs {
            ws_pending: Some(Arc::clone(&pending)),
            ..Logs::default()
        };
        set_capture(&logs, false, true);
        queue("first", &pending, &logs.control.0);
        queue("second", &pending, &logs.control.0);
        set_capture(&logs, true, true);
        logs.finder_snapshot();
        logs.scroll.set(0);
        logs.drain();
        assert_eq!(logs.scroll.get(), 0);
    }

    fn draw(logs: &Logs) {
        let monitor = MonitorView::default();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|frame| logs.render(frame, frame.area(), &mut (), true, &monitor))
            .unwrap();
    }

    #[test]
    fn finder_preserves_capture_state_on_open_confirm_and_cancel() {
        for paused in [false, true] {
            let pending = Arc::new(Mutex::new(Vec::new()));
            let mut logs = Logs {
                ws_pending: Some(Arc::clone(&pending)),
                ..Logs::default()
            };
            set_capture(&logs, false, true);
            queue("before finder", &pending, &logs.control.0);
            set_capture(&logs, paused, true);
            let (names, ids) = logs.finder_snapshot();
            assert_eq!(names.len(), 1);
            assert!(names[0].ends_with("before finder"));
            assert_eq!(logs.is_paused(), paused);

            queue("during finder", &pending, &logs.control.0);
            logs.drain();
            assert_eq!(logs.buffer.count(), if paused { 1 } else { 2 });
            logs.set_finder_target(Some(ids[0]));
            draw(&logs);
            assert_eq!(logs.scroll.get(), 0);
            assert_eq!(logs.is_paused(), paused);

            logs.set_finder_target(None);
            draw(&logs);
            assert_eq!(logs.scroll.get(), 0);
            assert_eq!(logs.is_paused(), paused);
        }
    }

    #[test]
    fn finder_tracks_duplicate_logs_through_overflow_until_render() {
        let mut logs = Logs::default();
        for _ in 0..LOG_BUFFER_SIZE {
            logs.buffer.push(LogEntry {
                type_: "info".into(),
                payload: "same message".into(),
                time: "same time".into(),
            });
        }
        let (_, ids) = logs.finder_snapshot();
        logs.set_finder_target(Some(ids[20]));
        // Simulate a Tick after the finder callback, before the next render.
        for _ in 0..10 {
            logs.buffer.push(LogEntry {
                type_: "info".into(),
                payload: "same message".into(),
                time: "same time".into(),
            });
        }
        draw(&logs);
        assert_eq!(logs.scroll.get(), 10);
        assert_eq!(logs.buffer.iter_with_ids().nth(10).unwrap().0, ids[20]);

        // An evicted target must not redirect the cursor to a replacement row.
        logs.set_finder_target(Some(ids[0]));
        draw(&logs);
        assert_eq!(logs.scroll.get(), 10);
    }

    #[test]
    fn finder_target_does_not_survive_clear_and_refill() {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let mut logs = Logs {
            ws_pending: Some(Arc::clone(&pending)),
            ..Logs::default()
        };
        set_capture(&logs, false, true);
        queue("old first", &pending, &logs.control.0);
        queue("old second", &pending, &logs.control.0);
        let (_, ids) = logs.finder_snapshot();
        logs.set_finder_target(Some(ids[1]));
        logs.buffer.clear();
        queue("new first", &pending, &logs.control.0);
        queue("new second", &pending, &logs.control.0);
        logs.drain();
        logs.scroll.set(0);
        draw(&logs);
        assert_eq!(logs.scroll.get(), 0);
        assert!(
            logs.buffer
                .iter_with_ids()
                .all(|(id, _)| !ids.contains(&id))
        );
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
}
