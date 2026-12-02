use super::super::dev::*;
use crate::functions::restful::proxies::{self};
use std::cell::Cell;
use std::time::{Duration, Instant};

use super::tree::{NodeItem, NodeType, ProxyTree, SortMode};

#[derive(Default)]
pub(super) struct Proxies {
    pub tree: ProxyTree,
    pub proxies: proxies::ProxyCatalog,
    pub error: Option<String>,
    pub testing_since: Option<Instant>,
    pub jump_target: Cell<Option<SelectionKey>>,
    pub filter: Option<String>,
}

type SelectionKey = (String, Option<String>, NodeType);

impl Proxies {
    pub(super) fn matches_filter(&self, node: &NodeItem) -> bool {
        self.filter
            .as_deref()
            .is_none_or(|pat| node.name.to_lowercase().contains(&pat.to_lowercase()))
    }

    pub(super) fn filtered_indices(&self) -> Vec<usize> {
        self.tree
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| self.matches_filter(node))
            .map(|(i, _)| i)
            .collect()
    }

    pub(super) fn finder_items(
        &self,
        parent_filter: Option<&Option<String>>,
    ) -> Vec<(String, usize)> {
        self.tree
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                parent_filter.is_none_or(|parent| &n.parent == parent) && self.matches_filter(n)
            })
            .map(|(i, n)| (Self::fzf_display(n), i))
            .collect()
    }

    fn apply_finder_target(&self, state: &mut ListState) {
        if let Some(target) = self.jump_target.take() {
            let mut found = ListState::default();
            self.restore_selection(Some(target), &mut found);
            // A removed or filtered-out target cancels the jump; keep the current page selection.
            if let Some(index) = found
                .selected()
                .filter(|&i| self.tree.node_at(i).is_some_and(|n| self.matches_filter(n)))
            {
                state.select(Some(index));
            }
        }
    }

    fn resolve_group_for_sort(&self, cursor: usize) -> Option<String> {
        let node = self.tree.node_at(cursor)?;
        match node.node_type {
            NodeType::Folder => Some(node.name.clone()),
            NodeType::Link | NodeType::File => node.parent.clone(),
        }
    }

    fn fzf_display(node: &NodeItem) -> String {
        let mut s = node.name.clone();
        if !node.proxy_type.is_empty() {
            s.push_str(&format!("  [{}]", node.proxy_type));
        }
        if node.node_type != NodeType::Folder {
            if node.tcp {
                s.push_str(" TCP");
            }
            if node.udp {
                s.push_str(" UDP");
            }
        }
        if let Some(d) = node.delay {
            let delay_str = if d == 0 {
                "  FAIL".to_owned()
            } else {
                format!("  {}ms", d)
            };
            s.push_str(&delay_str);
        }
        if node.ambiguous {
            s.push_str("  (ambiguous name)");
        }
        s
    }

    pub(crate) fn selection_key(&self, state: &ListState) -> Option<SelectionKey> {
        state
            .selected()
            .and_then(|i| self.tree.node_at(i))
            .map(|n| (n.name.clone(), n.parent.clone(), n.node_type.clone()))
    }

    pub(crate) fn restore_selection(&self, key: Option<SelectionKey>, state: &mut ListState) {
        state.select(None);
        if let Some((name, parent, ntype)) = key
            && let Some(idx) = self
                .tree
                .nodes
                .iter()
                .position(|n| n.name == name && n.parent == parent && n.node_type == ntype)
        {
            state.select(Some(idx));
        }
    }

    fn handle_sort(&mut self, current: usize, sort_mode: super::Sort, state: &mut ListState) {
        match sort_mode {
            super::Sort::ByName => {
                if let Some(group_name) = self.resolve_group_for_sort(current)
                    && let Some(idx) = self.tree.find_folder_index(&group_name)
                {
                    let new_mode = if self.tree.nodes[idx].sort_mode == SortMode::ByName {
                        SortMode::None
                    } else {
                        SortMode::ByName
                    };
                    self.tree.nodes[idx].sort_mode = new_mode;
                    let key = self.selection_key(state);
                    self.tree.rebuild_from_proxies(&self.proxies);
                    self.restore_selection(key, state);
                }
            }
            super::Sort::ByDelay => {
                if let Some(group_name) = self.resolve_group_for_sort(current)
                    && let Some(idx) = self.tree.find_folder_index(&group_name)
                {
                    let new_mode = if self.tree.nodes[idx].sort_mode == SortMode::ByDelay {
                        SortMode::None
                    } else {
                        SortMode::ByDelay
                    };
                    self.tree.nodes[idx].sort_mode = new_mode;
                    let key = self.selection_key(state);
                    self.tree.rebuild_from_proxies(&self.proxies);
                    self.restore_selection(key, state);
                }
            }
            super::Sort::Reset => {
                if let Some(group_name) = self.resolve_group_for_sort(current)
                    && let Some(idx) = self.tree.find_folder_index(&group_name)
                {
                    self.tree.nodes[idx].sort_mode = SortMode::None;
                    let key = self.selection_key(state);
                    self.tree.rebuild_from_proxies(&self.proxies);
                    self.restore_selection(key, state);
                }
            }
            super::Sort::GlobalByName => {
                let all_by_name = self
                    .tree
                    .nodes
                    .iter()
                    .filter(|n| n.node_type == NodeType::Folder)
                    .all(|n| n.sort_mode == SortMode::ByName);
                let new_mode = if all_by_name {
                    SortMode::None
                } else {
                    SortMode::ByName
                };
                for node in &mut self.tree.nodes {
                    if node.node_type == NodeType::Folder {
                        node.sort_mode = new_mode;
                    }
                }
                let key = self.selection_key(state);
                self.tree.rebuild_from_proxies(&self.proxies);
                self.restore_selection(key, state);
            }
            super::Sort::GlobalByDelay => {
                let all_by_delay = self
                    .tree
                    .nodes
                    .iter()
                    .filter(|n| n.node_type == NodeType::Folder)
                    .all(|n| n.sort_mode == SortMode::ByDelay);
                let new_mode = if all_by_delay {
                    SortMode::None
                } else {
                    SortMode::ByDelay
                };
                for node in &mut self.tree.nodes {
                    if node.node_type == NodeType::Folder {
                        node.sort_mode = new_mode;
                    }
                }
                let key = self.selection_key(state);
                self.tree.rebuild_from_proxies(&self.proxies);
                self.restore_selection(key, state);
            }
            super::Sort::GlobalReset => {
                for node in &mut self.tree.nodes {
                    if node.node_type == NodeType::Folder {
                        node.sort_mode = SortMode::None;
                    }
                }
                let key = self.selection_key(state);
                self.tree.rebuild_from_proxies(&self.proxies);
                self.restore_selection(key, state);
            }
        }
    }
}

