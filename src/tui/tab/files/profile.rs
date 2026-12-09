use crate::config::CONFIG;
use crate::http;
use crate::profile as file_profile;
use std::collections::{HashMap, HashSet};

use ratatui::style::Style;

use super::*;

/// Traffic usage info parsed from subscription-userinfo header.
#[derive(Debug, Clone, Default)]
pub struct TrafficInfo {
    pub upload: u64,
    pub download: u64,
    pub total: u64,
    pub expire: u64,
}

/// Parse subscription-userinfo header value into TrafficInfo.
/// Format: "upload=123; download=456; total=789; expire=1234567890"
fn parse_traffic_info(header_value: &str) -> TrafficInfo {
    let mut info = TrafficInfo::default();
    for part in header_value.split(';') {
        let part = part.trim();
        if let Some((key, value)) = part.split_once('=') {
            let value: u64 = value.trim().parse().unwrap_or(0);
            match key.trim() {
                "upload" => info.upload = value,
                "download" => info.download = value,
                "total" => info.total = value,
                "expire" => info.expire = value,
                _ => {}
            }
        }
    }
    info
}

fn traffic_percentage(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64 * 100.0).min(100.0)
    }
}

fn format_traffic_entry(name: &str, url: &str, info: &TrafficInfo) -> [String; 2] {
    let domain = http::extract_domain(url).unwrap_or(url);
    let used = info.upload + info.download;
    let total_str = if info.total == 0 {
        "unlimited".to_owned()
    } else {
        format!(
            "{} ({:.0}%)",
            human_bytes(info.total),
            traffic_percentage(used, info.total)
        )
    };
    [
        format!("[{name}] {domain}"),
        format!("  [Used: {} / {}]", human_bytes(used), total_str),
    ]
}

