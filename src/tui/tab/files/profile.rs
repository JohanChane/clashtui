use std::collections::{HashMap, HashSet};

use ratatui::style::Style;

use super::*;
use crate::config::{CONFIG, CoreType, database::Profile as DbProfile, database::ProfileType};
use crate::profile::{self as file_profile, TrafficInfo};

pub(in crate::tui) fn default_bindings() -> DefaultBindings<Action> {
    DefaultBindings::new()
        .with_keys([
            (KeyCode::Left, Action::Switch),
            (KeyCode::Right, Action::Switch),
            (KeyCode::Char('h'), Action::Switch),
            (KeyCode::Char('l'), Action::Switch),
            (KeyCode::Down, Action::MoveDown),
            (KeyCode::Up, Action::MoveUp),
            (KeyCode::Char('j'), Action::MoveDown),
            (KeyCode::Char('k'), Action::MoveUp),
            (KeyCode::Enter, Action::Select),
            (KeyCode::Char('i'), Action::Import),
            (KeyCode::Char('D'), Action::Delete),
            (KeyCode::Char('e'), Action::Edit),
            (KeyCode::Char('p'), Action::Preview),
            (KeyCode::Char('u'), Action::Update),
            (KeyCode::Char('U'), Action::UpdateAll),
            (KeyCode::Char('/'), Action::Search),
            (KeyCode::Char('c'), Action::Check),
            (KeyCode::Char('f'), Action::FzfFind),
            (KeyCode::Char('G'), Action::GoBottom),
            (KeyCode::Char('P'), Action::ToggleNoPp),
            (KeyCode::Char('O'), Action::ToggleUpdateWithProxy),
            (KeyCode::Char('n'), Action::Traffic),
        ])
        .with_chords(KeyCode::Char('g'), [(KeyCode::Char('g'), Action::GoTop)])
        .with_chords(
            KeyCode::Char('y'),
            [
                (KeyCode::Char('s'), Action::CopySubscription),
                (KeyCode::Char('p'), Action::CopyPath),
            ],
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(in crate::tui) enum Action {
    CopySubscription,
    CopyPath,
    Switch,
    MoveUp,
    MoveDown,
    Select,
    GoTop,
    GoBottom,
    Import,
    Delete,
    Edit,
    Preview,
    Update,
    UpdateAll,
    Search,
    Check,
    FzfFind,
    ToggleNoPp,
    ToggleUpdateWithProxy,
    Traffic,
}

impl Document for Action {
    fn get_doc(&self) -> &'static str {
        use crate::tui::key::consts::*;
        match self {
            Self::CopySubscription => "Copy subscription URL",
            Self::CopyPath => "Copy profile path",
            Self::Switch => "Switch panel",
            Self::MoveUp => MOVE_UP,
            Self::MoveDown => MOVE_DOWN,
            Self::Select => "Select",
            Self::GoTop => GO_TOP,
            Self::GoBottom => GO_BOTTOM,
            Self::Import => "Import (URL or file)",
            Self::Delete => "Delete",
            Self::Edit => "Edit",
            Self::Preview => "Preview",
            Self::Update => "Update",
            Self::UpdateAll => "Update all",
            Self::Search => FILTER,
            Self::Check => "Check config",
            Self::FzfFind => "Find profile",
            Self::ToggleNoPp => "Toggle no proxy-provider",
            Self::ToggleUpdateWithProxy => "Toggle update with proxy",
            Self::Traffic => "Show traffic",
        }
    }
}

struct ProfileRow {
    name: String,
    summary: String,
}

impl AsRef<str> for ProfileRow {
    fn as_ref(&self) -> &str {
        &self.name
    }
}

fn display_duration(t: std::time::Duration) -> String {
    use std::time::Duration;
    if t < Duration::from_secs(60) {
        "just now".to_owned()
    } else if t < Duration::from_secs(3600) {
        format!("{} mins ago", t.as_secs() / 60)
    } else if t < Duration::from_secs(3600 * 24) {
        format!("{} hours ago", t.as_secs() / 3600)
    } else {
        format!("{} days ago", t.as_secs() / (3600 * 24))
    }
}

fn list_profiles_with_summary() -> Vec<ProfileRow> {
    let mut rows: Vec<ProfileRow> = CONFIG
        .profiles_for_core()
        .into_iter()
        .map(|pf| {
            let is_singbox = pf.core == CoreType::Singbox;
            let domain = match &pf.kind {
                ProfileType::File => "local import".to_owned(),
                ProfileType::Url(url) => crate::http::extract_domain(url)
                    .unwrap_or("unknown")
                    .to_owned(),
                ProfileType::Template { .. } => "template".to_owned(),
            };
            let mtime = pf
                .mtime_elapsed()
                .map(display_duration)
                .unwrap_or_else(|| "Unknown".to_owned());
            let no_pp_str = if is_singbox {
                "N/A"
            } else if pf.no_pp {
                "nopp"
            } else {
                ""
            };
            let pxy_str = if pf.update_with_proxy { "proxy" } else { "" };
            ProfileRow {
                name: pf.name,
                summary: format!("{domain}|{mtime}|{no_pp_str}|{pxy_str}"),
            }
        })
        .collect();
    rows.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    rows
}

#[derive(Default)]
pub(super) struct Profile {
    rows: Vec<ProfileRow>,
    list: FilteredList<String>,
    updating: HashSet<String>,
    updating_since: Option<std::time::Instant>,
    traffic_cache: HashMap<String, TrafficInfo>,
}

impl Profile {
    fn visible_indices(&self) -> Vec<usize> {
        super::visible_indices(&self.rows, &self.list)
    }

    fn selected_name(&self, state: &ListState) -> Option<&str> {
        super::selected_name(&self.rows, &self.list, state)
    }

    fn reload_list(&mut self, cx: &mut EventCx<'_, Self>) {
        cx.spawn(async {
            let rows = list_profiles_with_summary();
            move |content: &mut Self| {
                content.rows = rows;
            }
        });
    }
}

async fn update_profile_in_bg(
    profile: DbProfile,
    with_proxy: bool,
    ui: UiTx,
) -> anyhow::Result<file_profile::ProfileUpdateReport> {
    let pf_for_update = profile.clone();
    let report = tokio::task::spawn_blocking(move || {
        file_profile::update_profile_files_with_traffic(&pf_for_update, with_proxy)
    })
    .await??;
    ui.emit(FileEvent::ProfilesChanged);
    if CONFIG
        .current_profile(profile.core)
        .is_some_and(|cur| cur.name == profile.name)
    {
        ui.emit(FileEvent::ActiveProfileUpdated(profile));
    }
    Ok(report)
}

impl Page for Profile {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "Profile";

    fn poll_scope(&self) -> PollScope {
        PollScope::None
    }

    fn is_animating(&self) -> bool {
        !self.updating.is_empty()
    }

    fn on_event(&mut self, event: &Event, cx: &mut EventCx<'_, Self>) {
        if matches!(
            event,
            Event::Init | Event::Shown | Event::File(FileEvent::ProfilesChanged)
        ) {
            self.reload_list(cx);
        }
    }

    fn on_action(
        &mut self,
        action: Self::Action,
        cx: &mut ActionCx<'_, Self>,
        state: &mut Self::State,
    ) {
        let ui = cx.ui().clone();
        match action {
            Action::CopySubscription
            | Action::CopyPath
            | Action::Select
            | Action::Edit
            | Action::Check => {
                use crate::scripts::ActionRequest;
                let selected = self.selected_name(state).map(str::to_owned);
                let commands = cx.commands();
                let result = (|| -> anyhow::Result<()> {
                    let name = selected.ok_or_else(|| anyhow::anyhow!("Nothing selected"))?;
                    let profile = CONFIG
                        .profile_for_core(&name)
                        .ok_or_else(|| anyhow::anyhow!("Profile no longer exists"))?;
                    let core = profile.core;
                    let path = profile.local_path();
                    match action {
                        Action::CopySubscription => commands.submit(
                            core,
                            ActionRequest::Copy(
                                file_profile::subscription_url(&profile.kind)?.to_owned(),
                            ),
                        ),
                        Action::CopyPath => {
                            commands.submit(core, ActionRequest::Copy(super::path_text(&path)))
                        }
                        Action::Select => commands.apply_profile(profile, true),
                        Action::Edit => commands.submit(core, ActionRequest::EditFile(path)),
                        Action::Check => commands.check_profile(profile),
                        _ => unreachable!(),
                    }
                })();
                if let Err(error) = result {
                    Confirm::err(&ui, format!("{error:#}"));
                }
            }
            Action::Switch => {}
            Action::MoveUp => {
                filter::move_list_cursor(state, self.visible_indices().len(), CursorMove::Up)
            }
            Action::MoveDown => {
                filter::move_list_cursor(state, self.visible_indices().len(), CursorMove::Down)
            }
            Action::GoTop => {
                filter::move_list_cursor(state, self.visible_indices().len(), CursorMove::First)
            }
            Action::GoBottom => {
                filter::move_list_cursor(state, self.visible_indices().len(), CursorMove::Last)
            }
            Action::Search => FilteredList::prompt_search(cx, |p| &mut p.list),
            Action::FzfFind => {
                let candidates = super::finder_candidates(&self.rows, &self.list);
                FilteredList::prompt_fzf(cx, "Find Profile", candidates, |p| &mut p.list);
            }
            Action::Import => cx.spawn_task(actions::import(ui)),
            Action::UpdateAll => {
                let names: Vec<String> = self.rows.iter().map(|r| r.name.clone()).collect();
                if !names.is_empty() {
                    self.updating_since
                        .get_or_insert_with(std::time::Instant::now);
                }
                for name in &names {
                    self.updating.insert(name.clone());
                }
                cx.spawn(actions::update_all(names, ui));
            }
            Action::Traffic => {
                let Some(name) = self.selected_name(state).map(str::to_owned) else {
                    return;
                };
                let cached = self.traffic_cache.clone();
                cx.spawn(actions::show_traffic(name, cached, ui));
            }
            Action::Delete => {
                let Some(name) = self.selected_name(state).map(str::to_owned) else {
                    return;
                };
                cx.spawn_task(actions::delete(name, ui));
            }
            Action::Preview => {
                let Some(name) = self.selected_name(state).map(str::to_owned) else {
                    return;
                };
                cx.spawn_task(actions::preview(name, ui));
            }
            Action::Update => {
                let Some(name) = self.selected_name(state).map(str::to_owned) else {
                    return;
                };
                self.updating_since
                    .get_or_insert_with(std::time::Instant::now);
                self.updating.insert(name.clone());
                cx.spawn(actions::update(name, ui));
            }
            Action::ToggleNoPp => {
                let Some(name) = self.selected_name(state).map(str::to_owned) else {
                    return;
                };
                cx.spawn_task(actions::toggle_no_pp(name, ui));
            }
            Action::ToggleUpdateWithProxy => {
                let Some(name) = self.selected_name(state).map(str::to_owned) else {
                    return;
                };
                cx.spawn_task(actions::toggle_update_with_proxy(name, ui));
            }
        }
    }

    fn render(
        &mut self,
        f: &mut Frame,
        area: Rect,
        state: &mut Self::State,
        is_focused: bool,
        cx: &RenderCx<'_>,
    ) {
        let visible = super::resolve_jump(&self.rows, &mut self.list, state);

        let theme = Theme::get();

        let block = Footer::new().filter(&self.list.filter).apply(
            Block::bordered()
                .style(theme.text)
                .border_style(if is_focused {
                    theme.border
                } else {
                    theme.muted
                })
                .title(Self::TITLE),
            cx.notice_active,
        );

        let current = CONFIG.current_profile_name(CONFIG.current_core());
        let spin = spinner_char(
            self.updating_since
                .map_or(0, |since| (since.elapsed().as_millis() / 100) as u8),
        );

        let iter = visible.iter().map(|&idx| {
            let row = &self.rows[idx];
            let value = &row.name;
            let extra = &row.summary;
            let is_current = current.as_deref() == Some(value.as_str());
            let mut spans = Vec::with_capacity(5);

            if self.updating.contains(value.as_str()) {
                spans.push(Span::styled(format!("{spin} "), theme.info));
            } else if is_current {
                spans.push(Span::styled("* ", theme.accent));
            } else {
                spans.push(Span::raw("  "));
            }

            spans.push(Span::styled(
                value.as_str(),
                if is_current { theme.accent } else { theme.text },
            ));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(extra.as_str(), theme.muted));

            ListItem::new(Line::from(spans))
        });
        let widget = List::from_iter(iter)
            .block(block)
            .style(theme.text)
            .highlight_style(if is_focused {
                theme.selection
            } else {
                Style::new()
            });
        f.render_stateful_widget(widget, area, state);
    }
}