impl Page for Proxies {
    type Action = super::Action;
    type State = ListState;
    const TITLE: &str = "Proxies";
    const TICK: Option<Duration> = Some(Duration::from_secs(5));

    fn on_event(&mut self, event: &Event, cx: &mut Cx<Self>) {
        match event {
            Event::Shown
            | Event::Tick
            | Event::Core(CoreEvent::StatusChanged(_) | CoreEvent::ConfigChanged) => {
                self.reload(cx)
            }
            _ => {}
        }
    }

    fn on_action(&mut self, action: super::Action, cx: &mut Cx<Self>, state: &mut Self::State) {
        let current = state.selected().unwrap_or(0);

        match action {
            super::Action::MoveUp => {
                let visible = self.filtered_indices();
                if let Some(&prev) = visible.iter().rev().find(|&&i| i < current) {
                    state.select(Some(prev));
                }
            }
            super::Action::MoveDown => {
                let visible = self.filtered_indices();
                if let Some(&next) = visible.iter().find(|&&i| i > current) {
                    state.select(Some(next));
                }
            }
            super::Action::GoTop => {
                if let Some(&first) = self.filtered_indices().first() {
                    state.select(Some(first));
                }
            }
            super::Action::GoBottom => {
                if let Some(&last) = self.filtered_indices().last() {
                    state.select(Some(last));
                }
            }
            super::Action::Parent => {
                let info = self.tree.node_at(current).map(|n| n.parent.clone());
                if let Some(Some(ref parent)) = info
                    && let Some(idx) = self.tree.find_folder_index(parent)
                {
                    state.select(Some(idx));
                }
            }
            super::Action::Expand => {
                let info = self
                    .tree
                    .node_at(current)
                    .map(|n| (n.name.clone(), n.node_type.clone(), n.parent.clone()));
                if let Some((name, ntype, _parent)) = info {
                    match ntype {
                        NodeType::Folder => self.tree.expand_at(&name, &self.proxies),
                        NodeType::Link => {
                            if let Some(idx) = self.tree.find_folder_index(&name) {
                                state.select(Some(idx));
                            }
                        }
                        NodeType::File => {}
                    }
                }
            }
            super::Action::Select => {
                let info = self
                    .tree
                    .node_at(current)
                    .map(|n| (n.name.clone(), n.node_type.clone(), n.parent.clone()));
                if let Some((name, ntype, parent)) = info {
                    match ntype {
                        NodeType::Folder => {
                            self.tree.toggle_expand_at(&name, &self.proxies);
                        }
                        NodeType::Link | NodeType::File => {
                            if let Some(ref parent) = parent {
                                self.select_inline(parent.clone(), name, cx);
                            }
                        }
                    }
                }
            }
            super::Action::CollapseAll => {
                let key = self.selection_key(state);
                self.tree.collapse_all(&self.proxies);
                self.restore_selection(key, state);
            }
            super::Action::ExpandAll => {
                let key = self.selection_key(state);
                self.tree.expand_all(&self.proxies);
                self.restore_selection(key, state);
            }
            super::Action::Refresh => self.reload(cx),
            super::Action::Sort(sort_mode) => self.handle_sort(current, sort_mode, state),
            super::Action::TestDelay => {
                let info = self
                    .tree
                    .node_at(current)
                    .map(|n| (n.name.clone(), n.node_type.clone()));
                if let Some((name, ntype)) = info {
                    self.test_delay(name, ntype, cx);
                }
            }
            super::Action::TestAllDelay => self.test_all_delay(cx),
            super::Action::Search => {
                async move {
                    let filter = tri!(
                        Input::new()
                            .with_title("Filter".to_owned())
                            .build_and_send()
                            .await,
                        or_cancel
                    );
                    wrapper(move |content: &mut Self| {
                        content.filter = (!filter.is_empty()).then_some(filter);
                    })
                }
                .spawn_at(cx);
            }
            super::Action::FzfFind => {
                let items = self.finder_items(None);
                self.fzf_find(items, cx);
            }
            super::Action::GroupSelect => {
                let node = self.tree.node_at(current);
                let parent = node.and_then(|n| n.parent.clone());
                let group_name = parent.as_deref().unwrap_or("top");
                let prompt = format!("Select in {group_name}");
                let items = self.finder_items(Some(&parent));
                if !items.is_empty() {
                    self.fzf_find_with_prompt(items, prompt, cx);
                }
            }
        }
    }

