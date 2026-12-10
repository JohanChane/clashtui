use std::task::{Context, Poll};
use std::time::Instant;

use ratatui::{
    layout::{Constraint::Ratio, Layout},
    text::{Line, Span},
    widgets::ListItem,
};

use super::dev::*;
use crate::tui::commands::Commands;
use crate::tui::key::Scope;

pub(in crate::tui) mod profile;
pub(in crate::tui) mod template;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pane {
    #[default]
    Profile,
    Template,
}

/// Two-pane `File` tab owning `Profile` (left) and `Template` (right) directly.
pub(in crate::tui) struct FileTab {
    profile: Host<profile::Profile>,
    template: Host<template::Template>,
    focus: Pane,
}

impl FileTab {
    pub const TITLE: &'static str = "File";

    pub fn new(ui: UiTx, monitor: MonitorView) -> Self {
        Self {
            profile: Host::default_with(ui.clone(), monitor.clone()),
            template: Host::default_with(ui, monitor),
            focus: Pane::Profile,
        }
    }

    pub fn input_scope(&self) -> Scope {
        match self.focus {
            Pane::Profile => Scope::Profile,
            Pane::Template => Scope::Template,
        }
    }

    fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            Pane::Profile => Pane::Template,
            Pane::Template => Pane::Profile,
        };
    }

    pub fn handle_profile_action(&mut self, action: profile::Action, commands: &mut Commands) {
        if action == profile::Action::Switch {
            self.toggle_focus();
        } else {
            self.profile.handle_action(action, commands);
        }
    }

    pub fn handle_template_action(&mut self, action: template::Action, commands: &mut Commands) {
        if action == template::Action::Switch {
            self.toggle_focus();
        } else {
            self.template.handle_action(action, commands);
        }
    }

    pub fn deliver(&mut self, event: &Event) {
        self.profile.deliver(event);
        self.template.deliver(event);
    }

    pub fn deliver_background(&mut self, event: &Event) {
        self.profile.deliver_background(event);
        self.template.deliver_background(event);
    }

    pub fn sync(&mut self, now: Instant) {
        self.profile.sync(now);
        self.template.sync(now);
    }

    pub fn is_animating(&self) -> bool {
        self.profile.is_animating() || self.template.is_animating()
    }

    pub fn poll_tasks(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        if self.profile.poll_tasks(cx).is_ready() || self.template.poll_tasks(cx).is_ready() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }

    /// Focused pane receives 7/10 of horizontal width; unfocused pane receives 3/10.
    pub fn render(&mut self, f: &mut Frame, area: Rect, notice_active: bool) {
        let cons = if self.focus == Pane::Profile {
            [Ratio(7, 10), Ratio(3, 10)]
        } else {
            [Ratio(3, 10), Ratio(7, 10)]
        };
        let hori = Layout::horizontal(cons).split(area);
        self.profile
            .render(f, hori[0], self.focus == Pane::Profile, notice_active);
        self.template
            .render(f, hori[1], self.focus == Pane::Template, notice_active);
    }
}

pub(super) fn visible_indices(items: &[String], list: &FilteredList<String>) -> Vec<usize> {
    list.visible_indices(items, |f, name| f.matches(name))
}

pub(super) fn finder_candidates(
    items: &[String],
    list: &FilteredList<String>,
) -> Vec<(String, String)> {
    visible_indices(items, list)
        .into_iter()
        .map(|idx| {
            let name = items[idx].clone();
            (name.clone(), name)
        })
        .collect()
}

pub(super) fn selected_name<'a>(
    items: &'a [String],
    list: &FilteredList<String>,
    state: &ListState,
) -> Option<&'a str> {
    let visible = visible_indices(items, list);
    filter::selected_visible_index(state.selected(), &visible)
        .and_then(|idx| items.get(idx))
        .map(String::as_str)
}

pub(super) fn resolve_jump(
    items: &[String],
    list: &mut FilteredList<String>,
    state: &mut ListState,
) -> Vec<usize> {
    let visible = visible_indices(items, list);
    list.resolve_list_jump(items, &visible, state, |item, target| item == target);
    visible
}

pub(super) fn path_text(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{
        app::{Action, keymaps_from_config},
        event::UiBus,
        key::{Match, Matcher, Scope},
        tab::Tab,
    };

    #[test]
    fn switching_focus_selects_the_other_panes_bindings_and_help() {
        crate::test_support::block_on(async {
            let maps = keymaps_from_config(
                serde_yml::from_str(
                    "file:\n  profile: [{on: x, action: Preview, desc: Preview profile}]\n  template: [{on: x, action: Generate, desc: Generate profile}]",
                )
                .unwrap(),
                "mihomo",
            )
            .unwrap();
            let mut tab = Tab::Files(FileTab::new(UiTx::noop(), MonitorView::default()));
            assert_eq!(tab.poll_scope(), PollScope::None);
            let (tx, _rx) = UiBus::channel();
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
                        Match::Execute(Action::Template(template::Action::Generate))
                    ));
                    assert!(
                        maps.page_bindings(scope)
                            .iter()
                            .any(|b| b.key_text == "x" && b.desc == "Generate profile")
                    );
                } else {
                    assert!(matches!(
                        result,
                        Match::Execute(Action::Profile(profile::Action::Preview))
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
