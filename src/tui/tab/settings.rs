use super::dev::*;
use crate::config::{CONFIG, CoreType};
use ratatui::{
    text::{Line, Span},
    widgets::{ListItem, Paragraph},
};

newtype_tab!(SettingsTab(SettingsContent), Settings);

key_map!(
    Settings,
    Action,
    DefaultBindings::new().with_keys([
        (KeyCode::Enter, Action::Execute),
        (KeyCode::Up, Action::MoveUp),
        (KeyCode::Down, Action::MoveDown),
        (KeyCode::Char('k'), Action::MoveUp),
        (KeyCode::Char('j'), Action::MoveDown),
    ])
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(in crate::tui) enum Action {
    Execute,
    MoveUp,
    MoveDown,
}

impl Document for Action {
    fn get_doc(&self) -> &'static str {
        use crate::tui::key::consts::*;
        match self {
            Self::Execute => "Execute",
            Self::MoveUp => MOVE_UP,
            Self::MoveDown => MOVE_DOWN,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    fn for_core(core: CoreType) -> Vec<Self> {
        let mut ops = vec![Self::SwitchMode];
        if core == CoreType::Mihomo {
            ops.push(Self::AllowLan);
            ops.push(Self::TunEnable);
            ops.push(Self::TunStackOp);
            ops.push(Self::FlushFakeIP);
            ops.push(Self::FlushDNSCache);
            ops.push(Self::UpdateGeo);
        }
        ops
    }
}

const DEFAULT_TUN_STACKS: &[&str] = &["Mips", "Mixed", "gVisor", "System"];
const CUSTOM_TUN_STACK: &str = "Custom...";

fn default_modes() -> Vec<String> {
    vec!["Rule".into(), "Global".into(), "Direct".into()]
}

#[derive(Default)]
struct SettingsContent {
    ops: Vec<SettingsOp>,
    current_mode: String,
    mode_list: Vec<String>,
    allow_lan: bool,
    tun_enable: bool,
    tun_stack: String,
}

impl SettingsContent {
    fn available_modes(&self) -> Vec<String> {
        if self.mode_list.is_empty() {
            default_modes()
        } else {
            self.mode_list.clone()
        }
    }

    fn available_tun_stacks(&self) -> Vec<String> {
        let mut stacks: Vec<String> = DEFAULT_TUN_STACKS.iter().map(|&s| s.to_owned()).collect();
        if !self.tun_stack.is_empty()
            && !self.tun_stack.eq_ignore_ascii_case(CUSTOM_TUN_STACK)
            && !stacks
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&self.tun_stack))
        {
            stacks.push(self.tun_stack.clone());
        }
        stacks.push(CUSTOM_TUN_STACK.to_owned());
        stacks
    }
}

impl Page for SettingsContent {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "Settings";

    fn on_event(&mut self, event: &Event, cx: &mut EventCx<'_, Self>) {
        match event {
            Event::Init => {
                self.ops = SettingsOp::for_core(CONFIG.current_core());
            }
            Event::Shown | Event::Core(CoreEvent::StatusChanged(_) | CoreEvent::ConfigChanged) => {
                self.load(cx)
            }
            _ => {}
        }
    }