mod actions {
    use super::*;

    pub(super) async fn import(ui: UiTx) {
        let Ok(name) = Input::new().with_title("Name".to_owned()).send(&ui).await else {
            return;
        };
        let Ok(source) = Input::new()
            .with_title("URL or File Path".to_owned())
            .send(&ui)
            .await
        else {
            return;
        };

        let core = CONFIG.current_core();
        match tokio::task::spawn_blocking(move || {
            file_profile::import_profile(core, &source, Some(&name), false)
        })
        .await
        {
            Ok(Ok(_)) => ui.emit(FileEvent::ProfilesChanged),
            Ok(Err(e)) => Confirm::err(&ui, e),
            Err(e) => Confirm::err(&ui, e),
        }
    }

    pub(super) async fn toggle_no_pp(name: String, ui: UiTx) {
        let Some(pf) = CONFIG.profile_for_core(&name) else {
            Confirm::err(&ui, "Profile not found");
            return;
        };
        if pf.core == crate::config::CoreType::Singbox {
            Confirm::err(
                &ui,
                "no_pp is not applicable for sing-box profiles (proxy-provider not supported)",
            );
            return;
        }
        match file_profile::toggle_no_pp(&name) {
            Ok(_) => ui.emit(FileEvent::ProfilesChanged),
            Err(e) => Confirm::err(&ui, e),
        }
    }

