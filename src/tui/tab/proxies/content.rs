use super::super::dev::*;
use crate::api::proxies;
use std::time::{Duration, Instant};

use super::Action;
use super::tree::{NodeItem, NodeType, ProxyTree, SortMode};

pub(super) type SelectionKey = (String, Option<String>, NodeType);

#[derive(Default)]
pub(in crate::tui) struct Proxies {
    pub(super) tree: ProxyTree,
    pub(super) proxies: proxies::ProxyCatalog,
    pub(super) error: Option<String>,
    pub(super) testing_since: Option<Instant>,
    pub(super) list: FilteredList<SelectionKey>,
}

impl Proxies {
    pub(super) fn visible_indices(&self) -> Vec<usize> {
        self.list
            .visible_indices(&self.tree.nodes, |f, node| f.matches(&node.name))
    }

    pub(super) fn finder_candidates(
        &self,
        parent_filter: Option<&Option<String>>,
    ) -> Vec<(String, SelectionKey)> {
        self.tree
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                parent_filter.is_none_or(|parent| &n.parent == parent)
                    && self.list.filter.matches(&n.name)
            })
            .filter_map(|(i, n)| Some((Self::fzf_display(n), self.selection_key_at(i)?)))
            .collect()
    }

    pub(super) fn selected_node_index(&self, state: &ListState) -> Option<usize> {
        let visible = self.visible_indices();
        filter::selected_visible_index(state.selected(), &visible)
    }

    fn apply_finder_target(&mut self, state: &mut ListState) {
        if let Some(target) = self.list.jump_target.take() {
            let mut found = ListState::default();
            self.restore_selection(Some(target), &mut found);
            // A removed target cancels the jump; keep the current page selection.
            if let Some(index) = found.selected() {
                state.select(Some(index));
            }
        }
    }

    pub(super) fn resolve_group_for_sort(&self, node_idx: usize) -> Option<String> {
        self.tree
            .node_at(node_idx)
            .and_then(NodeItem::group_name)
            .map(str::to_owned)
    }

    fn fzf_display(node: &NodeItem) -> String {
        let mut s = node.name.clone();
        if let Some(badge) = node.type_badge() {
            s.push_str("  ");
            s.push_str(&badge);
        }
        if node.node_type != NodeType::Folder {
            if node.tcp {
                s.push_str(" TCP");
            }
            if node.udp {
                s.push_str(" UDP");
            }
        }
        if let Some(delay) = node.delay_badge() {
            s.push_str(&delay);
        }
        if node.ambiguous {
            s.push_str("  (ambiguous name)");
        }
        s
    }

    pub(super) fn selection_key_at(&self, node_index: usize) -> Option<SelectionKey> {
        self.tree
            .node_at(node_index)
            .map(|n| (n.name.clone(), n.parent.clone(), n.node_type.clone()))
    }

    pub(super) fn selection_key(&self, state: &ListState) -> Option<SelectionKey> {
        self.selected_node_index(state)
            .and_then(|idx| self.selection_key_at(idx))
    }

    pub(super) fn restore_selection(&self, key: Option<SelectionKey>, state: &mut ListState) {
        state.select(None);
        if let Some((name, parent, ntype)) = key
            && let Some(src_idx) = self
                .tree
                .nodes
                .iter()
                .position(|n| n.name == name && n.parent == parent && n.node_type == ntype)
        {
            let visible = self.visible_indices();
            if let Some(vis_idx) = filter::visible_position(&visible, src_idx) {
                state.select(Some(vis_idx));
            }
        }
    }

    fn set_group_sort(&mut self, state: &mut ListState, toggle_to: Option<SortMode>) {
        let Some(idx) = self
            .selected_node_index(state)
            .and_then(|node_idx| self.resolve_group_for_sort(node_idx))
            .and_then(|group_name| self.tree.find_folder_index(&group_name))
        else {
            return;
        };
        self.tree.nodes[idx].sort_mode = match toggle_to {
            Some(target) if self.tree.nodes[idx].sort_mode != target => target,
            _ => SortMode::None,
        };
        let key = self.selection_key(state);
        self.tree.rebuild_from_proxies(&self.proxies);
        self.restore_selection(key, state);
    }

    fn set_global_sort(&mut self, state: &mut ListState, toggle_to: Option<SortMode>) {
        let new_mode = match toggle_to {
            Some(target)
                if !self
                    .tree
                    .nodes
                    .iter()
                    .filter(|n| n.node_type == NodeType::Folder)
                    .all(|n| n.sort_mode == target) =>
            {
                target
            }
            _ => SortMode::None,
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
}

impl Page for Proxies {
    type Action = Action;
    type State = ListState;
    const TITLE: &str = "Proxies";
    const TICK: Option<Duration> = Some(Duration::from_secs(5));

    fn tick_enabled(&self, monitor: &MonitorView) -> bool {
        monitor.status().ready().is_ok()
    }

    fn is_animating(&self) -> bool {
        self.testing_since.is_some()
    }

    fn on_event(&mut self, event: &Event, cx: &mut EventCx<'_, Self>) {
        if matches!(
            event,
            Event::Shown
                | Event::Tick
                | Event::Core(CoreEvent::StatusChanged(_) | CoreEvent::ConfigChanged)
        ) {
            self.reload(cx);
        }
    }

    fn on_action(&mut self, action: Action, cx: &mut ActionCx<'_, Self>, state: &mut Self::State) {
        match action {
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
            Action::Parent => {
                let visible = self.visible_indices();
                let parent = filter::selected_visible_index(state.selected(), &visible)
                    .and_then(|idx| self.tree.node_at(idx))
                    .and_then(|n| n.parent.clone());
                if let Some(parent) = parent
                    && let Some(src_idx) = self.tree.find_folder_index(&parent)
                    && let Some(vis_idx) = filter::visible_position(&visible, src_idx)
                {
                    state.select(Some(vis_idx));
                }
            }
            Action::Expand => {
                let visible = self.visible_indices();
                let info = filter::selected_visible_index(state.selected(), &visible)
                    .and_then(|idx| self.tree.node_at(idx))
                    .map(|n| (n.name.clone(), n.node_type.clone()));
                if let Some((name, ntype)) = info {
                    match ntype {
                        NodeType::Folder => {
                            let key = self.selection_key(state);
                            self.tree.expand_at(&name, &self.proxies);
                            self.restore_selection(key, state);
                        }
                        NodeType::Link => {
                            if let Some(src_idx) = self.tree.find_folder_index(&name)
                                && let Some(vis_idx) = filter::visible_position(&visible, src_idx)
                            {
                                state.select(Some(vis_idx));
                            }
                        }
                        NodeType::File => {}
                    }
                }
            }
            Action::Select => {
                let info = self
                    .selected_node_index(state)
                    .and_then(|idx| self.tree.node_at(idx))
                    .map(|n| (n.name.clone(), n.node_type.clone(), n.parent.clone()));
                if let Some((name, ntype, parent)) = info {
                    match ntype {
                        NodeType::Folder => {
                            let key = self.selection_key(state);
                            self.tree.toggle_expand_at(&name, &self.proxies);
                            self.restore_selection(key, state);
                        }
                        NodeType::Link | NodeType::File => {
                            if let Some(parent) = parent {
                                self.select_inline(parent, name, cx);
                            }
                        }
                    }
                }
            }
            Action::CollapseAll => {
                let key = self.selection_key(state);
                self.tree.collapse_all(&self.proxies);
                self.restore_selection(key, state);
            }
            Action::ExpandAll => {
                let key = self.selection_key(state);
                self.tree.expand_all(&self.proxies);
                self.restore_selection(key, state);
            }
            Action::Refresh => self.reload(cx),
            Action::SortByName => self.set_group_sort(state, Some(SortMode::ByName)),
            Action::SortByDelay => self.set_group_sort(state, Some(SortMode::ByDelay)),
            Action::ResetSort => self.set_group_sort(state, None),
            Action::GlobalSortByName => self.set_global_sort(state, Some(SortMode::ByName)),
            Action::GlobalSortByDelay => self.set_global_sort(state, Some(SortMode::ByDelay)),
            Action::GlobalResetSort => self.set_global_sort(state, None),
            Action::TestDelay => {
                let info = self
                    .selected_node_index(state)
                    .and_then(|idx| self.tree.node_at(idx))
                    .map(|n| (n.name.clone(), n.node_type.clone()));
                if let Some((name, ntype)) = info {
                    self.test_delay(name, ntype, cx);
                }
            }
            Action::TestAllDelay => self.test_all_delay(cx),
            Action::Search => FilteredList::prompt_search(cx, |p| &mut p.list),
            Action::FzfFind => {
                let candidates = self.finder_candidates(None);
                FilteredList::prompt_fzf(cx, "Find Proxy", candidates, |p| &mut p.list);
            }
            Action::GroupSelect => {
                let parent = self
                    .selected_node_index(state)
                    .and_then(|idx| self.tree.node_at(idx))
                    .and_then(|n| n.parent.clone());
                let prompt = format!("Select in {}", parent.as_deref().unwrap_or("top"));
                let candidates = self.finder_candidates(Some(&parent));
                if !candidates.is_empty() {
                    FilteredList::prompt_fzf(cx, prompt, candidates, |p| &mut p.list);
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
        self.apply_finder_target(state);
        super::render::render(self, f, area, state, cx.notice_active);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::proxies::ProxyCatalog;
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
    fn selection_key_roundtrips_and_handles_none() {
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

        state.select(None);
        assert!(content.selection_key(&state).is_none());

        content.restore_selection(Some(key), &mut state);
        assert_eq!(state.selected(), Some(folder_idx));

        content.restore_selection(None, &mut state);
        assert!(state.selected().is_none());
    }

    #[test]
    fn filtered_navigation_and_render_keep_visible_indices_consistent() {
        let (mut content, mut state) = load_fixture();
        content.list.filter.set("sl-hajimi");
        let visible = content.visible_indices();
        assert!(!visible.is_empty());
        let target_raw = visible[0];
        assert!(target_raw > 0, "target should not be at raw index 0");

        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 12)).unwrap();
        state.select(Some(0));
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(state.selected(), Some(0));
        assert_eq!(content.selected_node_index(&state), Some(target_raw));
        assert_eq!(
            content.selection_key(&state).map(|(n, _, _)| n),
            Some("Sl-hajimi".to_owned())
        );

        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(state.selected(), Some(0));
        assert_eq!(content.selected_node_index(&state), Some(target_raw));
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

        content.list.jump_target = target.clone();
        content.tree.nodes.swap(0, 2);
        content.apply_finder_target(&mut state);
        assert_eq!(state.selected(), Some(2));

        state.select(Some(1));
        content.list.jump_target = target;
        content.tree.nodes.pop();
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn resolve_group_for_sort_handles_folder_and_child() {
        let (mut content, mut state) = load_fixture();
        let folder_idx = content
            .tree
            .nodes
            .iter()
            .position(|n| n.node_type == NodeType::Folder && n.name == "Entry")
            .unwrap();
        assert_eq!(
            content.resolve_group_for_sort(folder_idx).as_deref(),
            Some("Entry")
        );

        state.select(Some(folder_idx));
        let key = content.selection_key(&state).unwrap();
        content.tree.expand_at("Entry", &content.proxies);
        content.tree.rebuild_from_proxies(&content.proxies);
        content.restore_selection(Some(key), &mut state);

        let child_idx = content
            .tree
            .nodes
            .iter()
            .position(|n| n.name == "Sl-hajimi" && n.parent.as_deref() == Some("Entry"))
            .expect("Sl-hajimi should exist as child of Entry after expand");
        assert_eq!(
            content.resolve_group_for_sort(child_idx).as_deref(),
            Some("Entry")
        );
    }

    #[test]
    fn fzf_display_formats_type_protocols_and_omits_folder_flags() {
        let leaf = NodeItem {
            name: "test-proxy".into(),
            node_type: NodeType::Link,
            parent: None,
            proxy_type: "vmess".into(),
            depth: 0,
            delay: Some(42),
            ambiguous: true,
            expanded: false,
            is_now: false,
            sort_mode: SortMode::None,
            tcp: true,
            udp: true,
        };
        let leaf_display = Proxies::fzf_display(&leaf);
        assert!(leaf_display.contains("test-proxy"));
        assert!(leaf_display.contains("[vmess]"));
        assert!(leaf_display.contains("TCP"));
        assert!(leaf_display.contains("UDP"));
        assert!(leaf_display.contains("42ms"));
        assert!(leaf_display.contains("(ambiguous name)"));

        let failed_folder = NodeItem {
            name: "TestGroup".into(),
            node_type: NodeType::Folder,
            parent: None,
            proxy_type: String::new(),
            depth: 0,
            delay: Some(0),
            ambiguous: false,
            expanded: false,
            is_now: false,
            sort_mode: SortMode::None,
            tcp: true,
            udp: false,
        };
        let folder_display = Proxies::fzf_display(&failed_folder);
        assert!(folder_display.contains("FAIL"));
        assert!(!folder_display.contains("TCP"));
        assert!(!folder_display.contains("UDP"));
    }

    #[test]
    fn filtered_finder_and_group_select_scope_candidates_and_preserve_filter() {
        let (mut content, mut state) = load_fixture();
        content.tree.expand_all(&content.proxies);
        content.list.filter = Filter::new("hajimi");

        let expected = content.visible_indices();
        assert!(
            expected.len() >= 2,
            "expected multiple matches: {expected:?}"
        );

        let finder = content.finder_candidates(None);
        let expected_keys: Vec<_> = expected
            .iter()
            .filter_map(|&i| content.selection_key_at(i))
            .collect();
        let finder_keys: Vec<_> = finder.iter().map(|(_, k)| k.clone()).collect();
        assert_eq!(finder_keys, expected_keys);

        let entry_parent = Some("Entry".to_owned());
        let group_finder = content.finder_candidates(Some(&entry_parent));
        assert!(!group_finder.is_empty());
        assert!(group_finder.iter().all(|(_, (name, parent, _))| {
            parent == &entry_parent && content.list.filter.matches(name)
        }));

        let second_raw = expected[1];
        content.list.jump_target = content.selection_key_at(second_raw);
        let monitor = MonitorView::default();
        let cx = RenderCx {
            monitor: &monitor,
            notice_active: false,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 12)).unwrap();
        terminal
            .draw(|frame| content.render(frame, frame.area(), &mut state, true, &cx))
            .unwrap();
        assert_eq!(content.list.filter.raw(), "hajimi");
        assert_eq!(state.selected(), Some(1));
        assert_eq!(content.selected_node_index(&state), Some(second_raw));
    }
}