key_map!(
    Profile,
    Action,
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
            (KeyCode::Char('i'), Action::Operation(Operation::Import)),
            (KeyCode::Char('D'), Action::Operation(Operation::Delete)),
            (KeyCode::Char('e'), Action::Operation(Operation::Edit)),
            (KeyCode::Char('p'), Action::Operation(Operation::Preview)),
            (KeyCode::Char('u'), Action::Operation(Operation::Update)),
            (KeyCode::Char('U'), Action::Operation(Operation::UpdateAll)),
            (KeyCode::Char('/'), Action::Operation(Operation::Search)),
            (KeyCode::Char('c'), Action::Operation(Operation::Check)),
            (KeyCode::Char('f'), Action::Operation(Operation::FzfFind)),
            (KeyCode::Char('G'), Action::GoBottom),
            (KeyCode::Char('P'), Action::Operation(Operation::ToggleNoPp)),
            (
                KeyCode::Char('O'),
                Action::Operation(Operation::ToggleUpdateWithProxy)
            ),
            (KeyCode::Char('n'), Action::Operation(Operation::Traffic)),
        ])
        .with_chords(KeyCode::Char('g'), [(KeyCode::Char('g'), Action::GoTop)])
        .with_chords(
            KeyCode::Char('y'),
            [
                (KeyCode::Char('s'), Action::CopySubscription),
                (KeyCode::Char('p'), Action::CopyPath),
            ]
        )
);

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

    // Expose file operations as plain action names in user configuration.
    #[serde(untagged)]
    Operation(Operation),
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
            Self::Operation(Operation::Import) => "Import (URL or file)",
            Self::Operation(Operation::Delete) => "Delete",
            Self::Operation(Operation::Edit) => "Edit",
            Self::Operation(Operation::Preview) => "Preview",
            Self::Operation(Operation::Update) => "Update",
            Self::Operation(Operation::UpdateAll) => "Update all",
            Self::Operation(Operation::Search) => FILTER,
            Self::Operation(Operation::Check) => "Check config",
            Self::Operation(Operation::FzfFind) => "Find profile",
            Self::Operation(Operation::ToggleNoPp) => "Toggle no proxy-provider",
            Self::Operation(Operation::ToggleUpdateWithProxy) => "Toggle update with proxy",
            Self::Operation(Operation::Traffic) => "Show traffic",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(in crate::tui) enum Operation {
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

#[derive(Default)]
pub(super) struct Profile {
    items: Vec<String>,
    atime: Vec<String>,
    filter: Filter,
    updating: HashSet<String>,
    updating_since: Option<std::time::Instant>,
    jump_target: Option<String>,
    traffic_cache: HashMap<String, TrafficInfo>,
}

impl Profile {
    fn visible_indices(&self) -> Vec<usize> {
        super::visible_indices(&self.items, &self.filter)
    }

    fn selected_name(&self, state: &ListState) -> Option<&str> {
        super::selected_name(&self.items, &self.filter, state)
    }
}

fn subscription_url(kind: &crate::config::database::ProfileType) -> anyhow::Result<&str> {
    match kind {
        crate::config::database::ProfileType::Url(url) if !url.is_empty() => Ok(url),
        _ => anyhow::bail!("Selected profile has no subscription URL"),
    }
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
        match event {
            Event::Init | Event::Shown | Event::File(FileEvent::ProfilesChanged) => {
                self.reload_list(cx)
            }
            _ => {}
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
            | Action::Operation(Operation::Edit | Operation::Check) => {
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
                            ActionRequest::Copy(subscription_url(&profile.kind)?.to_owned()),
                        ),
                        Action::CopyPath => {
                            commands.submit(core, ActionRequest::Copy(super::path_text(&path)))
                        }
                        Action::Select => commands.apply_profile(profile, true),
                        Action::Operation(Operation::Edit) => {
                            commands.submit(core, ActionRequest::EditFile(path))
                        }
                        Action::Operation(Operation::Check) => commands.check_profile(profile),
                        _ => unreachable!(),
                    }
                })();
                if let Err(error) = result {
                    Confirm::err(&ui, format!("{error:#}"));
                }
            }
            Action::Switch => {}
            Action::MoveUp => {
                let len = self.visible_indices().len();
                filter::move_list_cursor(state, len, CursorMove::Up);
            }
            Action::MoveDown => {
                let len = self.visible_indices().len();
                filter::move_list_cursor(state, len, CursorMove::Down);
            }
            Action::GoTop => {
                let len = self.visible_indices().len();
                filter::move_list_cursor(state, len, CursorMove::First);
            }
            Action::GoBottom => {
                let len = self.visible_indices().len();
                filter::move_list_cursor(state, len, CursorMove::Last);
            }
            Action::Operation(op) => match op {
                Operation::Search => {
                    super::prompt_filter(ui, |p: &mut Self, f| p.filter = f).spawn_at(cx)
                }
                Operation::Import => actions::import(ui).spawn_at(cx),
                Operation::FzfFind => super::prompt_find(
                    "Find Profile",
                    super::finder_items(&self.items, &self.filter),
                    ui,
                    |p: &mut Self, target| p.jump_target = target,
                )
                .spawn_at(cx),
                Operation::UpdateAll => {
                    if !self.items.is_empty() {
                        self.updating_since
                            .get_or_insert_with(std::time::Instant::now);
                    }
                    for name in &self.items {
                        self.updating.insert(name.clone());
                    }
                    actions::update_all(self.items.clone(), ui).spawn_at(cx);
                }
                Operation::Traffic => {
                    let Some(name) = self.selected_name(state).map(str::to_owned) else {
                        return;
                    };
                    let cached = self.traffic_cache.clone();
                    actions::show_traffic(name, cached, ui).spawn_at(cx);
                }
                Operation::Delete => {
                    let Some(name) = self.selected_name(state).map(str::to_owned) else {
                        return;
                    };
                    actions::delete(name, ui).spawn_at(cx);
                }
                Operation::Preview => {
                    let Some(name) = self.selected_name(state).map(str::to_owned) else {
                        return;
                    };
                    actions::preview(name, ui).spawn_at(cx);
                }
                Operation::Update => {
                    let Some(name) = self.selected_name(state).map(str::to_owned) else {
                        return;
                    };
                    self.updating_since
                        .get_or_insert_with(std::time::Instant::now);
                    self.updating.insert(name.clone());
                    if let Some(pf) = CONFIG.profile_for_core(&name)
                        && let crate::config::database::ProfileType::Url(url) = pf.kind
                    {
                        actions::prefetch_traffic(url, pf.update_with_proxy).spawn_at(cx);
                    }
                    actions::update(name, ui).spawn_at(cx);
                }
                Operation::ToggleNoPp => {
                    let Some(name) = self.selected_name(state).map(str::to_owned) else {
                        return;
                    };
                    actions::toggle_no_pp(name, ui).spawn_at(cx);
                }
                Operation::ToggleUpdateWithProxy => {
                    let Some(name) = self.selected_name(state).map(str::to_owned) else {
                        return;
                    };
                    actions::toggle_update_with_proxy(name, ui).spawn_at(cx);
                }
                Operation::Edit | Operation::Check => {
                    unreachable!("handled in command branch above")
                }
            },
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
        let visible =
            super::apply_finder_target(&self.items, &self.filter, &mut self.jump_target, state);

        let section = &Theme::get().file;
        let unfocused_border = section.border.fg(Color::Rgb(100, 100, 100));
        let unfocused_highlight = Style::new();

        let block = Footer::new().filter(&self.filter).apply(
            Block::bordered()
                .border_style(if is_focused {
                    section.border
                } else {
                    unfocused_border
                })
                .title(Self::TITLE),
            cx.notice_active,
        );

        let current =
            crate::config::CONFIG.current_profile_name(crate::config::CONFIG.current_core());
        let spin = spinner_char(
            self.updating_since
                .map_or(0, |since| (since.elapsed().as_millis() / 100) as u8),
        );

        let iter = visible.iter().map(|&idx| {
            let value = &self.items[idx];
            let extra = &self.atime[idx];
            let mut spans = Vec::with_capacity(5);

            if self.updating.contains(value.as_str()) {
                spans.push(Span::raw(format!("{spin} ")));
            } else if current.as_deref() == Some(value.as_str()) {
                spans.push(Span::raw("* ").style(section.border));
            } else {
                spans.push(Span::raw("  "));
            }

            spans.push(Span::raw(value.as_str()));
            spans.push(Span::raw(" "));
            spans.push(Span::raw(extra.as_str()).style(section.muted));

            ListItem::new(Line::from(spans))
        });
        let widget = List::from_iter(iter)
            .block(block)
            .highlight_style(if is_focused {
                section.highlight
            } else {
                unfocused_highlight
            });
        f.render_stateful_widget(widget, area, state);
    }
}

