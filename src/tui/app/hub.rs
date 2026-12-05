use std::sync::Arc;
use std::time::Instant;

use crate::config::CoreType;
use crate::scripts::ScriptConfig;
use crate::tui::bus::UiTx;
use crate::tui::event::{CoreEvent, Event};
use crate::tui::monitor::MonitorView;
use crate::tui::tab::TuiTab;
use crate::tui::tab::prelude::*;

pub(in crate::tui::app) struct Hub {
    /// Order matches TabTarget::ALL.
    tabs: Vec<Tab>,
    shown: usize,
}

impl Hub {
    pub fn new(
        core: CoreType,
        scripts: Arc<Result<ScriptConfig, String>>,
        ui: UiTx,
        monitor: MonitorView,
    ) -> Self {
        Self {
            tabs: vec![
                StatusTab::with_ctx(ui.clone(), monitor.clone()).into(),
                FileTab::with_ctx(ui.clone(), monitor.clone()).into(),
                ProxiesTab::with_ctx(ui.clone(), monitor.clone()).into(),
                ConnectionsTab::with_ctx(ui.clone(), monitor.clone()).into(),
                LogsTab::with_ctx(ui.clone(), monitor.clone()).into(),
                SettingsTab::with_ctx(ui.clone(), monitor.clone()).into(),
                CoreSrvCtlTab::new(core, scripts, ui, monitor).into(),
            ],
            shown: 0,
        }
    }

    /// Deliver Init to every tab, then Shown to the first tab.
    pub fn start(&mut self) {
        for tab in &mut self.tabs {
            tab.deliver(&Event::Init);
        }
        self.tabs[self.shown].deliver(&Event::Shown);
    }

    /// Deliver Hidden to the old tab and Shown to the new tab.
    pub fn show(&mut self, index: usize) {
        if index == self.shown {
            return;
        }
        self.tabs[self.shown].deliver(&Event::Hidden);
        self.shown = index;
        self.tabs[self.shown].deliver(&Event::Shown);
    }

    /// Deliver a broadcast to the visible tab and core status updates to hidden tabs so background
    /// streams (such as Logs) can disconnect immediately when the core goes offline.
    pub fn dispatch(&mut self, event: &Event) {
        debug_assert!(matches!(event, Event::Core(_) | Event::File(_)));
        self.tabs[self.shown].deliver(event);
        if matches!(event, Event::Core(CoreEvent::StatusChanged(_))) {
            for (idx, tab) in self.tabs.iter_mut().enumerate() {
                if idx != self.shown {
                    tab.deliver_background(event);
                }
            }
        }
    }

    /// Each frame, all tabs apply callbacks and visible pages check Tick.
    pub fn sync(&mut self) {
        let now = Instant::now();
        for tab in &mut self.tabs {
            tab.sync(now);
        }
    }

    pub fn next_tick(&self) -> Option<Instant> {
        self.tabs[self.shown].next_tick()
    }

    pub fn is_animating(&self) -> bool {
        self.tabs[self.shown].is_animating()
    }

    pub fn poll_tasks(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        for tab in &mut self.tabs {
            if tab.poll_tasks(cx).is_ready() {
                return std::task::Poll::Ready(());
            }
        }
        std::task::Poll::Pending
    }

    pub fn shown(&mut self) -> &mut Tab {
        &mut self.tabs[self.shown]
    }

    pub fn shown_ref(&self) -> &Tab {
        &self.tabs[self.shown]
    }

    pub fn shown_index(&self) -> usize {
        self.shown
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn titles(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.tabs.iter().map(TuiTab::title)
    }
}
