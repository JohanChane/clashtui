use super::dev::*;
use crate::functions::restful::connection::{self, Conn};
use crate::tui::widget::footer::Footer;
use ratatui::widgets::{Cell, Row, Table};
use std::cell::Cell as SelectionCell;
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
    host: String,
    rule: String,
    chains: String,
    download: u64,
    upload: u64,
    dl_speed: u64,
    ul_speed: u64,
    id: String,
}

impl DisplayRow {
    fn matches_filter(&self, filter: Option<&str>) -> bool {
        filter.is_none_or(|pat| {
            self.host.contains(pat)
                || self.rule.contains(pat)
                || self.chains.contains(pat)
                || self.id.contains(pat)
        })
    }
}

#[derive(Default)]
struct Connections {
    conns: Vec<Conn>,
    display_rows: Vec<DisplayRow>,
    row: SelectionCell<Option<usize>>,
    jump_target: SelectionCell<Option<String>>,
    error: Option<String>,
    last_bytes: HashMap<String, (u64, u64)>,
    sort_state: SortState,
    filter: Option<String>,
    paused: bool,
}

fn human_speed(bytes_per_sec: u64) -> String {
    format!("{}/s", human_bytes(bytes_per_sec))
}

fn make_display_rows(
    conns: &[Conn],
    last_bytes: &mut HashMap<String, (u64, u64)>,
) -> Vec<DisplayRow> {
    conns
        .iter()
        .map(|c| {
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
            } else {
                if !port.is_empty() && port != "0" {
                    format!("{host}:{port}")
                } else {
                    host
                }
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

            let prev = last_bytes
                .get(&c.id)
                .copied()
                .unwrap_or((c.download, c.upload));
            let dl_speed = c.download.saturating_sub(prev.0);
            let ul_speed = c.upload.saturating_sub(prev.1);

            last_bytes.insert(c.id.clone(), (c.download, c.upload));

            DisplayRow {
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
    type State = ();
    const TITLE: &str = "Connections";
    const TICK: Option<Duration> = Some(Duration::from_secs(1));

    fn on_event(&mut self, event: &Event, cx: &mut Cx<Self>) {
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

    fn on_action(&mut self, action: Action, cx: &mut Cx<Self>, _state: &mut Self::State) {
        match action {
            Action::MoveUp => {
                let len = self.visible_rows().count();
                if let Some(r) = self.row.get() {
                    if r > 0 {
                        self.row.set(Some(r - 1));
                    }
                } else if len > 0 {
                    self.row.set(Some(len - 1));
                }
            }
            Action::MoveDown => {
                let len = self.visible_rows().count();
                if let Some(r) = self.row.get() {
                    if r + 1 < len {
                        self.row.set(Some(r + 1));
                    }
                } else if len > 0 {
                    self.row.set(Some(0));
                }
            }
            Action::GoTop => {
                if self.visible_rows().next().is_some() {
                    self.row.set(Some(0));
                }
            }
            Action::GoBottom => {
                let len = self.visible_rows().count();
                if len > 0 {
                    self.row.set(Some(len - 1));
                }
            }
            Action::Terminate => {
                let Some(row) = self.row.get() else { return };
                let Some(display_row) = self.visible_rows().nth(row) else {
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
                        content.conns = info.connections.unwrap_or_default();
                        content.error = None;
                        content.refresh_display_rows();
                    })
                }
                .spawn_at(cx);
            }
            Action::TerminateAll => {
                let (use_bulk, ids): (bool, Vec<String>) = if self.filter.is_some() {
                    (false, self.visible_rows().map(|r| r.id.clone()).collect())
                } else {
                    (true, Vec::new())
                };

                let count = if self.filter.is_some() {
                    ids.len()
                } else {
                    self.display_rows.len()
                };

                if count == 0 {
                    return;
                }

                if use_bulk {
                    async move {
                        tri!(
                            tokio::task::spawn_blocking(ops::connections::close_all)
                                .await
                                .unwrap()
                        );
                        do_nothing()
                    }
                    .spawn_at(cx);
                } else {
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
                            content.conns = info.connections.unwrap_or_default();
                            content.error = None;
                            content.refresh_display_rows();
                            content.row.set(None);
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
                async move {
                    let filter = tri!(
                        Input::new()
                            .with_title("Filter".to_owned())
                            .build_and_send()
                            .await,
                        or_cancel
                    );
                    wrapper(move |content: &mut Connections| {
                        content.filter = (!filter.is_empty()).then_some(filter);
                        content.clamp_row();
                    })
                }
                .spawn_at(cx);
            }
            Action::TogglePause => {
                self.paused = !self.paused;
            }
            Action::FzfFind => {
                let (names, ids) = self.finder_snapshot();
                async move {
                    let selected = FzfFinder::new(names)
                        .with_title("Find Connection")
                        .build_and_send()
                        .await
                        .unwrap_or_default();
                    wrapper(move |content: &mut Connections| {
                        if let Some(id) = selected.and_then(|pos| ids.get(pos)) {
                            content.jump_target.set(Some(id.clone()));
                        }
                    })
                }
                .spawn_at(cx);
            }
        }
    }

    fn render(&self, f: &mut Frame, area: Rect, _state: &mut Self::State, _focused: bool) {
        self.apply_finder_target();
        let theme = Theme::get();
        let section = theme.section("connections");
        let block = Block::bordered()
            .border_style(section.border)
            .title(Self::TITLE);

        let footer = Footer::new()
            .filter(self.filter.as_deref())
            .paused(self.paused);

        if !self.error.as_deref().unwrap_or("").is_empty() && self.display_rows.is_empty() {
            let widget = ratatui::widgets::Paragraph::new(self.error.as_deref().unwrap_or(""))
                .block(footer.apply(block));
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

        let rows: Vec<Row> = self
            .visible_rows()
            .map(|r| {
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

        let filtered_count = rows.len();
        let count_text = if self.filter.is_some() {
            format!(
                "{}/{} conns{}",
                filtered_count,
                self.display_rows.len(),
                sort_indicator
            )
        } else {
            format!("{} conns{}", self.display_rows.len(), sort_indicator)
        };

        if let Some(r) = self.row.get()
            && r >= rows.len()
        {
            self.row.set(rows.len().checked_sub(1));
        }

        let highlight_style = section.highlight;
        let table = Table::new(rows, widths)
            .header(header)
            .block(footer.status(count_text).apply(block))
            .row_highlight_style(highlight_style);

        if let Some(selected) = self.row.get() {
            f.render_stateful_widget(
                table,
                area,
                &mut ratatui::widgets::TableState::new()
                    .with_selected(Some(selected))
                    .with_offset(0),
            );
        } else {
            f.render_stateful_widget(
                table,
                area,
                &mut ratatui::widgets::TableState::default().with_offset(0),
            );
        }
    }
}

impl Connections {
    fn visible_rows(&self) -> impl Iterator<Item = &DisplayRow> {
        let filter = self.filter.as_deref();
        self.display_rows
            .iter()
            .filter(move |r| r.matches_filter(filter))
    }

    fn finder_snapshot(&self) -> (Vec<String>, Vec<String>) {
        self.visible_rows()
            .map(|r| {
                (
                    format!("{} | {} | {}", r.host, r.rule, r.chains),
                    r.id.clone(),
                )
            })
            .unzip()
    }

    fn clamp_row(&self) {
        let len = self.visible_rows().count();
        if len == 0 {
            self.row.set(None);
        } else if let Some(r) = self.row.get() {
            if r >= len {
                self.row.set(Some(len - 1));
            }
        } else {
            self.row.set(Some(0));
        }
    }

    fn apply_finder_target(&self) {
        // Resolve after all callbacks, immediately before rendering the current list.
        if let Some(id) = self.jump_target.take() {
            self.row
                .set(self.visible_rows().position(|row| row.id == id));
        }
    }

    fn reload(&mut self, cx: &mut Cx<Self>) {
        if let Err(reason) = monitor::status().ready() {
            self.conns.clear();
            self.display_rows.clear();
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
                let conns = info.connections.unwrap_or_default();
                content.conns = conns;
                content.error = None;
                content.refresh_display_rows();
            })
        }
        .spawn_at(cx);
    }

    fn refresh_display_rows(&mut self) {
        self.display_rows = make_display_rows(&self.conns, &mut self.last_bytes);
        // Store original order index in a separate field would be ideal,
        // but we can rebuild from conns on ResetSort since conns retains API order
        self.apply_sort();
        self.clamp_row();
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
            let orig_ids: Vec<String> = self.conns.iter().map(|c| c.id.clone()).collect();
            self.display_rows.sort_by_key(|r| {
                orig_ids
                    .iter()
                    .position(|id| *id == r.id)
                    .unwrap_or(usize::MAX)
            });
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

    fn row(id: &str) -> DisplayRow {
        DisplayRow {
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

    #[test]
    fn finder_selection_tracks_connection_identity_after_refresh() {
        let mut content = Connections {
            display_rows: vec![row("first"), row("second")],
            ..Connections::default()
        };
        let selected_id = content.display_rows[0].id.clone();
        content.jump_target.set(Some(selected_id.clone()));
        content.display_rows.swap(0, 1);
        content.apply_finder_target();
        assert_eq!(content.row.get(), Some(1));

        content.jump_target.set(Some(selected_id));
        content.display_rows.pop();
        content.apply_finder_target();
        assert_eq!(content.row.get(), None);
    }

    #[test]
    fn filtered_finder_scopes_candidates_preserves_filter_and_selects_visible_row() {
        let mut r0 = row("c0");
        r0.host = "other.example:443".into();
        let mut r1 = row("c1");
        r1.host = "api.github.com:443".into();
        let mut r2 = row("c2");
        r2.host = "other2.example:80".into();
        let mut r3 = row("c3");
        r3.host = "raw.github.com:443".into();

        let content = Connections {
            display_rows: vec![r0, r1, r2, r3],
            filter: Some("github".into()),
            ..Connections::default()
        };
        let (names, ids) = content.finder_snapshot();
        assert_eq!(ids, vec!["c1", "c3"]);
        assert_eq!(names.len(), 2);

        content.jump_target.set(Some(ids[1].clone()));
        content.apply_finder_target();
        assert_eq!(content.filter.as_deref(), Some("github"));
        assert_eq!(content.row.get(), Some(1));
    }

    #[test]
    fn footer_separates_reversed_badges_from_plain_count_and_handles_empty_error() {
        use ratatui::{Terminal, backend::TestBackend, style::Modifier};

        let content = Connections {
            display_rows: vec![row("1"), row("2")],
            filter: Some("same".into()),
            paused: true,
            sort_state: SortState {
                column: Some(SortColumn::DlSpeed),
                direction: SortDirection::Descending,
            },
            ..Connections::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(80, 10)).unwrap();
        terminal
            .draw(|f| content.render(f, f.area(), &mut (), true))
            .unwrap();
        let buf = terminal.backend().buffer();
        let bottom: String = (0..80).map(|x| buf[(x, 9)].symbol()).collect();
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

        let err_content = Connections {
            error: Some("Core is not running".into()),
            filter: Some("api".into()),
            paused: true,
            ..Connections::default()
        };
        terminal
            .draw(|f| err_content.render(f, f.area(), &mut (), true))
            .unwrap();
        let buf = terminal.backend().buffer();
        let bottom: String = (0..80).map(|x| buf[(x, 9)].symbol()).collect();
        assert!(
            bottom.ends_with("─  / api   PAUSED  ┘"),
            "bottom: {bottom:?}"
        );
        assert!(!bottom.contains("conns"), "bottom: {bottom:?}");
    }
}
