use ratatui::layout::{Constraint::Ratio, Layout};
use ratatui::prelude::{Frame, Rect};

use super::{Host, Page};
use crate::tui::bus::UiTx;
use crate::tui::event::Event;
use crate::tui::monitor::{MonitorView, PollScope};

/// Two-pane container. Deliver events to both panes and actions only to the focused pane.
pub(in crate::tui) struct Split<L: Page, R: Page> {
    left: Host<L>,
    right: Host<R>,
    focus: Side,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::tui) enum Side {
    #[default]
    Left,
    Right,
}

impl<L: Page, R: Page> Split<L, R> {
    pub fn default_with(ui: UiTx, monitor: MonitorView) -> Self
    where
        L: Default,
        R: Default,
    {
        Self {
            left: Host::default_with(ui.clone(), monitor.clone()),
            right: Host::default_with(ui, monitor),
            focus: Side::Left,
        }
    }

    pub fn poll_scope(&self) -> PollScope {
        match (self.left.poll_scope(), self.right.poll_scope()) {
            (PollScope::Both, _) | (_, PollScope::Both) => PollScope::Both,
            (PollScope::CurrentOnFailure, _) | (_, PollScope::CurrentOnFailure) => {
                PollScope::CurrentOnFailure
            }
            (PollScope::None, PollScope::None) => PollScope::None,
        }
    }

    pub fn deliver(&mut self, event: &Event) {
        self.left.deliver(event);
        self.right.deliver(event);
    }

    pub fn deliver_background(&mut self, event: &Event) {
        self.left.deliver_background(event);
        self.right.deliver_background(event);
    }

    pub fn sync(&mut self, now: std::time::Instant) {
        self.left.sync(now);
        self.right.sync(now);
    }

    pub fn next_tick(&self) -> Option<std::time::Instant> {
        [self.left.next_tick(), self.right.next_tick()]
            .into_iter()
            .flatten()
            .min()
    }

    pub fn is_animating(&self) -> bool {
        self.left.is_animating() || self.right.is_animating()
    }

    pub fn poll_tasks(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        if self.left.poll_tasks(cx).is_ready() || self.right.poll_tasks(cx).is_ready() {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    }

    /// Give the focused pane 7/10 of the space and the other pane 3/10.
    pub fn render(&mut self, f: &mut Frame, area: Rect, notice_active: bool) {
        let cons = if self.focus == Side::Left {
            [Ratio(7, 10), Ratio(3, 10)]
        } else {
            [Ratio(3, 10), Ratio(7, 10)]
        };
        let hori = Layout::horizontal(cons).split(area);
        self.left
            .render(f, hori[0], self.focus == Side::Left, notice_active);
        self.right
            .render(f, hori[1], self.focus == Side::Right, notice_active);
    }

    pub fn left_action(
        &mut self,
        action: L::Action,
        commands: &mut crate::tui::commands::Commands,
    ) {
        self.left.handle_action(action, commands);
    }

    pub fn right_action(
        &mut self,
        action: R::Action,
        commands: &mut crate::tui::commands::Commands,
    ) {
        self.right.handle_action(action, commands);
    }

    pub fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
    }

    pub fn focus(&self) -> Side {
        self.focus
    }
}