    fn on_action(&mut self, action: Action, cx: &mut ActionCx<'_, Self>, state: &mut Self::State) {
        match action {
            Action::MoveUp => filter::move_list_cursor(state, self.ops.len(), CursorMove::Up),
            Action::MoveDown => filter::move_list_cursor(state, self.ops.len(), CursorMove::Down),
            Action::Execute => {
                let Some(idx) = state.selected() else { return };
                let Some(op) = self.ops.get(idx).copied() else {
                    return;
                };
                let ui = cx.ui().clone();
                let monitor = cx.monitor().clone();
                match op {
                    SettingsOp::SwitchMode => {
                        let modes = self.available_modes();
                        let initial = modes
                            .iter()
                            .position(|m| m.eq_ignore_ascii_case(&self.current_mode));
                        async move {
                            let idx = tri!(
                                SelectPopup::new(modes.clone(), initial)
                                    .with_title("Mode")
                                    .send(&ui)
                                    .await,
                                or_cancel
                            );
                            let Some(mode) = modes.get(idx).cloned() else {
                                return do_nothing();
                            };
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let payload = serde_json::json!({"mode": mode}).to_string();
                            let ui_bg = ui.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                ops::config::patch(payload, &ui_bg)
                            })
                            .await
                            .unwrap();
                            match result {
                                Ok(_) => wrapper(move |c: &mut SettingsContent| {
                                    c.current_mode = mode;
                                }),
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    do_nothing()
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::AllowLan => {
                        if cx.monitor().status().ready().is_err() {
                            return;
                        }
                        let prev_val = self.allow_lan;
                        let new_val = !prev_val;
                        self.allow_lan = new_val;
                        async move {
                            if monitor.status().ready().is_err() {
                                return wrapper(move |c: &mut SettingsContent| {
                                    c.allow_lan = prev_val;
                                });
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
                                        c.allow_lan = prev_val;
                                    })
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::TunEnable => {
                        if cx.monitor().status().ready().is_err() {
                            return;
                        }
                        let prev_val = self.tun_enable;
                        let new_val = !prev_val;
                        self.tun_enable = new_val;
                        async move {
                            if monitor.status().ready().is_err() {
                                return wrapper(move |c: &mut SettingsContent| {
                                    c.tun_enable = prev_val;
                                });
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
                                        c.tun_enable = prev_val;
                                    })
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::TunStackOp => {
                        let stacks = self.available_tun_stacks();
                        let custom_idx = stacks.len() - 1;
                        let initial = stacks[..custom_idx]
                            .iter()
                            .position(|s| s.eq_ignore_ascii_case(&self.tun_stack));
                        async move {
                            let idx = tri!(
                                SelectPopup::new(stacks.clone(), initial)
                                    .with_title("TUN Stack")
                                    .send(&ui)
                                    .await,
                                or_cancel
                            );
                            let stack = if idx == custom_idx {
                                let input = tri!(
                                    Input::new()
                                        .with_title("Custom TUN Stack".to_owned())
                                        .send(&ui)
                                        .await,
                                    or_cancel
                                );
                                let trimmed = input.trim();
                                if trimmed.is_empty() {
                                    return do_nothing();
                                }
                                trimmed.to_owned()
                            } else {
                                let Some(stack) = stacks.get(idx).cloned() else {
                                    return do_nothing();
                                };
                                stack
                            };
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let payload = serde_json::json!({"tun": {"stack": stack}}).to_string();
                            let ui_bg = ui.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                ops::config::patch(payload, &ui_bg)
                            })
                            .await
                            .unwrap();
                            match result {
                                Ok(_) => wrapper(move |c: &mut SettingsContent| {
                                    c.tun_stack = stack;
                                }),
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    do_nothing()
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::FlushFakeIP => {
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let result =
                                tokio::task::spawn_blocking(crate::api::cache::flush_fakeip)
                                    .await
                                    .unwrap();
                            match result {
                                Ok(_) => {
                                    ui.notice("Fake-IP cache flushed");
                                    do_nothing()
                                }
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    do_nothing()
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::FlushDNSCache => {
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let result = tokio::task::spawn_blocking(crate::api::cache::flush_dns)
                                .await
                                .unwrap();
                            match result {
                                Ok(_) => {
                                    ui.notice("DNS cache flushed");
                                    do_nothing()
                                }
                                Err(e) => {
                                    Confirm::err(&ui, e);
                                    do_nothing()
                                }
                            }
                        }
                        .spawn_at(cx);
                    }
                    SettingsOp::UpdateGeo => {
                        async move {
                            if monitor.status().ready().is_err() {
                                return do_nothing();
                            }
                            let result = tokio::task::spawn_blocking(crate::api::geo::upgrade_geo)
                                .await
                                .unwrap();
                            match result {
                                Ok(_) => {
                                    ui.notice("GEO database updated");
                                    do_nothing()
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
        filter::clamp_list_state(state, self.ops.len());
        let block = Block::bordered()
            .border_style(Theme::get().settings.border)
            .title(Self::TITLE);

        if let Err(reason) = cx.monitor.status().ready() {
            let widget = Paragraph::new(reason).block(block);
            f.render_widget(widget, area);
            return;
        }

        let value_style = Theme::get().settings.muted;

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

        let highlight_style = Theme::get().settings.highlight;
        let list = List::new(items)
            .block(block)
            .highlight_style(highlight_style);

        f.render_stateful_widget(list, area, state);
    }
}

impl SettingsContent {
    fn load(&mut self, cx: &mut EventCx<'_, Self>) {
        if cx.monitor().status().ready().is_err() {
            self.current_mode.clear();
            self.mode_list.clear();
            self.allow_lan = false;
            self.tun_enable = false;
            self.tun_stack.clear();
            return;
        }
        let ui = cx.ui().clone();
        async move {
            let result = tokio::task::spawn_blocking(crate::api::config::fetch)
                .await
                .unwrap();
            match result {
                Ok(config) => {
                    let mode = config.mode;
                    let mode_list = config.mode_list.unwrap_or_default();
                    let allow_lan = config.allow_lan.unwrap_or(false);
                    let tun_enable = config.tun.as_ref().map(|t| t.enable).unwrap_or(false);
                    let tun_stack = config
                        .tun
                        .as_ref()
                        .map(|t| t.stack.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Mixed")
                        .to_owned();
                    wrapper(move |c: &mut SettingsContent| {
                        c.current_mode = mode;
                        c.mode_list = mode_list;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::bus::{UiBus, UiMsg};

    #[test]
    fn for_core_exposes_only_supported_clash_api_controls() {
        assert_eq!(
            SettingsOp::for_core(CoreType::Singbox),
            vec![SettingsOp::SwitchMode]
        );
        assert_eq!(
            SettingsOp::for_core(CoreType::Mihomo),
            vec![
                SettingsOp::SwitchMode,
                SettingsOp::AllowLan,
                SettingsOp::TunEnable,
                SettingsOp::TunStackOp,
                SettingsOp::FlushFakeIP,
                SettingsOp::FlushDNSCache,
                SettingsOp::UpdateGeo,
            ]
        );
    }

    #[test]
    fn available_modes_prefers_core_mode_list_and_falls_back_to_defaults() {
        let mut settings = SettingsContent::default();
        assert_eq!(settings.available_modes(), vec!["Rule", "Global", "Direct"]);

        settings.mode_list = vec!["Rule".into(), "Proxy".into(), "Direct".into()];
        assert_eq!(settings.available_modes(), vec!["Rule", "Proxy", "Direct"]);
    }

    #[test]
    fn available_tun_stacks_includes_presets_deduplicates_current_and_appends_custom() {
        let mut settings = SettingsContent::default();
        assert_eq!(
            settings.available_tun_stacks(),
            vec!["Mips", "Mixed", "gVisor", "System", "Custom..."]
        );

        settings.tun_stack = "gvisor".into();
        assert_eq!(
            settings.available_tun_stacks(),
            vec!["Mips", "Mixed", "gVisor", "System", "Custom..."]
        );

        settings.tun_stack = "FutureStack".into();
        assert_eq!(
            settings.available_tun_stacks(),
            vec![
                "Mips",
                "Mixed",
                "gVisor",
                "System",
                "FutureStack",
                "Custom..."
            ]
        );
    }

    #[test]
    fn tun_stack_custom_option_opens_input_popup() {
        crate::test_support::block_on(async {
            use crate::tui::Key;
            use crate::tui::popup::Route;
            use ratatui::crossterm::event::KeyModifiers;

            let (tx, mut rx) = UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx.clone(),
                client,
            );
            let content = SettingsContent {
                ops: vec![SettingsOp::TunStackOp],
                tun_stack: "Mips".into(),
                ..Default::default()
            };
            let mut host = crate::tui::page::Host::new(content, tx, MonitorView::default());
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).unwrap();
            terminal
                .draw(|f| host.render(f, f.area(), true, false))
                .unwrap();

            host.handle_action(Action::Execute, &mut commands);
            tokio::task::yield_now().await;

            let Some(UiMsg::Popup(mut select_popup)) = rx.try_recv() else {
                panic!("expected SelectPopup on UiBus");
            };
            assert!(matches!(
                select_popup.handle_key_event(&Key {
                    code: KeyCode::End,
                    modifiers: KeyModifiers::NONE,
                }),
                Route::Keep
            ));
            assert!(matches!(
                select_popup.handle_key_event(&Key {
                    code: KeyCode::Enter,
                    modifiers: KeyModifiers::NONE,
                }),
                Route::Send
            ));
            select_popup.send();

            tokio::task::yield_now().await;
            let msg = rx
                .try_recv()
                .expect("selecting Custom... should push Input popup to UiBus");
            assert!(matches!(msg, UiMsg::Popup(_)));
        });
    }

    #[test]
    fn switch_mode_opens_modal_select_popup_instead_of_inline_selector() {
        crate::test_support::block_on(async {
            let (tx, mut rx) = UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx.clone(),
                client,
            );
            let content = SettingsContent {
                ops: vec![SettingsOp::SwitchMode],
                current_mode: "Proxy".into(),
                mode_list: vec!["Rule".into(), "Proxy".into(), "Direct".into()],
                ..Default::default()
            };
            let mut host = crate::tui::page::Host::new(content, tx, MonitorView::default());
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).unwrap();
            terminal
                .draw(|f| host.render(f, f.area(), true, false))
                .unwrap();
            host.handle_action(Action::Execute, &mut commands);
            tokio::task::yield_now().await;
            let msg = rx
                .try_recv()
                .expect("SelectPopup should be pushed to UiBus");
            assert!(matches!(msg, UiMsg::Popup(_)));
        });
    }

    #[test]
    fn offline_monitor_does_not_flip_allow_lan_or_tun_enable() {
        crate::test_support::block_on(async {
            let (tx, _rx) = UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx.clone(),
                client,
            );
            let content = SettingsContent {
                ops: vec![SettingsOp::AllowLan, SettingsOp::TunEnable],
                allow_lan: false,
                tun_enable: true,
                ..Default::default()
            };
            let mut host = crate::tui::page::Host::new(content, tx, MonitorView::default());
            host.handle_action(Action::MoveDown, &mut commands);
            host.handle_action(Action::Execute, &mut commands);
            assert!(!host.page().allow_lan);

            host.handle_action(Action::MoveDown, &mut commands);
            host.handle_action(Action::Execute, &mut commands);
            assert!(host.page().tun_enable);
        });
    }
}