    fn render(&self, f: &mut Frame, area: Rect, state: &mut Self::State, _focused: bool) {
        self.apply_finder_target(state);
        super::render::render(self, f, area, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::restful::proxies::ProxyCatalog;
    use ratatui::widgets::ListState;

    fn load_fixture() -> (Proxies, ListState) {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/apidata/mihomo/proxies.json"
        );
        let data = std::fs::read_to_string(path).unwrap();
        let response: ProxyCatalog = serde_json::from_str(&data).unwrap();
        let content = Proxies {
            tree: ProxyTree::build(response.clone()),
            proxies: response,
            ..Default::default()
        };
        let mut state = ListState::default();
        state.select(Some(0));
        (content, state)
    }

    #[test]
    fn selection_key_returns_folder_identity() {
        let (content, mut state) = load_fixture();
        let folder_idx = content
            .tree
            .nodes
            .iter()
            .position(|n| n.node_type == NodeType::Folder && n.name == "Sl-hajimi")
            .unwrap();
        state.select(Some(folder_idx));
        let key = content.selection_key(&state).unwrap();
        assert_eq!(key.0, "Sl-hajimi");
        assert_eq!(key.2, NodeType::Folder);
    }

    #[test]
    fn selection_key_none_when_no_selection() {
        let (content, state) = load_fixture();
        let mut s = state;
        s.select(None);
        assert!(content.selection_key(&s).is_none());
    }

    #[test]
    fn restore_selection_finds_node() {
        let (content, mut state) = load_fixture();
        let folder_idx = content
            .tree
            .nodes
            .iter()
            .position(|n| n.node_type == NodeType::Folder && n.name == "Sl-hajimi")
            .unwrap();
        let node = content.tree.node_at(folder_idx).unwrap();
        let key = (
            node.name.clone(),
            node.parent.clone(),
            node.node_type.clone(),
        );
        state.select(None);
        content.restore_selection(Some(key), &mut state);
        assert_eq!(state.selected(), Some(folder_idx));
    }

    #[test]
    fn restore_selection_none_clears_selection() {
        let (content, mut state) = load_fixture();
        content.restore_selection(None, &mut state);
        assert!(state.selected().is_none());
    }

    #[test]
    fn finder_identity_survives_reordering_and_does_not_match_another_group() {
        let (mut content, mut state) = load_fixture();
        let mut node = content.tree.nodes[0].clone();
        node.parent = Some("first group".into());
        let mut other = node.clone();
        other.parent = Some("second group".into());
        let mut third = node.clone();
        third.name = "third node".into();
        content.tree.nodes = vec![node, other, third];
        state.select(Some(0));
        let target = content.selection_key(&state);

        content.jump_target.set(target.clone());
        content.tree.nodes.swap(0, 2);
        content.apply_finder_target(&mut state);
        assert_eq!(state.selected(), Some(2));

        state.select(Some(1));
        content.jump_target.set(target);
        content.tree.nodes.pop();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true))
            .unwrap();
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn resolve_group_for_sort_returns_folder_name() {
        let (content, _) = load_fixture();
        let folder_idx = content
            .tree
            .nodes
            .iter()
            .position(|n| n.node_type == NodeType::Folder && n.name == "Entry")
            .unwrap();
        let group = content.resolve_group_for_sort(folder_idx).unwrap();
        assert_eq!(group, "Entry");
    }