    pub(super) async fn toggle_update_with_proxy(name: String, ui: UiTx) {
        match file_profile::toggle_update_with_proxy(&name) {
            Ok(_) => ui.emit(FileEvent::ProfilesChanged),
            Err(e) => Confirm::err(&ui, e),
        }
    }

    pub(super) async fn delete(name: String, ui: UiTx) {
        if Confirm::title("Delete profile?".to_owned())
            .with_prompt(format!("Delete {name}?\nEnter to confirm, Esc to cancel"))
            .send(&ui)
            .await
            .is_err()
        {
            return;
        }
        let Some(pf) = CONFIG.profile_for_core(&name) else {
            return;
        };
        match file_profile::remove_profile(pf) {
            Ok(()) => ui.emit(FileEvent::ProfilesChanged),
            Err(e) => Confirm::err(&ui, e),
        }
    }

    pub(super) async fn preview(name: String, ui: UiTx) {
        let Some(pf) = CONFIG.profile_for_core(&name) else {
            Confirm::err(&ui, format!("Profile not found: {name}"));
            return;
        };
        let content = match std::fs::read_to_string(pf.local_path()) {
            Ok(c) => c,
            Err(e) => {
                Confirm::err(&ui, e);
                return;
            }
        };
        let header = pf
            .kind
            .get_domain()
            .unwrap_or_else(|| "Imported local file".to_owned());
        let body = if content.is_empty() {
            "Profile file is empty. Please update it."
        } else {
            content.as_str()
        };
        Confirm::title("Preview".to_owned())
            .with_prompt(format!("{header}\n\n{body}"))
            .send(&ui);
    }

