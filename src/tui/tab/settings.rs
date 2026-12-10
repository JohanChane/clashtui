use super::dev::*;
use crate::config::{CONFIG, CoreType};
use ratatui::{
    text::{Line, Span},
    widgets::{ListItem, Paragraph},
};

pub(in crate::tui) fn default_bindings() -> DefaultBindings<Action> {
    DefaultBindings::new().with_keys([
        (KeyCode::Enter, Action::Execute),
        (KeyCode::Up, Action::MoveUp),
        (KeyCode::Down, Action::MoveDown),
        (KeyCode::Char('k'), Action::MoveUp),
        (KeyCode::Char('j'), Action::MoveDown),
    ])
}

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
            ops.extend([
                Self::AllowLan,
                Self::TunEnable,
                Self::TunStackOp,
                Self::FlushFakeIP,
                Self::FlushDNSCache,
                Self::UpdateGeo,
            ]);
        }
        ops
    }
}

const DEFAULT_TUN_STACKS: &[&str] = &["Mips", "Mixed", "gVisor", "System"];
const CUSTOM_TUN_STACK: &str = "Custom...";

fn default_modes() -> Vec<String> {
    vec!["Rule".into(), "Global".into(), "Direct".into()]
}

fn patch_config(payload: serde_json::Value, ui: &UiTx) -> anyhow::Result<()> {
    crate::api::config::patch(payload.to_string())?;
    ui.emit(CoreEvent::ConfigChanged);
    Ok(())
}

async fn run_patch(monitor: MonitorView, ui: UiTx, payload: serde_json::Value) -> Option<()> {
    if monitor.status().ready().is_err() {
        return None;
    }
    let ui_bg = ui.clone();
    match tokio::task::spawn_blocking(move || patch_config(payload, &ui_bg))
        .await
        .unwrap()
    {
        Ok(()) => Some(()),
        Err(e) => {
            Confirm::err(&ui, e);
            None
        }
    }
}

#[derive(Default)]
pub(in crate::tui) struct Settings {
    ops: Vec<SettingsOp>,
    current_mode: String,
    mode_list: Vec<String>,
    allow_lan: bool,
    tun_enable: bool,
    tun_stack: String,
    error: Option<String>,
}

impl Settings {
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

    fn toggle_bool_setting(
        &mut self,
        cx: &mut ActionCx<'_, Self>,
        slot: fn(&mut Self) -> &mut bool,
        build_payload: fn(bool) -> serde_json::Value,
    ) {
        if cx.monitor().status().ready().is_err() {
            return;
        }
        let prev_val = *slot(self);
        let new_val = !prev_val;
        *slot(self) = new_val;
        let ui = cx.ui().clone();
        let monitor = cx.monitor().clone();
        let payload = build_payload(new_val);
        cx.spawn(async move {
            let applied = run_patch(monitor, ui, payload).await.is_some();
            move |c: &mut Self| {
                *slot(c) = if applied { new_val } else { prev_val };
            }
        });
    }

    fn run_api_notice(
        cx: &mut ActionCx<'_, Self>,
        op: fn() -> anyhow::Result<()>,
        notice: &'static str,
    ) {
        let ui = cx.ui().clone();
        let monitor = cx.monitor().clone();
        cx.spawn_task(async move {
            if monitor.status().ready().is_err() {
                return;
            }
            match tokio::task::spawn_blocking(op).await.unwrap() {
                Ok(()) => ui.notice(notice),
                Err(e) => Confirm::err(&ui, e),
            }
        });
    }
}