mod actions {
    use super::*;

    type CB = crate::tui::page::CallBack<Profile>;
    type C = Profile;

    pub(super) async fn import(ui: UiTx) -> CB {
        let name = tri!(
            Input::new().with_title("Name".to_owned()).send(&ui).await,
            or_cancel
        );
        let source = tri!(
            Input::new()
                .with_title("URL or File Path".to_owned())
                .send(&ui)
                .await,
            or_cancel
        );

        let core = CONFIG.current_core();
        let import_result = tokio::task::spawn_blocking(move || {
            file_profile::import_profile(core, &source, Some(&name), false)
        })
        .await;
        match import_result {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                Confirm::err(&ui, e);
                return do_nothing();
            }
            Err(e) => {
                Confirm::err(&ui, e);
                return do_nothing();
            }
        }

        ui.emit(FileEvent::ProfilesChanged);
        do_nothing()
    }

    pub(super) async fn toggle_no_pp(name: String, ui: UiTx) -> CB {
        {
            let pf = tri!(
                &ui,
                CONFIG
                    .profile_for_core(&name)
                    .ok_or_else(|| anyhow::anyhow!("Profile not found"))
            );
            if pf.core == crate::config::CoreType::Singbox {
                Confirm::err(
                    &ui,
                    anyhow::anyhow!(
                        "no_pp is not applicable for sing-box profiles (proxy-provider not supported)"
                    ),
                );
                return do_nothing();
            }
        }
        tri!(&ui, file_profile::toggle_no_pp(&name));
        ui.emit(FileEvent::ProfilesChanged);
        do_nothing()
    }

    pub(super) async fn toggle_update_with_proxy(name: String, ui: UiTx) -> CB {
        tri!(&ui, file_profile::toggle_update_with_proxy(&name));
        ui.emit(FileEvent::ProfilesChanged);
        do_nothing()
    }

    pub(super) async fn delete(name: String, ui: UiTx) -> CB {
        let rx = Confirm::title("Delete profile?".to_string())
            .with_prompt(format!("Delete {name}?\nEnter to confirm, Esc to cancel"))
            .send(&ui);
        if rx.await.is_err() {
            return do_nothing();
        }

        let Some(pf) = CONFIG.profile_for_core(&name) else {
            return do_nothing();
        };
        tri!(&ui, file_profile::remove_profile(pf));

        ui.emit(FileEvent::ProfilesChanged);
        do_nothing()
    }

    pub(super) async fn preview(name: String, ui: UiTx) -> CB {
        let mut lines = Vec::with_capacity(512);
        let pf = tri!(
            &ui,
            CONFIG
                .profile_for_core(&name)
                .ok_or_else(|| anyhow::anyhow!("Profile not found: {name}"))
        );
        lines.push(
            pf.kind
                .get_domain()
                .unwrap_or("Imported local file".to_owned()),
        );
        lines.push(Default::default());

        let content = tri!(&ui, std::fs::read_to_string(pf.local_path()));
        if content.is_empty() {
            lines.push("Profile file is empty. Please update it.".to_owned());
        } else {
            lines.extend(content.lines().map(|s| s.to_owned()));
        }

        Confirm::title("Preview".to_owned())
            .with_prompt(lines.join("\n"))
            .send(&ui);

        do_nothing()
    }

    pub(super) async fn prefetch_traffic(url: String, with_proxy: bool) -> CB {
        let fetch_url = url.clone();
        let fetched = tokio::task::spawn_blocking(move || {
            http::fetch_subscription_userinfo(&fetch_url, with_proxy)
                .ok()
                .flatten()
                .map(|header| parse_traffic_info(&header))
        })
        .await
        .ok()
        .flatten();
        wrapper(move |content: &mut C| {
            if let Some(info) = fetched {
                content.traffic_cache.insert(url, info);
            }
        })
    }

    pub(super) async fn update(name: String, ui: UiTx) -> CB {
        let result = match CONFIG.profile_for_core(&name) {
            Some(pf) => {
                let with_proxy = pf.update_with_proxy;
                ops::profile::update(pf, with_proxy, ui.clone()).await
            }
            None => Err(anyhow::anyhow!("Profile no longer exists: {name}")),
        };

        wrapper(move |content: &mut C| {
            content.updating.remove(&name);
            if content.updating.is_empty() {
                content.updating_since = None;
            }
            match result {
                Ok(net_updates) => {
                    let mut msg = format!("Updated: {name}");
                    if !net_updates.is_empty() {
                        msg.push('\n');
                        msg.push_str(&file_profile::net_resource::format_net_updates(
                            &net_updates,
                        ));
                    }
                    Confirm::title("Updated".to_owned())
                        .with_prompt(msg)
                        .send(&ui);
                }
                Err(e) => Confirm::err(&ui, e),
            }
        })
    }

    pub(super) async fn update_all(names: Vec<String>, ui: UiTx) -> CB {
        let mut results = Vec::with_capacity(names.len());
        for name in &names {
            let result = match CONFIG.profile_for_core(name) {
                Some(pf) => {
                    let with_proxy = pf.update_with_proxy;
                    ops::profile::update(pf, with_proxy, ui.clone()).await
                }
                None => Err(anyhow::anyhow!("Profile no longer exists: {name}")),
            };
            results.push((name.clone(), result));
        }

        wrapper(move |content: &mut C| {
            let mut msgs = Vec::with_capacity(results.len());
            let mut has_errors = false;
            for (name, result) in results {
                content.updating.remove(&name);
                match result {
                    Ok(net_updates) => {
                        let mut msg = format!("Updated: {name}");
                        if !net_updates.is_empty() {
                            msg.push('\n');
                            msg.push_str(&file_profile::net_resource::format_net_updates(
                                &net_updates,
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
            } else {
                "All Updated"
            };
            Confirm::title(title.to_owned())
                .with_prompt(msgs.join("\n"))
                .send(&ui);
        })
    }

    pub(super) async fn show_traffic(
        name: String,
        cached_map: HashMap<String, TrafficInfo>,
        ui: UiTx,
    ) -> CB {
        use crate::config::database::ProfileType;
        use file_profile::net_resource::{ExtractNetResources, ResourceSection};

        let pf = CONFIG.profile_for_core(&name);
        let with_proxy = pf.as_ref().map(|p| p.update_with_proxy).unwrap_or(false);

        let mut lines = Vec::new();
        let mut urls_to_fetch: Vec<(String, String)> = Vec::new();

        if let Some(ref p) = pf
            && let ProfileType::Url(ref url) = p.kind
        {
            if let Some(info) = cached_map.get(url) {
                lines.extend(format_traffic_entry(&name, url, info));
            } else {
                urls_to_fetch.push((name.clone(), url.clone()));
            }
        }

        let mut pp_urls: Vec<(String, String)> = Vec::new();

        if let Some(ref p) = pf {
            if let Ok(groups) = file_profile::template::read_profile_ppg_for_core(p.core, &name) {
                for providers in groups.values() {
                    for (pp_name, pp_url) in providers {
                        if !pp_urls.iter().any(|(_, u)| u == pp_url) {
                            pp_urls.push((pp_name.clone(), pp_url.clone()));
                        }
                    }
                }
            }

            if p.core == crate::config::CoreType::Mihomo {
                let path = p.local_path();
                if let Ok(content) = std::fs::read_to_string(&path)
                    && let Ok(mapping) = serde_yml::from_str::<serde_yml::Mapping>(&content)
                {
                    for resource in mapping.extract(&[ResourceSection::ProxyProvider]) {
                        if !pp_urls.iter().any(|(_, u)| u == &resource.url) {
                            pp_urls.push((resource.name.clone(), resource.url.clone()));
                        }
                    }
                }
            }
        }

        for (pp_name, pp_url) in &pp_urls {
            if !urls_to_fetch.iter().any(|(_, u)| u == pp_url) {
                urls_to_fetch.push((pp_name.clone(), pp_url.clone()));
            }
        }

        let fetched = tokio::task::spawn_blocking(move || {
            http::parallel_map(
                urls_to_fetch,
                http::DEFAULT_CONCURRENCY,
                |(entry_name, entry_url)| match http::fetch_subscription_userinfo(
                    &entry_url, with_proxy,
                ) {
                    Ok(Some(userinfo)) => Some((entry_name, entry_url, userinfo)),
                    _ => None,
                },
            )
        })
        .await
        .unwrap_or_default();

        let mut new_entries = Vec::new();
        for item in fetched.into_iter().flatten() {
            let (entry_name, entry_url, userinfo) = item;
            let info = parse_traffic_info(&userinfo);
            new_entries.push((entry_url.clone(), info.clone()));
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.extend(format_traffic_entry(&entry_name, &entry_url, &info));
        }

        if lines.is_empty() {
            lines.push("No traffic data available.".to_owned());
        }

        Confirm::dismiss_any("Traffic".to_owned())
            .with_prompt(lines.join("\n"))
            .send(&ui);

        wrapper(move |content: &mut C| {
            content.traffic_cache.extend(new_entries);
        })
    }
}

pub(super) fn get_profiles_with_readable_atime() -> (Vec<String>, Vec<String>) {
    use crate::config::database::ProfileType;
    use crate::http::extract_domain;

    let mut composed: Vec<(String, String)> = CONFIG
        .profiles_for_core()
        .into_iter()
        .map(|pf| {
            let name = pf.name.clone();
            let no_pp = pf.no_pp;
            let update_with_proxy = pf.update_with_proxy;
            let is_singbox = pf.core == crate::config::CoreType::Singbox;
            let domain = match &pf.kind {
                ProfileType::File => "local import".to_owned(),
                ProfileType::Url(url) => extract_domain(url).unwrap_or("unknown").to_owned(),
                ProfileType::Template { .. } => "template".to_owned(),
            };
            let atime = pf
                .mtime_elapsed()
                .map(display_duration)
                .unwrap_or_else(|| "Unknown".to_owned());
            let no_pp_str = if is_singbox {
                "N/A"
            } else if no_pp {
                "nopp"
            } else {
                ""
            };
            let pxy_str = if update_with_proxy { "proxy" } else { "" };
            (name, format!("{domain}|{atime}|{no_pp_str}|{pxy_str}"))
        })
        .collect();
    composed.sort_unstable();
    let (name, atime) = composed.into_iter().unzip();
    (name, atime)
}

pub(super) fn sync_helper(content: &mut Profile, name: Vec<String>, atime: Vec<String>) {
    content.atime = atime;
    content.items = name;
}

impl Profile {
    fn reload_list(&mut self, cx: &mut EventCx<'_, Self>) {
        async {
            let (name, atime) = get_profiles_with_readable_atime();
            wrapper(move |content: &mut Self| sync_helper(content, name, atime))
        }
        .spawn_at(cx);
    }
}

fn display_duration(t: std::time::Duration) -> String {
    use std::time::Duration;
    if t < Duration::from_secs(60) {
        "just now".to_string()
    } else if t < Duration::from_secs(3600) {
        let mins = t.as_secs() / 60;
        format!("{mins} mins ago")
    } else if t < Duration::from_secs(3600 * 24) {
        let hours = t.as_secs() / 3600;
        format!("{hours} hours ago")
    } else {
        let days = t.as_secs() / (3600 * 24);
        format!("{days} days ago")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_selection_matches_filtered_display_and_clamps_cursor() {
        let mut profile = Profile {
            items: ["first", "Selected", "last"].map(String::from).to_vec(),
            atime: vec![String::new(); 3],
            ..Default::default()
        };
        profile.filter.set("selected");
        let state = ListState::default().with_selected(Some(99));
        assert_eq!(profile.selected_name(&state), Some("Selected"));
        profile.filter.set("no matches");
        assert!(profile.selected_name(&state).is_none());
        profile.filter.clear();
        assert!(profile.selected_name(&ListState::default()).is_none());
        assert_eq!(profile.selected_name(&state), Some("last"));
    }

    #[test]
    fn filtered_navigation_stays_within_visible_profiles() {
        let mut profile = Profile {
            items: ["alpha", "beta-1", "gamma", "BETA-2"]
                .map(String::from)
                .to_vec(),
            atime: vec![String::new(); 4],
            ..Default::default()
        };
        profile.filter.set("beta");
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
                items: ["alpha", "HK-01", "beta", "hk-02"]
                    .map(String::from)
                    .to_vec(),
                atime: vec![String::new(); 4],
                filter: Filter::new("hk"),
                ..Default::default()
            };
            assert_eq!(
                super::super::finder_items(&profile.items, &profile.filter),
                vec!["HK-01", "hk-02"]
            );

            let mut state = ListState::default().with_selected(Some(0));
            profile.jump_target = Some("hk-02".into());
            let visible = super::super::apply_finder_target(
                &profile.items,
                &profile.filter,
                &mut profile.jump_target,
                &mut state,
            );
            assert_eq!(visible, vec![1, 3]);
            assert_eq!(profile.filter.raw(), "hk");
            assert_eq!(state.selected(), Some(1));
            assert_eq!(profile.selected_name(&state), Some("hk-02"));

            // When no profiles match the active filter, reopening Search ("/") still pushes the Filter popup.
            profile.filter.set("nonexistent");
            let (tx, mut rx) = crate::tui::bus::UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx.clone(),
                client,
            );
            let mut host = crate::tui::page::Host::new(profile, tx, MonitorView::default());
            host.handle_action(Action::Operation(Operation::Search), &mut commands);
            let msg = tokio::time::timeout(std::time::Duration::from_millis(100), rx.recv())
                .await
                .expect("Filter popup should open even when zero profiles match")
                .unwrap();
            assert!(matches!(msg, crate::tui::bus::UiMsg::Popup(_)));
        });
    }

    #[test]
    fn subscription_copy_preserves_url_and_rejects_profiles_without_one() {
        use crate::config::database::ProfileType;
        let url = "https://example.test/订阅?token=a%2Fb&next=$literal#fragment";
        assert_eq!(
            subscription_url(&ProfileType::Url(url.into())).unwrap(),
            url
        );
        for kind in [
            ProfileType::File,
            ProfileType::Template {
                template: "test.yaml".into(),
            },
            ProfileType::Url(String::new()),
        ] {
            assert!(
                subscription_url(&kind)
                    .unwrap_err()
                    .to_string()
                    .contains("no subscription URL")
            );
        }
    }

    #[test]
    fn parse_traffic_info_handles_valid_partial_and_malformed_headers() {
        let full = parse_traffic_info("upload=1000; download=2000; total=5000; expire=1234567890");
        assert_eq!(
            (full.upload, full.download, full.total, full.expire),
            (1000, 2000, 5000, 1234567890)
        );

        let spaced = parse_traffic_info(" upload = 1024 ; foo = bar ; invalid ; download = 2048 ");
        assert_eq!(
            (spaced.upload, spaced.download, spaced.total, spaced.expire),
            (1024, 2048, 0, 0)
        );

        let bad = parse_traffic_info("upload=abc; download=200");
        assert_eq!((bad.upload, bad.download), (0, 200));

        let empty = parse_traffic_info("");
        assert_eq!(
            (empty.upload, empty.download, empty.total, empty.expire),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn traffic_formatting_units_and_percentages() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1023), "1023 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(1_048_576), "1.0 MB");
        assert_eq!(human_bytes(1_073_741_824), "1.0 GB");
        assert_eq!(human_bytes(1_099_511_627_776), "1.0 TB");

        assert!((traffic_percentage(50, 200) - 25.0).abs() < 0.01);
        assert_eq!(traffic_percentage(100, 0), 0.0);
        assert_eq!(traffic_percentage(200, 100), 100.0);

        let limited = parse_traffic_info("upload=123456789; download=987654321; total=5368709120");
        assert_eq!(
            format_traffic_entry("sub", "https://sub.example.com/path", &limited),
            [
                "[sub] sub.example.com".to_owned(),
                "  [Used: 1.0 GB / 5.0 GB (21%)]".to_owned(),
            ]
        );

        let unlimited = parse_traffic_info("upload=5242880; download=0; total=0");
        assert_eq!(
            format_traffic_entry("bak", "https://pp.example.com/sub", &unlimited),
            [
                "[bak] pp.example.com".to_owned(),
                "  [Used: 5.0 MB / unlimited]".to_owned(),
            ]
        );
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
}