    pub(super) async fn update(
        name: String,
        ui: UiTx,
    ) -> impl FnOnce(&mut Profile) + Send + 'static {
        let result = match CONFIG.profile_for_core(&name) {
            Some(pf) => {
                let with_proxy = pf.update_with_proxy;
                update_profile_in_bg(pf, with_proxy, ui.clone()).await
            }
            None => Err(anyhow::anyhow!("Profile no longer exists: {name}")),
        };

        move |content: &mut Profile| {
            content.updating.remove(&name);
            if content.updating.is_empty() {
                content.updating_since = None;
            }
            match result {
                Ok(report) => {
                    if let Some((url, info)) = report.traffic {
                        content.traffic_cache.insert(url, info);
                    }
                    let used_cache = report.resources.iter().any(|u| u.used_cache);
                    let mut msg = format!("Updated: {name}");
                    if !report.resources.is_empty() {
                        msg.push('\n');
                        msg.push_str(&file_profile::net_resource::format_net_updates(
                            &report.resources,
                        ));
                    }
                    let title = if used_cache {
                        "Updated (cached fallback)"
                    } else {
                        "Updated"
                    };
                    Confirm::title(title.to_owned()).with_prompt(msg).send(&ui);
                }
                Err(e) => Confirm::err(&ui, e),
            }
        }
    }

    pub(super) async fn update_all(
        names: Vec<String>,
        ui: UiTx,
    ) -> impl FnOnce(&mut Profile) + Send + 'static {
        let mut results = Vec::with_capacity(names.len());
        for name in &names {
            let result = match CONFIG.profile_for_core(name) {
                Some(pf) => {
                    let with_proxy = pf.update_with_proxy;
                    update_profile_in_bg(pf, with_proxy, ui.clone()).await
                }
                None => Err(anyhow::anyhow!("Profile no longer exists: {name}")),
            };
            results.push((name.clone(), result));
        }

        move |content: &mut Profile| {
            let mut msgs = Vec::with_capacity(results.len());
            let mut has_errors = false;
            let mut has_cache_warnings = false;
            for (name, result) in results {
                content.updating.remove(&name);
                match result {
                    Ok(report) => {
                        if let Some((url, info)) = report.traffic {
                            content.traffic_cache.insert(url, info);
                        }
                        if report.resources.iter().any(|u| u.used_cache) {
                            has_cache_warnings = true;
                        }
                        let mut msg = format!("Updated: {name}");
                        if !report.resources.is_empty() {
                            msg.push('\n');
                            msg.push_str(&file_profile::net_resource::format_net_updates(
                                &report.resources,
                            ));
                        }
                        msgs.push(msg);
                    }
                    Err(e) => {
                        has_errors = true;
                        msgs.push(format!("{name}: {e}"));
                    }
                }
            }
            if content.updating.is_empty() {
                content.updating_since = None;
            }
            let title = if has_errors {
                "Updated (some failed)"
            } else if has_cache_warnings {
                "All Updated (cached fallback)"
            } else {
                "All Updated"
            };
            Confirm::title(title.to_owned())
                .with_prompt(msgs.join("\n"))
                .send(&ui);
        }
    }

    pub(super) async fn show_traffic(
        name: String,
        cached_map: HashMap<String, TrafficInfo>,
        ui: UiTx,
    ) -> impl FnOnce(&mut Profile) + Send + 'static {
        let (lines, new_entries) = tokio::task::spawn_blocking(move || {
            file_profile::collect_profile_traffic(&name, &cached_map)
        })
        .await
        .unwrap_or_else(|_| (vec!["No traffic data available.".to_owned()], Vec::new()));

        Confirm::dismiss_any("Traffic".to_owned())
            .with_prompt(lines.join("\n"))
            .send(&ui);

        move |content: &mut Profile| {
            content.traffic_cache.extend(new_entries);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{TestUi, event::UiMsg};

    fn test_rows<const N: usize>(names: [&str; N]) -> Vec<ProfileRow> {
        names
            .into_iter()
            .map(|name| ProfileRow {
                name: name.to_owned(),
                summary: String::new(),
            })
            .collect()
    }

    #[test]
    fn display_duration_formats_past_elapsed_times() {
        use std::time::Duration;
        assert_eq!(display_duration(Duration::ZERO), "just now");
        assert_eq!(display_duration(Duration::from_secs(59)), "just now");
        assert_eq!(display_duration(Duration::from_secs(60)), "1 mins ago");
        assert_eq!(display_duration(Duration::from_secs(3599)), "59 mins ago");
        assert_eq!(display_duration(Duration::from_secs(3600)), "1 hours ago");
        assert_eq!(display_duration(Duration::from_secs(86399)), "23 hours ago");
        assert_eq!(display_duration(Duration::from_secs(86400)), "1 days ago");
        assert_eq!(
            display_duration(Duration::from_secs(86400 * 5)),
            "5 days ago"
        );
    }

    #[test]
    fn copy_selection_matches_filtered_display_and_clamps_cursor() {
        let mut profile = Profile {
            rows: test_rows(["first", "Selected", "last"]),
            ..Default::default()
        };
        profile.list.filter.set("selected");
        let state = ListState::default().with_selected(Some(99));
        assert_eq!(profile.selected_name(&state), Some("Selected"));
        profile.list.filter.set("no matches");
        assert!(profile.selected_name(&state).is_none());
        profile.list.filter.clear();
        assert!(profile.selected_name(&ListState::default()).is_none());
        assert_eq!(profile.selected_name(&state), Some("last"));
    }

    #[test]
    fn filtered_navigation_stays_within_visible_profiles() {
        let mut profile = Profile {
            rows: test_rows(["alpha", "beta-1", "gamma", "BETA-2"]),
            ..Default::default()
        };
        profile.list.filter.set("beta");
        let mut state = ListState::default().with_selected(Some(0));
        assert_eq!(profile.selected_name(&state), Some("beta-1"));

        let len = profile.visible_indices().len();
        filter::move_list_cursor(&mut state, len, CursorMove::Down);
        assert_eq!(state.selected(), Some(1));
        assert_eq!(profile.selected_name(&state), Some("BETA-2"));
        filter::move_list_cursor(&mut state, len, CursorMove::Down);
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn filtered_finder_scopes_profiles_preserves_filter_and_allows_reopening_search_when_empty() {
        crate::test_support::block_on(async {
            let mut profile = Profile {
                rows: test_rows(["alpha", "HK-01", "beta", "hk-02"]),
                list: FilteredList {
                    filter: Filter::new("hk"),
                    jump_target: None,
                },
                ..Default::default()
            };
            let (names, _): (Vec<_>, Vec<_>) =
                super::super::finder_candidates(&profile.rows, &profile.list)
                    .into_iter()
                    .unzip();
            assert_eq!(names, vec!["HK-01", "hk-02"]);

            let mut state = ListState::default().with_selected(Some(0));
            profile.list.jump_target = Some("hk-02".into());
            let visible = super::super::resolve_jump(&profile.rows, &mut profile.list, &mut state);
            assert_eq!(visible, vec![1, 3]);
            assert_eq!(profile.list.filter.raw(), "hk");
            assert_eq!(state.selected(), Some(1));
            assert_eq!(profile.selected_name(&state), Some("hk-02"));

            // When no profiles match the active filter, reopening Search ("/") still pushes the Filter popup.
            profile.list.filter.set("nonexistent");
            let mut ui = TestUi::new();
            let mut host = Host::new(profile, ui.tx, MonitorView::default());
            host.handle_action(Action::Search, &mut ui.commands);
            let msg = tokio::time::timeout(std::time::Duration::from_millis(100), ui.rx.recv())
                .await
                .expect("Filter popup should open even when zero profiles match")
                .unwrap();
            assert!(matches!(msg, UiMsg::Popup(_)));
        });
    }
}
