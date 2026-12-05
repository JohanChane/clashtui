use super::dev::*;
use crate::config::CONFIG;
use ratatui::{
    layout::{Constraint, Layout},
    text::{Line, Span},
    widgets::{Clear, ListItem, Paragraph},
};
use strum::VariantArray;

newtype_tab!(SettingsTab(SettingsContent), Settings);

key_map!(
    Settings,
    Action,
    DefaultBindings::new().with_keys([
        (KeyCode::Enter, Action::Execute),
        (KeyCode::Esc, Action::Esc),
        (KeyCode::Up, Action::MoveUp),
        (KeyCode::Down, Action::MoveDown),
        (KeyCode::Char('k'), Action::MoveUp),
        (KeyCode::Char('j'), Action::MoveDown),
    ])
);

#[derive_aliases::derive(..Action, Debug)]
pub(in crate::tui) enum Action {
    Execute,
    MoveUp,
    MoveDown,
    Esc,
}
impl Document for Action {
    fn get_doc(&self) -> &'static str {
        use crate::tui::key::consts::*;
        match self {
            Self::Execute => "Execute",
            Self::MoveUp => MOVE_UP,
            Self::MoveDown => MOVE_DOWN,
            Self::Esc => "Back",
        }
    }
}

use crate::config::CoreType;
use crate::functions::restful::types::{Mode, TunStack};

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsOp {
    SwitchMode,
    AllowLan,
    TunEnable,
    TunStackOp,
    FlushFakeIP,
    FlushDNSCache,
    UpdateGeo,
}

impl SettingsOp {
    fn all() -> Vec<Self> {
        let mut ops = vec![Self::SwitchMode, Self::AllowLan];
        if CONFIG.current_core() == CoreType::Mihomo {
            ops.push(Self::TunEnable);
            ops.push(Self::TunStackOp);
            ops.push(Self::FlushFakeIP);
            ops.push(Self::FlushDNSCache);
            ops.push(Self::UpdateGeo);
        }
        ops
    }
}

#[derive(Default)]
struct SettingsContent {
    ops: Vec<SettingsOp>,
    current_mode: String,
    allow_lan: bool,
    tun_enable: bool,
    tun_stack: String,
    mode_selector_state: ListState,
    mode_selector_visible: bool,
    tun_selector_state: ListState,
    tun_selector_visible: bool,
    modes: Vec<Mode>,
    tun_stacks: Vec<TunStack>,
}

impl Page for SettingsContent {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "Settings";

    fn on_event(&mut self, event: &Event, cx: &mut Cx<Self>) {
        match event {
            Event::Init => {
                self.ops = SettingsOp::all();
                self.modes = Mode::VARIANTS.to_vec();
                self.tun_stacks = TunStack::VARIANTS.to_vec();
                self.mode_selector_state.select(Some(0));
                self.tun_selector_state.select(Some(0));
            }
            Event::Shown | Event::Core(CoreEvent::StatusChanged(_) | CoreEvent::ConfigChanged) => {
                self.load(cx)
            }
            _ => {}
        }
    }

