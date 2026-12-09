use ratatui::{
    text::{Line, Span},
    widgets::ListItem,
};

use super::dev::*;

pub(crate) mod profile;
pub(crate) mod template;

/// Profile and Template. Focus switch stays at the tab, not inside either page.
pub struct FileTab(crate::tui::page::Split<profile::Profile, template::Template>);

impl FileTab {
    pub(in crate::tui) fn with_ctx(ui: UiTx, monitor: MonitorView) -> Self {
        Self(crate::tui::page::Split::default_with(ui, monitor))
    }
}

impl crate::tui::tab::TuiTab for FileTab {
    fn title(&self) -> &'static str {
        "File"
    }

    fn input_scope(&self) -> crate::tui::key::Scope {
        match self.0.focus() {
            crate::tui::page::Side::Left => crate::tui::key::Scope::Profile,
            crate::tui::page::Side::Right => crate::tui::key::Scope::Template,
        }
    }

    fn poll_scope(&self) -> crate::tui::monitor::PollScope {
        self.0.poll_scope()
    }

    fn handle_action(
        &mut self,
        action: crate::tui::key::Action,
        commands: &mut crate::tui::commands::Commands,
    ) {
        use crate::tui::key::Action::{Profile, Template};
        match action {
            Profile(profile::Action::Switch) | Template(template::Action::Switch) => {
                self.0.toggle_focus()
            }
            Profile(action) => self.0.left_action(action, commands),
            Template(action) => self.0.right_action(action, commands),
            _ => unreachable!("action routed to the wrong page"),
        }
    }

    fn render(&mut self, f: &mut ratatui::Frame, area: ratatui::layout::Rect, notice_active: bool) {
        self.0.render(f, area, notice_active);
    }

    fn deliver(&mut self, event: &crate::tui::event::Event) {
        self.0.deliver(event);
    }

    fn deliver_background(&mut self, event: &crate::tui::event::Event) {
        self.0.deliver_background(event);
    }

    fn sync(&mut self, now: std::time::Instant) {
        self.0.sync(now);
    }

    fn next_tick(&self) -> Option<std::time::Instant> {
        self.0.next_tick()
    }

    fn is_animating(&self) -> bool {
        self.0.is_animating()
    }

    fn poll_tasks(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        self.0.poll_tasks(cx)
    }
}

pub(super) fn visible_indices(items: &[String], filter: &Filter) -> Vec<usize> {
    filter::visible_indices(items, |name| filter.matches(name))
}

pub(super) fn finder_items(items: &[String], filter: &Filter) -> Vec<String> {
    visible_indices(items, filter)
        .into_iter()
        .map(|idx| items[idx].clone())
        .collect()
}

pub(super) fn selected_name<'a>(
    items: &'a [String],
    filter: &Filter,
    state: &ListState,
) -> Option<&'a str> {
    let visible = visible_indices(items, filter);
    filter::selected_visible_index(state.selected(), &visible)
        .and_then(|idx| items.get(idx))
        .map(String::as_str)
}

pub(super) fn apply_finder_target(
    items: &[String],
    filter: &Filter,
    jump_target: &mut Option<String>,
    state: &mut ListState,
) -> Vec<usize> {
    let visible = visible_indices(items, filter);
    if let Some(name) = jump_target.take()
        && let Some(src_index) = items.iter().position(|item| item == &name)
        && let Some(vis_index) = filter::visible_position(&visible, src_index)
    {
        state.select(Some(vis_index));
    }
    filter::clamp_list_state(state, visible.len());
    visible
}

pub(super) async fn prompt_filter<P: 'static>(
    ui: UiTx,
    set: fn(&mut P, Filter),
) -> crate::tui::page::CallBack<P> {
    let filter = tri!(Input::prompt_filter(&ui).await, or_cancel);
    wrapper(move |page: &mut P| set(page, filter))
}

pub(super) async fn prompt_find<P: 'static>(
    title: &'static str,
    items: Vec<String>,
    ui: UiTx,
    set_target: fn(&mut P, Option<String>),
) -> crate::tui::page::CallBack<P> {
    let selected = FzfFinder::new(items.clone())
        .with_title(title)
        .send(&ui)
        .await
        .unwrap_or_default();
    wrapper(move |page: &mut P| {
        set_target(page, selected.and_then(|pos| items.get(pos).cloned()));
    })
}

pub(super) fn path_text(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{
        key::{Action, Keymaps, Match, Matcher, Scope},
        tab::TuiTab,
    };

    #[test]
    fn switching_focus_selects_the_other_panes_bindings_and_help() {
        crate::test_support::block_on(async {
            let maps = Keymaps::from_config(serde_yml::from_str(
                "file:\n  profile: [{on: x, action: Preview, desc: Preview profile}]\n  template: [{on: x, action: Generate, desc: Generate profile}]",
            ).unwrap(), "mihomo").unwrap();
            // No await: background file loading is cancelled when this tab is dropped.
            let mut tab = FileTab::with_ctx(UiTx::noop(), MonitorView::default());
            assert_eq!(tab.poll_scope(), PollScope::None);
            let (tx, _rx) = crate::tui::bus::UiBus::channel();
            let (_coord, client) = crate::tui::term::Coordinator::new(tx.clone());
            let mut commands = crate::tui::commands::Commands::new_for_test(
                crate::scripts::ScriptConfig::test_config(),
                tx,
                client,
            );
            let mut input = Matcher::new(&maps);
            assert_eq!(tab.input_scope(), Scope::Profile);
            for scope in [Scope::Template, Scope::Profile] {
                let current = tab.input_scope();
                let Match::Execute(action) = input.feed(&"l".parse().unwrap(), current, current)
                else {
                    panic!("the pane switch must resolve to an action");
                };
                tab.handle_action(action, &mut commands);
                assert_eq!(tab.input_scope(), scope);
                let result = input.feed(&"x".parse().unwrap(), scope, scope);
                if scope == Scope::Template {
                    assert!(matches!(
                        result,
                        Match::Execute(Action::Template(template::Action::Operation(
                            template::Operation::Generate
                        )))
                    ));
                    assert!(
                        maps.page_bindings(scope)
                            .iter()
                            .any(|b| b.key_text == "x" && b.desc == "Generate profile")
                    );
                } else {
                    assert!(matches!(
                        result,
                        Match::Execute(Action::Profile(profile::Action::Operation(
                            profile::Operation::Preview
                        )))
                    ));
                    assert!(
                        maps.page_bindings(scope)
                            .iter()
                            .any(|b| b.key_text == "x" && b.desc == "Preview profile")
                    );
                }
            }
        });
    }
}