impl Page for Settings {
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
                let Some(op) = state.selected().and_then(|idx| self.ops.get(idx)).copied() else {
                    return;
                };
                match op {
                    SettingsOp::SwitchMode => {
                        let modes = self.available_modes();
                        let initial = modes
                            .iter()
                            .position(|m| m.eq_ignore_ascii_case(&self.current_mode));
                        let ui = cx.ui().clone();
                        let monitor = cx.monitor().clone();
                        cx.spawn_opt(async move {
                            let idx = SelectPopup::new(modes.clone(), initial)
                                .with_title("Mode")
                                .send(&ui)
                                .await
                                .ok()?;
                            let mode = modes.get(idx)?.clone();
                            run_patch(monitor, ui, serde_json::json!({"mode": mode})).await?;
                            Some(move |c: &mut Self| c.current_mode = mode)
                        });
                    }
                    SettingsOp::AllowLan => self.toggle_bool_setting(
                        cx,
                        |c| &mut c.allow_lan,
                        |v| serde_json::json!({"allow-lan": v}),
                    ),
                    SettingsOp::TunEnable => self.toggle_bool_setting(
                        cx,
                        |c| &mut c.tun_enable,
                        |v| serde_json::json!({"tun": {"enable": v}}),
                    ),
                    SettingsOp::TunStackOp => {
                        let stacks = self.available_tun_stacks();
                        let custom_idx = stacks.len() - 1;
                        let initial = stacks[..custom_idx]
                            .iter()
                            .position(|s| s.eq_ignore_ascii_case(&self.tun_stack));
                        let ui = cx.ui().clone();
                        let monitor = cx.monitor().clone();
                        cx.spawn_opt(async move {
                            let idx = SelectPopup::new(stacks.clone(), initial)
                                .with_title("TUN Stack")
                                .send(&ui)
                                .await
                                .ok()?;
                            let stack = if idx == custom_idx {
                                let input = Input::new()
                                    .with_title("Custom TUN Stack".to_owned())
                                    .send(&ui)
                                    .await
                                    .ok()?;
                                let trimmed = input.trim();
                                if trimmed.is_empty() {
                                    return None;
                                }
                                trimmed.to_owned()
                            } else {
                                stacks.get(idx)?.clone()
                            };
                            run_patch(monitor, ui, serde_json::json!({"tun": {"stack": stack}}))
                                .await?;
                            Some(move |c: &mut Self| c.tun_stack = stack)
                        });
                    }
                    SettingsOp::FlushFakeIP => Self::run_api_notice(
                        cx,
                        crate::api::cache::flush_fakeip,
                        "Fake-IP cache flushed",
                    ),
                    SettingsOp::FlushDNSCache => {
                        Self::run_api_notice(cx, crate::api::cache::flush_dns, "DNS cache flushed")
                    }
                    SettingsOp::UpdateGeo => Self::run_api_notice(
                        cx,
                        crate::api::geo::upgrade_geo,
                        "GEO database updated",
                    ),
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
        let base_block = Block::bordered()
            .border_style(Theme::get().settings.border)
            .title(Self::TITLE);

        if let Err(reason) = cx.monitor.status().ready() {
            f.render_widget(Paragraph::new(reason).block(base_block), area);
            return;
        }
        if let Some(ref err) = self.error
            && self.current_mode.is_empty()
        {
            f.render_widget(Paragraph::new(err.as_str()).block(base_block), area);
            return;
        }

        let mut footer = Footer::new();
        if let Some(ref err) = self.error {
            footer = footer.left(err.as_str());
        }
        let block = footer.apply(base_block, cx.notice_active);

        let value_style = Theme::get().settings.muted;
        let items: Vec<ListItem> = self
            .ops
            .iter()
            .map(|op| {
                let (name, current) = match op {
                    SettingsOp::SwitchMode => ("Mode", self.current_mode.as_str()),
                    SettingsOp::AllowLan => {
                        ("Allow LAN", if self.allow_lan { "Yes" } else { "No" })
                    }
                    SettingsOp::TunEnable => ("TUN", if self.tun_enable { "Yes" } else { "No" }),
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

        let list = List::new(items)
            .block(block)
            .highlight_style(Theme::get().settings.highlight);

        f.render_stateful_widget(list, area, state);
    }
}

impl Settings {
    fn load(&mut self, cx: &mut EventCx<'_, Self>) {
        if cx.monitor().status().ready().is_err() {
            self.current_mode.clear();
            self.mode_list.clear();
            self.allow_lan = false;
            self.tun_enable = false;
            self.tun_stack.clear();
            self.error = None;
            return;
        }
        cx.spawn(async move {
            let result = tokio::task::spawn_blocking(crate::api::config::fetch)
                .await
                .unwrap();
            move |c: &mut Self| match result {
                Ok(config) => {
                    c.current_mode = config.mode;
                    c.mode_list = config.mode_list.unwrap_or_default();
                    c.allow_lan = config.allow_lan.unwrap_or(false);
                    c.tun_enable = config.tun.as_ref().is_some_and(|t| t.enable);
                    c.tun_stack = config
                        .tun
                        .as_ref()
                        .map(|t| t.stack.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Mixed")
                        .to_owned();
                    c.error = None;
                }
                Err(e) => c.error = Some(e.to_string()),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::event::{UiBus, UiMsg};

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
        let mut settings = Settings::default();
        assert_eq!(settings.available_modes(), vec!["Rule", "Global", "Direct"]);

        settings.mode_list = vec!["Rule".into(), "Proxy".into(), "Direct".into()];
        assert_eq!(settings.available_modes(), vec!["Rule", "Proxy", "Direct"]);
    }

    #[test]
    fn available_tun_stacks_includes_presets_deduplicates_current_and_appends_custom() {
        let mut settings = Settings::default();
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
            let content = Settings {
                ops: vec![SettingsOp::TunStackOp],
                tun_stack: "Mips".into(),
                ..Default::default()
            };
            let mut host = Host::new(content, tx, MonitorView::default());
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
            let content = Settings {
                ops: vec![SettingsOp::SwitchMode],
                current_mode: "Proxy".into(),
                mode_list: vec!["Rule".into(), "Proxy".into(), "Direct".into()],
                ..Default::default()
            };
            let mut host = Host::new(content, tx, MonitorView::default());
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
    fn offline_monitor_does_not_flip_allow_lan_or_tun_enable_and_load_errors_render_inline() {
        crate::test_support::block_on(async {
            let (tx, mut rx) = UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx.clone(),
                client,
            );
            let content = Settings {
                ops: vec![SettingsOp::AllowLan, SettingsOp::TunEnable],
                allow_lan: false,
                tun_enable: true,
                error: Some("API timeout".into()),
                ..Default::default()
            };
            let monitor = MonitorView::default();
            let mut host = Host::new(content, tx, monitor.clone());
            host.handle_action(Action::MoveDown, &mut commands);
            host.handle_action(Action::Execute, &mut commands);
            assert!(!host.page().allow_lan);

            host.handle_action(Action::MoveDown, &mut commands);
            host.handle_action(Action::Execute, &mut commands);
            assert!(host.page().tun_enable);

            monitor.set_status(CoreStatus::Ready {
                version: "1.0".into(),
            });
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 8)).unwrap();
            terminal
                .draw(|f| host.render(f, f.area(), true, false))
                .unwrap();
            assert!(crate::tui::buffer_text(&terminal).contains("API timeout"));
            assert!(rx.try_recv().is_none());
        });
    }
}