    fn on_action(&mut self, action: Action, cx: &mut Cx<Self>, state: &mut Self::State) {
        if self.mode_selector_visible {
            match action {
                Action::MoveUp => {
                    let i = self.mode_selector_state.selected().unwrap_or(0);
                    self.mode_selector_state.select(Some(i.saturating_sub(1)));
                }
                Action::MoveDown => {
                    let i = self.mode_selector_state.selected().unwrap_or(0);
                    if i + 1 < self.modes.len() {
                        self.mode_selector_state.select(Some(i + 1));
                    }
                }
                Action::Esc => {
                    self.mode_selector_visible = false;
                }
                Action::Execute => {
                    let idx = self.mode_selector_state.selected().unwrap_or(0);
                    if let Some(mode) = self.modes.get(idx) {
                        let mode = *mode;
                        self.mode_selector_visible = false;
                        let ui = cx.ui().clone();
                        let monitor = cx.monitor().clone();
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let payload = serde_json::json!({"mode": mode.to_string()}).to_string();
                            let ui_bg = ui.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                ops::config::patch(payload, &ui_bg)
                            })
                            .await
                            .unwrap();
                            match result {
                                Ok(_) => {
                                    let new_val = mode.to_string();
                                    wrapper(move |c: &mut SettingsContent| {
                                        c.current_mode = new_val;
                                    })
                                }
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    do_nothing()
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                }
            }
            return;
        }

        if self.tun_selector_visible {
            match action {
                Action::MoveUp => {
                    let i = self.tun_selector_state.selected().unwrap_or(0);
                    self.tun_selector_state.select(Some(i.saturating_sub(1)));
                }
                Action::MoveDown => {
                    let i = self.tun_selector_state.selected().unwrap_or(0);
                    if i + 1 < self.tun_stacks.len() {
                        self.tun_selector_state.select(Some(i + 1));
                    }
                }
                Action::Esc => {
                    self.tun_selector_visible = false;
                }
                Action::Execute => {
                    let idx = self.tun_selector_state.selected().unwrap_or(0);
                    if let Some(stack) = self.tun_stacks.get(idx) {
                        let stack = *stack;
                        self.tun_selector_visible = false;
                        let ui = cx.ui().clone();
                        let monitor = cx.monitor().clone();
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let payload = serde_json::json!({"tun": {"stack": stack.to_string()}})
                                .to_string();
                            let ui_bg = ui.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                ops::config::patch(payload, &ui_bg)
                            })
                            .await
                            .unwrap();
                            match result {
                                Ok(_) => {
                                    let new_val = stack.to_string();
                                    wrapper(move |c: &mut SettingsContent| {
                                        c.tun_stack = new_val;
                                    })
                                }
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    do_nothing()
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                }
            }
            return;
        }

        match action {
            Action::MoveUp => {
                let i = state.selected().unwrap_or(0);
                state.select(Some(i.saturating_sub(1)));
            }
            Action::MoveDown => {
                let i = state.selected().unwrap_or(0);
                if i + 1 < self.ops.len() {
                    state.select(Some(i + 1));
                }
            }
            Action::Execute => {
                let Some(idx) = state.selected() else { return };
                let Some(op) = self.ops.get(idx) else { return };
                match op {
                    SettingsOp::SwitchMode => {
                        self.mode_selector_visible = true;
                    }
                    SettingsOp::AllowLan => {
                        let new_val = !self.allow_lan;
                        self.allow_lan = new_val;
                        let ui = cx.ui().clone();
                        let monitor = cx.monitor().clone();
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let payload = serde_json::json!({"allow-lan": new_val}).to_string();
                            let ui_bg = ui.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                ops::config::patch(payload, &ui_bg)
                            })
                            .await
                            .unwrap();
                            match result {
                                Ok(_) => wrapper(move |c: &mut SettingsContent| {
                                    c.allow_lan = new_val;
                                }),
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    wrapper(move |c: &mut SettingsContent| {
                                        c.allow_lan = !new_val;
                                    })
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::TunEnable => {
                        let new_val = !self.tun_enable;
                        self.tun_enable = new_val;
                        let ui = cx.ui().clone();
                        let monitor = cx.monitor().clone();
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let payload =
                                serde_json::json!({"tun": {"enable": new_val}}).to_string();
                            let ui_bg = ui.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                ops::config::patch(payload, &ui_bg)
                            })
                            .await
                            .unwrap();
                            match result {
                                Ok(_) => wrapper(move |c: &mut SettingsContent| {
                                    c.tun_enable = new_val;
                                }),
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    wrapper(move |c: &mut SettingsContent| {
                                        c.tun_enable = !new_val;
                                    })
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::TunStackOp => {
                        self.tun_selector_visible = true;
                    }
                    SettingsOp::FlushFakeIP => {
                        let ui = cx.ui().clone();
                        let monitor = cx.monitor().clone();
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let result = tokio::task::spawn_blocking(|| {
                                crate::functions::restful::cache::flush_fakeip()
                            })
                            .await
                            .unwrap();
                            match result {
                                Ok(_) => do_nothing(),
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    do_nothing()
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::FlushDNSCache => {
                        let ui = cx.ui().clone();
                        let monitor = cx.monitor().clone();
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let result = tokio::task::spawn_blocking(|| {
                                crate::functions::restful::cache::flush_dns()
                            })
                            .await
                            .unwrap();
                            match result {
                                Ok(_) => do_nothing(),
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    do_nothing()
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::UpdateGeo => {
                        let ui = cx.ui().clone();
                        let monitor = cx.monitor().clone();
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let result = tokio::task::spawn_blocking(|| {
                                crate::functions::restful::geo::upgrade_geo()
                            })
                            .await
                            .unwrap();
                            match result {
                                Ok(_) => do_nothing(),
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    do_nothing()
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                }
            }
            _ => {}
        }
    }

    fn render(
        &self,
        f: &mut Frame,
        area: Rect,
        state: &mut Self::State,
        _focused: bool,
        monitor: &MonitorView,
    ) {
        if state.selected().is_none() && !self.ops.is_empty() {
            state.select(Some(0));
        }
        let block = Block::bordered()
            .border_style(Theme::get().section("settings").border)
            .title(Self::TITLE);

        if let Err(reason) = monitor.status().ready() {
            let widget = Paragraph::new(reason).block(block);
            f.render_widget(widget, area);
            return;
        }

        let value_style = Theme::get().section("settings").muted;

        let items: Vec<ListItem> = self
            .ops
            .iter()
            .map(|op| {
                let (name, current) = match op {
                    SettingsOp::SwitchMode => ("Mode", self.current_mode.as_str()),
                    SettingsOp::AllowLan => {
                        let val = if self.allow_lan { "Yes" } else { "No" };
                        ("Allow LAN", val)
                    }
                    SettingsOp::TunEnable => {
                        let val = if self.tun_enable { "Yes" } else { "No" };
                        ("TUN", val)
                    }
                    SettingsOp::TunStackOp => ("TUN Stack", self.tun_stack.as_str()),
                    SettingsOp::FlushFakeIP => ("Flush Fake-IP", ""),
                    SettingsOp::FlushDNSCache => ("Flush DNS Cache", ""),
                    SettingsOp::UpdateGeo => ("Update GEO", ""),
                };
                ListItem::new(Line::from(vec![
                    Span::raw(format!("  {:<14}", name)),
                    Span::raw(current).style(value_style),
                ]))
            })
            .collect();

        let highlight_style = Theme::get().section("settings").highlight;
        let list = List::new(items)
            .block(block)
            .highlight_style(highlight_style);

        f.render_stateful_widget(list, area, state);

        if self.mode_selector_visible {
            let select_area = centered_rect(60, 30, area);
            let mode_items: Vec<ListItem> = self
                .modes
                .iter()
                .map(|m| ListItem::new(format!("  {}", m)))
                .collect();
            let mode_list = List::new(mode_items)
                .block(
                    Block::bordered()
                        .border_style(Theme::get().section("settings").border)
                        .title("Mode"),
                )
                .highlight_style(highlight_style);
            f.render_widget(Clear, select_area);
            f.render_stateful_widget(
                mode_list,
                select_area,
                &mut self.mode_selector_state.clone(),
            );
        }

        if self.tun_selector_visible {
            let select_area = centered_rect(60, 30, area);
            let tun_items: Vec<ListItem> = self
                .tun_stacks
                .iter()
                .map(|s| ListItem::new(format!("  {}", s)))
                .collect();
            let tun_list = List::new(tun_items)
                .block(
                    Block::bordered()
                        .border_style(Theme::get().section("settings").border)
                        .title("TUN Stack"),
                )
                .highlight_style(highlight_style);
            f.render_widget(Clear, select_area);
            f.render_stateful_widget(tun_list, select_area, &mut self.tun_selector_state.clone());
        }
    }
}

impl SettingsContent {
    fn load(&mut self, cx: &mut Cx<Self>) {
        if cx.monitor().status().ready().is_err() {
            self.current_mode.clear();
            self.allow_lan = false;
            self.tun_enable = false;
            self.tun_stack.clear();
            return;
        }
        let ui = cx.ui().clone();
        async move {
            let result = tokio::task::spawn_blocking(crate::functions::restful::config::fetch)
                .await
                .unwrap();
            match result {
                Ok(config) => {
                    let mode = config.mode.to_string();
                    let allow_lan = config.allow_lan.unwrap_or(false);
                    let tun_enable = config.tun.as_ref().map(|t| t.enable).unwrap_or(false);
                    let tun_stack = config
                        .tun
                        .as_ref()
                        .map(|t| t.stack.to_string())
                        .unwrap_or_else(|| "Mixed".to_owned());
                    wrapper(move |c: &mut SettingsContent| {
                        c.current_mode = mode;
                        c.allow_lan = allow_lan;
                        c.tun_enable = tun_enable;
                        c.tun_stack = tun_stack;
                    })
                }
                Err(e) => {
                    Confirm::err(&ui, e);
                    do_nothing()
                }
            }
        }
        .spawn_at(cx);
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_layout = Layout::vertical([
        Constraint::Percentage((100 - percent_y) / 2),
        Constraint::Percentage(percent_y),
        Constraint::Percentage((100 - percent_y) / 2),
    ])
    .split(area);

    Layout::horizontal([
        Constraint::Percentage((100 - percent_x) / 2),
        Constraint::Percentage(percent_x),
        Constraint::Percentage((100 - percent_x) / 2),
    ])
    .split(popup_layout[1])[1]
}
