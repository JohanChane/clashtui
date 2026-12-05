use super::dev::*;
use crate::functions::restful::connection::{self, Conn};
use ratatui::widgets::{Cell, Row, Table, TableState};
use std::collections::HashMap;
use std::time::Duration;

newtype_tab!(ConnectionsTab(Connections), Connections);

key_map!(
    Connections,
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
        ])
        .with_chords(KeyCode::Char('g'), [(KeyCode::Char('g'), Action::GoTop)])
        .with_chords(
            KeyCode::Char('d'),
            [(KeyCode::Char('d'), Action::Terminate)]
        )
        .with_chords(
            KeyCode::Char('a'),
            [(KeyCode::Char('c'), Action::TerminateAll)]
        )
        .with_chords(
            KeyCode::Char('s'),
            [
                (KeyCode::Char('h'), Action::SortBy(SortColumn::Host)),
                (KeyCode::Char('l'), Action::SortBy(SortColumn::Rule)),
                (KeyCode::Char('c'), Action::SortBy(SortColumn::Chains)),
                (KeyCode::Char('n'), Action::SortBy(SortColumn::Download)),
                (KeyCode::Char('u'), Action::SortBy(SortColumn::Upload)),
                (KeyCode::Char('d'), Action::SortBy(SortColumn::DlSpeed)),
                (KeyCode::Char('s'), Action::SortBy(SortColumn::UlSpeed)),
                (KeyCode::Char('r'), Action::ResetSort),
            ]
        )
);

#[derive_aliases::derive(..Action, Debug)]
pub(in crate::tui) enum Action {
    MoveUp,
    MoveDown,
    GoTop,
    GoBottom,
    Terminate,
    TerminateAll,
    ResetSort,
    Search,
    TogglePause,
    FzfFind,
    #[serde(untagged)]
    SortBy(SortColumn),
}

impl Document for Action {
    fn get_doc(&self) -> &'static str {
        use crate::tui::key::consts::*;
        match self {
            Self::MoveUp => MOVE_UP,
            Self::MoveDown => MOVE_DOWN,
            Self::GoTop => GO_TOP,
            Self::GoBottom => GO_BOTTOM,
            Self::Terminate => "Close",
            Self::TerminateAll => "Close all",
            Self::SortBy(col) => match col {
                SortColumn::Host => "Sort by Host",
                SortColumn::Rule => "Sort by Rule",
                SortColumn::Chains => "Sort by Chains",
                SortColumn::Download => "Sort by Download",
                SortColumn::Upload => "Sort by Upload",
                SortColumn::DlSpeed => "Sort by Dl Speed",
                SortColumn::UlSpeed => "Sort by Ul Speed",
            },
            Self::ResetSort => "Reset Sort",
            Self::Search => FILTER,
            Self::TogglePause => PAUSE,
            Self::FzfFind => "Find",
        }
    }
}