    #[test]
    fn resolve_group_for_sort_returns_parent_for_child() {
        let (mut content, mut state) = load_fixture();

        // Expand the first folder to reveal its children
        let folder_idx = content
            .tree
            .nodes
            .iter()
            .position(|n| n.node_type == NodeType::Folder && n.name == "Entry")
            .unwrap();
        state.select(Some(folder_idx));
        let key = content.selection_key(&state).unwrap();
        content.tree.expand_at("Entry", &content.proxies);
        content.tree.rebuild_from_proxies(&content.proxies);
        content.restore_selection(Some(key), &mut state);

        // Now find a child under Entry
        let child_idx = content
            .tree
            .nodes
            .iter()
            .position(|n| n.name == "Sl-hajimi" && n.parent.as_deref() == Some("Entry"))
            .expect("Sl-pvd0 should exist as child of Entry after expand");
        let group = content.resolve_group_for_sort(child_idx).unwrap();
        assert_eq!(group, "Entry");
    }

    #[test]
    fn fzf_display_includes_proxy_type() {
        let node = NodeItem {
            name: "test-proxy".into(),
            node_type: NodeType::Link,
            parent: None,
            proxy_type: "vmess".into(),
            depth: 0,
            delay: None,
            ambiguous: false,
            expanded: false,
            is_now: false,
            sort_mode: SortMode::None,
            tcp: false,
            udp: false,
        };
        let display = Proxies::fzf_display(&node);
        assert!(display.contains("[vmess]"));
        assert!(display.contains("test-proxy"));
    }

    #[test]
    fn fzf_display_includes_tcp_udp() {
        let node = NodeItem {
            name: "test-proxy".into(),
            node_type: NodeType::Link,
            parent: None,
            proxy_type: "".into(),
            depth: 0,
            delay: None,
            ambiguous: false,
            expanded: false,
            is_now: false,
            sort_mode: SortMode::None,
            tcp: true,
            udp: true,
        };
        let display = Proxies::fzf_display(&node);
        assert!(display.contains("TCP"));
        assert!(display.contains("UDP"));
    }

    #[test]
    fn fzf_display_folder_omits_tcp_udp() {
        let node = NodeItem {
            name: "TestGroup".into(),
            node_type: NodeType::Folder,
            parent: None,
            proxy_type: "".into(),
            depth: 0,
            delay: None,
            ambiguous: false,
            expanded: false,
            is_now: false,
            sort_mode: SortMode::None,
            tcp: true,
            udp: false,
        };
        let display = Proxies::fzf_display(&node);
        assert!(!display.contains("TCP"));
        assert!(!display.contains("UDP"));
    }

    #[test]
    fn filtered_finder_and_navigation_preserve_filter_and_tree_selection_across_renders() {
        let (mut content, _) = load_fixture();
        content.tree.expand_all(&content.proxies);
        content.filter = Some("hajimi".into());

        let expected = content.filtered_indices();
        assert!(
            expected.len() >= 2,
            "expected multiple matches: {expected:?}"
        );

        let finder = content.finder_items(None);
        let finder_indices: Vec<usize> = finder.iter().map(|(_, i)| *i).collect();
        assert_eq!(finder_indices, expected);

        let second_idx = expected[1];
        let target = content.selection_key(&ListState::default().with_selected(Some(second_idx)));
        content.jump_target.set(target);

        let mut host = crate::tui::page::Host::new(content);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 12)).unwrap();
        // Render twice to ensure filtered rendering does not overwrite tree-node selection.
        for _ in 0..2 {
            terminal
                .draw(|frame| host.render(frame, frame.area(), true))
                .unwrap();
        }
        assert_eq!(host.page().filter.as_deref(), Some("hajimi"));

        let mut cmds = crate::tui::commands::Commands::default();
        host.handle_action(super::super::Action::MoveUp, &mut cmds);
        terminal
            .draw(|frame| host.render(frame, frame.area(), true))
            .unwrap();
        host.handle_action(super::super::Action::MoveDown, &mut cmds);

        let mut direct_state = ListState::default().with_selected(Some(second_idx));
        let (mut direct_content, _) = load_fixture();
        direct_content.tree.expand_all(&direct_content.proxies);
        direct_content.filter = Some("hajimi".into());
        for _ in 0..2 {
            terminal
                .draw(|frame| direct_content.render(frame, frame.area(), &mut direct_state, true))
                .unwrap();
        }
        assert_eq!(direct_state.selected(), Some(second_idx));
    }
}