#[derive_aliases::derive(..Action, Debug)]
pub(in crate::tui) enum SortColumn {
    #[serde(rename = "SortByHost")]
    Host,
    #[serde(rename = "SortByRule")]
    Rule,
    #[serde(rename = "SortByChains")]
    Chains,
    #[serde(rename = "SortByDownload")]
    Download,
    #[serde(rename = "SortByUpload")]
    Upload,
    #[serde(rename = "SortByDlSpeed")]
    DlSpeed,
    #[serde(rename = "SortByUlSpeed")]
    UlSpeed,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum SortDirection {
    #[default]
    Descending,
    Ascending,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct SortState {
    column: Option<SortColumn>,
    direction: SortDirection,
}

struct DisplayRow {
    orig_idx: usize,
    host: String,
    rule: String,
    chains: String,
    download: u64,
    upload: u64,
    dl_speed: u64,
    ul_speed: u64,
    id: String,
}

#[derive(Default)]
struct Connections {
    conns: Vec<Conn>,
    display_rows: Vec<DisplayRow>,
    jump_target: Option<String>,
    error: Option<String>,
    last_bytes: HashMap<String, (u64, u64)>,
    sort_state: SortState,
    filter: Filter,
    paused: bool,
}

fn human_speed(bytes_per_sec: u64) -> String {
    format!("{}/s", human_bytes(bytes_per_sec))
}

fn sample_speeds(conns: &[Conn], last_bytes: &mut HashMap<String, (u64, u64)>) -> Vec<(u64, u64)> {
    let mut next_bytes = HashMap::with_capacity(conns.len());
    let speeds = conns
        .iter()
        .map(|c| {
            let prev = last_bytes
                .get(&c.id)
                .copied()
                .unwrap_or((c.download, c.upload));
            let dl_speed = c.download.saturating_sub(prev.0);
            let ul_speed = c.upload.saturating_sub(prev.1);
            next_bytes.insert(c.id.clone(), (c.download, c.upload));
            (dl_speed, ul_speed)
        })
        .collect();
    *last_bytes = next_bytes;
    speeds
}

fn build_display_rows(conns: &[Conn], speeds: &[(u64, u64)]) -> Vec<DisplayRow> {
    conns
        .iter()
        .enumerate()
        .map(|(orig_idx, c)| {
            let host = c.metadata.host.clone();
            let port = &c.metadata.destination_port;
            let host_display = if host.is_empty() {
                if let Some(ref ip) = c.metadata.destination_ip {
                    if !port.is_empty() && port != "0" {
                        format!("{ip}:{port}")
                    } else {
                        ip.clone()
                    }
                } else {
                    c.metadata.remote_destination.clone()
                }
            } else if !port.is_empty() && port != "0" {
                format!("{host}:{port}")
            } else {
                host
            };

            let rule = c.rule.as_deref().unwrap_or("-");
            let chains = {
                let mut rev: Vec<&str> = c.chains.iter().map(|s| s.as_str()).collect();
                rev.reverse();
                if rev.is_empty() {
                    "-".to_owned()
                } else {
                    rev.join(" > ")
                }
            };

            let (dl_speed, ul_speed) = speeds.get(orig_idx).copied().unwrap_or((0, 0));

            DisplayRow {
                orig_idx,
                host: host_display,
                rule: rule.to_owned(),
                chains,
                download: c.download,
                upload: c.upload,
                dl_speed,
                ul_speed,
                id: c.id.clone(),
            }
        })
        .collect()
}

const HOST_COL: &str = "Host";
const RULE_COL: &str = "Rule";
const CHAINS_COL: &str = "Chains";
const DL_COL: &str = "Download";
const UL_COL: &str = "Upload";
const DLSPD_COL: &str = "DL Speed";
const ULSPD_COL: &str = "UL Speed";

fn sort_header(sort_state: SortState, column: SortColumn, base: &str) -> String {
    if sort_state.column == Some(column) {
        let arrow = if sort_state.direction == SortDirection::Descending {
            "▼"
        } else {
            "▲"
        };
        format!("{base} {arrow}")
    } else {
        base.to_owned()
    }
}

impl Page for Connections {
    type Action = Action;
    type State = TableState;
    const TITLE: &str = "Connections";
    const TICK: Option<Duration> = Some(Duration::from_secs(1));

    fn tick_enabled(&self, monitor: &MonitorView) -> bool {
        !self.paused && monitor.status().ready().is_ok()
    }

    fn on_event(&mut self, event: &Event, cx: &mut EventCx<'_, Self>) {
        match event {
            Event::Tick if self.paused => {}
            Event::Shown
            | Event::Tick
            | Event::Core(CoreEvent::StatusChanged(_) | CoreEvent::ConnectionsClosed) => {
                self.reload(cx)
            }
            _ => {}
        }
    }

    fn on_action(&mut self, action: Action, cx: &mut ActionCx<'_, Self>, state: &mut Self::State) {
        match action {
            Action::MoveUp => {
                let len = self.visible_indices().len();
                filter::move_table_cursor(state, len, CursorMove::Up);
            }
            Action::MoveDown => {
                let len = self.visible_indices().len();
                filter::move_table_cursor(state, len, CursorMove::Down);
            }
            Action::GoTop => {
                let len = self.visible_indices().len();
                filter::move_table_cursor(state, len, CursorMove::First);
            }
            Action::GoBottom => {
                let len = self.visible_indices().len();
                filter::move_table_cursor(state, len, CursorMove::Last);
            }
            Action::Terminate => {
                let Some(display_row) = self.selected_row(state) else {
                    return;
                };
                let id = display_row.id.clone();
                async move {
                    let result = tokio::task::spawn_blocking(move || {
                        let _ = connection::terminate_connection(Some(id));
                        connection::get_connections()
                    })
                    .await
                    .unwrap();
                    let info = tri!(result, or_cancel);
                    wrapper(move |content: &mut Connections| {
                        content.replace_after_terminate(info.connections.unwrap_or_default());
                    })
                }
                .spawn_at(cx);
            }
            Action::TerminateAll => {
                let visible = self.visible_indices();
                if visible.is_empty() {
                    return;
                }
                if !self.filter.is_active() {
                    let ui = cx.ui().clone();
                    async move {
                        let ui_bg = ui.clone();
                        tri!(
                            &ui,
                            tokio::task::spawn_blocking(move || ops::connections::close_all(
                                &ui_bg
                            ))
                            .await
                            .unwrap()
                        );
                        do_nothing()
                    }
                    .spawn_at(cx);
                } else {
                    let ids: Vec<String> = visible
                        .into_iter()
                        .map(|idx| self.display_rows[idx].id.clone())
                        .collect();
                    async move {
                        let result = tokio::task::spawn_blocking(move || {
                            for id in &ids {
                                let _ = connection::terminate_connection(Some(id.clone()));
                            }
                            connection::get_connections()
                        })
                        .await
                        .unwrap();
                        let info = tri!(result, or_cancel);
                        wrapper(move |content: &mut Connections| {
                            content.replace_after_terminate(info.connections.unwrap_or_default());
                        })
                    }
                    .spawn_at(cx);
                }
            }
            Action::SortBy(col) => self.toggle_sort(col),
            Action::ResetSort => {
                self.sort_state = SortState::default();
                self.apply_sort();
            }
            Action::Search => {
                let ui = cx.ui().clone();
                async move {
                    let filter = tri!(Input::prompt_filter(&ui).await, or_cancel);
                    wrapper(move |content: &mut Connections| {
                        content.filter = filter;
                    })
                }
                .spawn_at(cx);
            }
            Action::TogglePause => {
                self.paused = !self.paused;
            }
            Action::FzfFind => {
                let (names, ids) = self.finder_snapshot();
                let ui = cx.ui().clone();
                async move {
                    let selected = FzfFinder::new(names)
                        .with_title("Find Connection")
                        .send(&ui)
                        .await
                        .unwrap_or_default();
                    wrapper(move |content: &mut Connections| {
                        if let Some(id) = selected.and_then(|pos| ids.get(pos)) {
                            content.jump_target = Some(id.clone());
                        }
                    })
                }
                .spawn_at(cx);
            }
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
        let visible = self.visible_indices();
        self.apply_finder_target(&visible, state);
        filter::clamp_table_state(state, visible.len());

        let theme = Theme::get();
        let section = theme.section("connections");
        let base_block = Block::bordered()
            .border_style(section.border)
            .title(Self::TITLE);

        if !self.error.as_deref().unwrap_or("").is_empty() && self.display_rows.is_empty() {
            let block = Footer::new()
                .filter(&self.filter)
                .paused(self.paused)
                .apply(base_block, cx.notice_active);
            let widget =
                ratatui::widgets::Paragraph::new(self.error.as_deref().unwrap_or("")).block(block);
            f.render_widget(widget, area);
            return;
        }

        let sort_indicator = if let Some(col) = self.sort_state.column {
            let dir = if self.sort_state.direction == SortDirection::Descending {
                "▼"
            } else {
                "▲"
            };
            let name = match col {
                SortColumn::Host => "Host",
                SortColumn::Rule => "Rule",
                SortColumn::Chains => "Chains",
                SortColumn::Download => "Dn",
                SortColumn::Upload => "Up",
                SortColumn::DlSpeed => "DL",
                SortColumn::UlSpeed => "UL",
            };
            format!(" ({name} {dir})")
        } else {
            String::new()
        };

        let rows: Vec<Row> = visible
            .iter()
            .map(|&idx| {
                let r = &self.display_rows[idx];
                Row::new(vec![
                    Cell::from(r.host.as_str()),
                    Cell::from(r.rule.as_str()),
                    Cell::from(r.chains.as_str()),
                    Cell::from(human_bytes(r.download)),
                    Cell::from(human_bytes(r.upload)),
                    Cell::from(human_speed(r.dl_speed)),
                    Cell::from(human_speed(r.ul_speed)),
                ])
                .height(1)
            })
            .collect();

        let count_text = if self.filter.is_active() {
            format!(
                "{}/{} conns{}",
                visible.len(),
                self.display_rows.len(),
                sort_indicator
            )
        } else {
            format!("{} conns{}", self.display_rows.len(), sort_indicator)
        };

        let block = Footer::new()
            .filter(&self.filter)
            .paused(self.paused)
            .right_text(count_text)
            .apply(base_block, cx.notice_active);

        let header_style = section.border;
        let header_cells = [
            sort_header(self.sort_state, SortColumn::Host, HOST_COL),
            sort_header(self.sort_state, SortColumn::Rule, RULE_COL),
            sort_header(self.sort_state, SortColumn::Chains, CHAINS_COL),
            sort_header(self.sort_state, SortColumn::Download, DL_COL),
            sort_header(self.sort_state, SortColumn::Upload, UL_COL),
            sort_header(self.sort_state, SortColumn::DlSpeed, DLSPD_COL),
            sort_header(self.sort_state, SortColumn::UlSpeed, ULSPD_COL),
        ]
        .into_iter()
        .map(|h| Cell::from(h).style(header_style));

        let header = Row::new(header_cells).height(1);

        let widths = [
            ratatui::prelude::Constraint::Min(30),
            ratatui::prelude::Constraint::Max(15),
            ratatui::prelude::Constraint::Min(15),
            ratatui::prelude::Constraint::Max(10),
            ratatui::prelude::Constraint::Max(10),
            ratatui::prelude::Constraint::Max(10),
            ratatui::prelude::Constraint::Max(10),
        ];

        let table = Table::new(rows, widths)
            .header(header)
            .block(block)
            .row_highlight_style(section.highlight);

        f.render_stateful_widget(table, area, state);
    }
}

impl Connections {
    fn visible_indices(&self) -> Vec<usize> {
        filter::visible_indices(&self.display_rows, |r| {
            self.filter.matches_any([
                r.host.as_str(),
                r.rule.as_str(),
                r.chains.as_str(),
                r.id.as_str(),
            ])
        })
    }

    fn finder_snapshot(&self) -> (Vec<String>, Vec<String>) {
        self.visible_indices()
            .into_iter()
            .map(|idx| {
                let r = &self.display_rows[idx];
                (
                    format!("{} | {} | {}", r.host, r.rule, r.chains),
                    r.id.clone(),
                )
            })
            .unzip()
    }

    fn selected_row(&self, state: &TableState) -> Option<&DisplayRow> {
        let visible = self.visible_indices();
        filter::selected_visible_index(state.selected(), &visible)
            .and_then(|idx| self.display_rows.get(idx))
    }

    fn apply_finder_target(&mut self, visible: &[usize], state: &mut TableState) {
        // Resolve after all callbacks, immediately before rendering the current list.
        if let Some(id) = self.jump_target.take() {
            let found = self
                .display_rows
                .iter()
                .position(|row| row.id == id)
                .and_then(|src| filter::visible_position(visible, src));
            state.select(found);
        }
    }

    fn reload(&mut self, cx: &mut EventCx<'_, Self>) {
        if let Err(reason) = cx.monitor().status().ready() {
            self.conns.clear();
            self.display_rows.clear();
            self.last_bytes.clear();
            self.error = Some(reason);
            return;
        }
        async {
            let info = tri!(
                tokio::task::spawn_blocking(connection::get_connections)
                    .await
                    .unwrap(),
                or_set
            );
            wrapper(|content: &mut Self| {
                content.update_snapshot(info.connections.unwrap_or_default());
            })
        }
        .spawn_at(cx);
    }

    fn update_snapshot(&mut self, conns: Vec<Conn>) {
        let speeds = sample_speeds(&conns, &mut self.last_bytes);
        self.conns = conns;
        self.error = None;
        self.rebuild_display_rows(&speeds);
    }

    fn replace_after_terminate(&mut self, conns: Vec<Conn>) {
        let prev_speeds: HashMap<String, (u64, u64)> = self
            .display_rows
            .iter()
            .map(|r| (r.id.clone(), (r.dl_speed, r.ul_speed)))
            .collect();
        let active_ids: std::collections::HashSet<&str> =
            conns.iter().map(|c| c.id.as_str()).collect();
        self.last_bytes
            .retain(|id, _| active_ids.contains(id.as_str()));
        let speeds: Vec<(u64, u64)> = conns
            .iter()
            .map(|c| prev_speeds.get(&c.id).copied().unwrap_or((0, 0)))
            .collect();
        self.conns = conns;
        self.error = None;
        self.rebuild_display_rows(&speeds);
    }

    fn rebuild_display_rows(&mut self, speeds: &[(u64, u64)]) {
        self.display_rows = build_display_rows(&self.conns, speeds);
        self.apply_sort();
    }

    fn toggle_sort(&mut self, column: SortColumn) {
        if self.sort_state.column == Some(column) {
            match self.sort_state.direction {
                SortDirection::Descending => self.sort_state.direction = SortDirection::Ascending,
                SortDirection::Ascending => self.sort_state = SortState::default(),
            }
        } else {
            self.sort_state = SortState {
                column: Some(column),
                direction: SortDirection::Descending,
            };
        }
        self.apply_sort();
    }

    fn apply_sort(&mut self) {
        let Some(column) = self.sort_state.column else {
            self.display_rows.sort_by_key(|r| r.orig_idx);
            return;
        };
        let descending = self.sort_state.direction == SortDirection::Descending;
        match column {
            SortColumn::Host => {
                if descending {
                    self.display_rows.sort_by(|a, b| b.host.cmp(&a.host));
                } else {
                    self.display_rows.sort_by(|a, b| a.host.cmp(&b.host));
                }
            }
            SortColumn::Rule => {
                if descending {
                    self.display_rows.sort_by(|a, b| b.rule.cmp(&a.rule));
                } else {
                    self.display_rows.sort_by(|a, b| a.rule.cmp(&b.rule));
                }
            }
            SortColumn::Chains => {
                if descending {
                    self.display_rows.sort_by(|a, b| b.chains.cmp(&a.chains));
                } else {
                    self.display_rows.sort_by(|a, b| a.chains.cmp(&b.chains));
                }
            }
            SortColumn::Download => {
                if descending {
                    self.display_rows
                        .sort_by_key(|a| std::cmp::Reverse(a.download));
                } else {
                    self.display_rows.sort_by_key(|a| a.download);
                }
            }
            SortColumn::Upload => {
                if descending {
                    self.display_rows
                        .sort_by_key(|a| std::cmp::Reverse(a.upload));
                } else {
                    self.display_rows.sort_by_key(|a| a.upload);
                }
            }
            SortColumn::DlSpeed => {
                if descending {
                    self.display_rows
                        .sort_by_key(|a| std::cmp::Reverse(a.dl_speed));
                } else {
                    self.display_rows.sort_by_key(|a| a.dl_speed);
                }
            }
            SortColumn::UlSpeed => {
                if descending {
                    self.display_rows
                        .sort_by_key(|a| std::cmp::Reverse(a.ul_speed));
                } else {
                    self.display_rows.sort_by_key(|a| a.ul_speed);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::restful::connection::ConnMetaData;
    use ratatui::{Terminal, backend::TestBackend};

    fn row(id: &str) -> DisplayRow {
        DisplayRow {
            orig_idx: 0,
            id: id.into(),
            host: "same host".into(),
            rule: String::new(),
            chains: String::new(),
            download: 0,
            upload: 0,
            dl_speed: 0,
            ul_speed: 0,
        }
    }

    fn conn(id: &str, host: &str, download: u64, upload: u64) -> Conn {
        Conn {
            id: id.into(),
            metadata: ConnMetaData {
                host: host.into(),
                remote_destination: String::new(),
                destination_port: "443".into(),
                destination_ip: None,
            },
            upload,
            download,
            chains: vec!["DIRECT".into()],
            rule: Some("Match".into()),
        }
    }

    #[test]
    fn finder_selection_tracks_connection_identity_after_refresh() {
        let mut content = Connections {
            display_rows: vec![row("first"), row("second")],
            ..Connections::default()
        };
        let mut state = TableState::default();
        let selected_id = content.display_rows[0].id.clone();
        content.jump_target = Some(selected_id.clone());
        content.display_rows.swap(0, 1);
        let visible = content.visible_indices();
        content.apply_finder_target(&visible, &mut state);
        assert_eq!(state.selected(), Some(1));

        content.jump_target = Some(selected_id);
        content.display_rows.pop();
        let visible = content.visible_indices();
        content.apply_finder_target(&visible, &mut state);
        assert_eq!(state.selected(), None);
    }

    #[test]
    fn filtered_finder_scopes_candidates_preserves_filter_and_selects_visible_row() {
        let mut r0 = row("c0");
        r0.host = "other.example:443".into();
        let mut r1 = row("c1");
        r1.host = "API.GitHub.com:443".into();
        let mut r2 = row("c2");
        r2.host = "other2.example:80".into();
        let mut r3 = row("c3");
        r3.host = "raw.github.com:443".into();

        let mut content = Connections {
            display_rows: vec![r0, r1, r2, r3],
            filter: Filter::new("github"),
            ..Connections::default()
        };
        let (names, ids) = content.finder_snapshot();
        assert_eq!(ids, vec!["c1", "c3"]);
        assert_eq!(names.len(), 2);

        let mut state = TableState::default();
        content.jump_target = Some(ids[1].clone());
        let visible = content.visible_indices();
        content.apply_finder_target(&visible, &mut state);
        assert_eq!(content.filter.raw(), "github");
        assert_eq!(state.selected(), Some(1));
        assert_eq!(
            content.selected_row(&state).map(|r| r.id.as_str()),
            Some("c3")
        );
    }

    #[test]
    fn filtered_selection_targets_visible_connection_and_preserves_scroll_offset() {
        let mut content = Connections::default();
        content.update_snapshot(
            (0..20)
                .map(|i| {
                    let host = if i == 3 || i == 15 {
                        format!("Target-{i}.example.com")
                    } else {
                        format!("other-{i}.example.com")
                    };
                    conn(&format!("id-{i}"), &host, i as u64, 0)
                })
                .collect(),
        );
        content.filter.set("target");
        let mut state = TableState::default().with_selected(Some(0));
        assert_eq!(
            content.selected_row(&state).map(|r| r.id.as_str()),
            Some("id-3")
        );
        let len = content.visible_indices().len();
        filter::move_table_cursor(&mut state, len, CursorMove::Down);
        assert_eq!(state.selected(), Some(1));
        assert_eq!(
            content.selected_row(&state).map(|r| r.id.as_str()),
            Some("id-15")
        );

        // Clear filter and scroll past the first screen: TableState offset stays persisted.
        content.filter.clear();
        state.select(Some(19));
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal = Terminal::new(TestBackend::new(80, 8)).unwrap();
        terminal
            .draw(|f| content.render(f, f.area(), &mut state, true, &cx))
            .unwrap();
        let offset_at_bottom = state.offset();
        assert!(offset_at_bottom > 0);

        filter::move_table_cursor(&mut state, content.display_rows.len(), CursorMove::Up);
        terminal
            .draw(|f| content.render(f, f.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(state.selected(), Some(18));
        assert_eq!(state.offset(), offset_at_bottom);
    }

    #[test]
    fn snapshot_evicts_closed_ids_and_sorting_preserves_speeds() {
        let mut content = Connections::default();
        content.update_snapshot(vec![
            conn("b", "b.example.com", 100, 50),
            conn("a", "a.example.com", 200, 80),
        ]);
        assert_eq!(content.last_bytes.len(), 2);

        // Next tick: "b" grew, "a" closed, "c" opened.
        content.update_snapshot(vec![
            conn("b", "b.example.com", 350, 90),
            conn("c", "c.example.com", 500, 100),
        ]);
        assert_eq!(content.last_bytes.len(), 2);
        assert!(!content.last_bytes.contains_key("a"));
        assert_eq!(content.display_rows[0].dl_speed, 250);
        assert_eq!(content.display_rows[0].ul_speed, 40);
        assert_eq!(content.display_rows[1].dl_speed, 0);

        // Sorting and resetting sort must neither mutate last_bytes nor zero out speeds.
        let snapshot_bytes = content.last_bytes.clone();
        content.toggle_sort(SortColumn::Host); // Descending: c, b
        assert_eq!(content.display_rows[0].id, "c");
        assert_eq!(content.display_rows[1].id, "b");
        assert_eq!(content.display_rows[1].dl_speed, 250);
        content.toggle_sort(SortColumn::Host); // Ascending: b, c
        assert_eq!(content.display_rows[0].id, "b");
        assert_eq!(content.display_rows[0].dl_speed, 250);
        content.sort_state = SortState::default();
        content.apply_sort();
        assert_eq!(content.display_rows[0].id, "b");
        assert_eq!(content.display_rows[1].id, "c");
        assert_eq!(content.last_bytes, snapshot_bytes);

        // Offline reload clears last_bytes along with conns and display_rows.
        let monitor = MonitorView::default();
        assert!(monitor.status().ready().is_err());
        let mut host = crate::tui::page::Host::new(content, UiTx::noop(), monitor);
        host.deliver(&Event::Shown);
        assert!(host.page().last_bytes.is_empty());
        assert!(host.page().display_rows.is_empty());
    }

    #[test]
    fn footer_separates_reversed_badges_from_plain_count_and_handles_empty_error() {
        use ratatui::style::Modifier;

        let mut filter = Filter::default();
        filter.set("same");
        let mut content = Connections {
            display_rows: vec![row("1"), row("2")],
            filter,
            paused: true,
            sort_state: SortState {
                column: Some(SortColumn::DlSpeed),
                direction: SortDirection::Descending,
            },
            ..Connections::default()
        };
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut state = TableState::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 10)).unwrap();
        terminal
            .draw(|f| content.render(f, f.area(), &mut state, true, &cx))
            .unwrap();
        let buf = terminal.backend().buffer();
        let bottom = crate::test_support::buffer_row(&terminal, 9);
        assert!(
            bottom.ends_with("─  / same   PAUSED  2/2 conns (DL ▼) ┘"),
            "bottom: {bottom:?}"
        );
        let col = |needle: &str| bottom[..bottom.find(needle).unwrap()].chars().count() as u16;
        assert!(
            buf[(col(" / same "), 9)]
                .modifier
                .contains(Modifier::REVERSED)
        );
        assert!(
            buf[(col(" PAUSED "), 9)]
                .modifier
                .contains(Modifier::REVERSED)
        );
        assert!(
            !buf[(col("2/2 conns"), 9)]
                .modifier
                .contains(Modifier::REVERSED)
        );

        let mut err_filter = Filter::default();
        err_filter.set("api");
        let mut err_content = Connections {
            error: Some("Core is not running".into()),
            filter: err_filter,
            paused: true,
            ..Connections::default()
        };
        terminal
            .draw(|f| err_content.render(f, f.area(), &mut state, true, &cx))
            .unwrap();
        let bottom = crate::test_support::buffer_row(&terminal, 9);
        assert!(
            bottom.ends_with("─  / api   PAUSED  ┘"),
            "bottom: {bottom:?}"
        );
        assert!(!bottom.contains("conns"), "bottom: {bottom:?}");
    }
}
