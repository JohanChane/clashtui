use crate::api::proxies::ProxyCatalog;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum SortMode {
    #[default]
    None,
    ByName,
    ByDelay,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum NodeType {
    Folder,
    Link,
    File,
}

#[derive(Clone)]
pub(super) struct NodeItem {
    pub name: String,
    pub depth: usize,
    pub node_type: NodeType,
    pub proxy_type: String,
    pub delay: Option<u64>,
    pub ambiguous: bool,
    pub parent: Option<String>,
    pub expanded: bool,
    pub is_now: bool,
    pub sort_mode: SortMode,
    pub tcp: bool,
    pub udp: bool,
}

impl NodeItem {
    pub fn group_name(&self) -> Option<&str> {
        match self.node_type {
            NodeType::Folder => Some(self.name.as_str()),
            NodeType::Link | NodeType::File => self.parent.as_deref(),
        }
    }

    pub fn type_badge(&self) -> Option<String> {
        (!self.proxy_type.is_empty()).then(|| format!("[{}]", self.proxy_type))
    }

    pub fn delay_badge(&self) -> Option<String> {
        self.delay.map(|d| {
            if d == 0 {
                "  FAIL".to_owned()
            } else {
                format!("  {d}ms")
            }
        })
    }
}

#[derive(Default)]
pub(super) struct ProxyTree {
    pub nodes: Vec<NodeItem>,
}

impl ProxyTree {
    #[cfg(test)]
    pub fn build(proxies: ProxyCatalog) -> Self {
        let mut tree = ProxyTree::default();
        tree.rebuild_from_proxies(&proxies);
        tree
    }

    pub fn rebuild_from_proxies(&mut self, proxies: &ProxyCatalog) {
        let expanded_map: HashMap<String, bool> = self
            .nodes
            .iter()
            .filter(|n| n.expanded && n.node_type == NodeType::Folder)
            .map(|n| (n.name.clone(), true))
            .collect();

        let sort_map: HashMap<String, SortMode> = self
            .nodes
            .iter()
            .filter(|n| n.node_type == NodeType::Folder && n.sort_mode != SortMode::None)
            .map(|n| (n.name.clone(), n.sort_mode))
            .collect();

        let mut nodes = Vec::new();

        let mut top: Vec<&str> = proxies
            .primary
            .iter()
            .filter(|(_, p)| !p.hidden && p.all.as_ref().is_some_and(|a| !a.is_empty()))
            .map(|(name, _)| name.as_str())
            .collect();

        let global_sort = sort_map.get("GLOBAL").copied().unwrap_or(SortMode::None);
        if global_sort == SortMode::ByName {
            top.sort();
        } else if let Some(global) = proxies.primary.get("GLOBAL")
            && let Some(ref group_all) = global.all
        {
            let sort_index: Vec<&str> = group_all.iter().map(|s| s.as_str()).collect();
            top.sort_by_key(|name| {
                if *name == "GLOBAL" {
                    usize::MAX
                } else {
                    sort_index
                        .iter()
                        .position(|&s| s == *name)
                        .unwrap_or(usize::MAX - 1)
                }
            });
        }

        for name in &top {
            let sort_mode = sort_map.get(*name).copied().unwrap_or(SortMode::None);
            Self::push_entry(&mut nodes, name, proxies, &expanded_map, sort_mode);
        }

        self.nodes = nodes;
    }

    pub fn push_entry(
        nodes: &mut Vec<NodeItem>,
        name: &str,
        proxies: &ProxyCatalog,
        expanded_map: &HashMap<String, bool>,
        sort_mode: SortMode,
    ) {
        let Some(proxy) = proxies.primary.get(name) else {
            return;
        };
        if proxy.hidden {
            return;
        }
        let has_kids = proxy.all.as_ref().is_some_and(|a| !a.is_empty());
        let node_type = if has_kids {
            NodeType::Folder
        } else {
            NodeType::File
        };
        let expanded = expanded_map.get(name).copied().unwrap_or(false);

        nodes.push(NodeItem {
            name: name.to_owned(),
            depth: 0,
            node_type,
            proxy_type: proxy.proxy_type.clone(),
            delay: None,
            ambiguous: false,
            parent: None,
            expanded,
            is_now: false,
            sort_mode,
            tcp: proxy.tcp,
            udp: proxy.udp,
        });

        if has_kids
            && expanded
            && let Some(ref kids) = proxy.all
        {
            let my_now = proxy.now.as_deref();
            let ordered_kids: Vec<&String> = match sort_mode {
                SortMode::ByDelay => {
                    let mut v: Vec<&String> = kids.iter().collect();
                    v.sort_by_key(|kid| {
                        resolve_delay(kid.as_str(), proxies)
                            .filter(|&d| d != 0)
                            .unwrap_or(u64::MAX)
                    });
                    v
                }
                SortMode::ByName => {
                    let mut v: Vec<&String> = kids.iter().collect();
                    v.sort();
                    v
                }
                SortMode::None => kids.iter().collect(),
            };
            for kid in &ordered_kids {
                let resolved = proxies.resolve(kid);
                let kid_proxy = resolved.as_ref().ok().map(|p| p.proxy);
                let is_group =
                    kid_proxy.is_some_and(|p| p.all.as_ref().is_some_and(|a| !a.is_empty()));
                let ntype = if is_group {
                    NodeType::Link
                } else {
                    NodeType::File
                };
                nodes.push(NodeItem {
                    name: (*kid).clone(),
                    depth: 1,
                    node_type: ntype,
                    proxy_type: kid_proxy.map(|p| p.proxy_type.clone()).unwrap_or_default(),
                    delay: resolve_delay(kid.as_str(), proxies),
                    ambiguous: matches!(resolved, Err(crate::api::proxies::LookupError::Ambiguous)),
                    parent: Some(name.to_owned()),
                    expanded: false,
                    is_now: my_now == Some(kid.as_str()),
                    sort_mode: SortMode::None,
                    tcp: kid_proxy.is_some_and(|p| p.tcp),
                    udp: kid_proxy.is_some_and(|p| p.udp),
                });
            }
        }
    }

    pub fn toggle_expand_at(&mut self, name: &str, proxies: &ProxyCatalog) {
        if let Some(idx) = self.find_folder_index(name) {
            self.nodes[idx].expanded = !self.nodes[idx].expanded;
            self.rebuild_from_proxies(proxies);
        }
    }

    pub fn expand_at(&mut self, name: &str, proxies: &ProxyCatalog) {
        if let Some(idx) = self.find_folder_index(name) {
            self.nodes[idx].expanded = true;
            self.rebuild_from_proxies(proxies);
        }
    }

    pub fn collapse_all(&mut self, proxies: &ProxyCatalog) {
        for n in &mut self.nodes {
            n.expanded = false;
        }
        self.rebuild_from_proxies(proxies);
    }

    pub fn expand_all(&mut self, proxies: &ProxyCatalog) {
        for n in &mut self.nodes {
            if n.node_type == NodeType::Folder {
                n.expanded = true;
            }
        }
        self.rebuild_from_proxies(proxies);
    }

    pub fn find_folder_index(&self, name: &str) -> Option<usize> {
        self.nodes
            .iter()
            .position(|n| n.node_type == NodeType::Folder && n.name == name)
    }

    pub fn node_at(&self, idx: usize) -> Option<&NodeItem> {
        self.nodes.get(idx)
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

fn pick_delay(r: Option<&crate::api::proxies::DelayRecord>) -> Option<u64> {
    r.and_then(|r| (r.delay > 0).then_some(r.delay))
}

pub(super) fn resolve_delay(name: &str, proxies: &ProxyCatalog) -> Option<u64> {
    let proxy = proxies.resolve(name).ok()?.proxy;
    if let Some(d) = pick_delay(proxy.history.last()) {
        return Some(d);
    }
    let has_kids = proxy.all.as_ref().is_some_and(|a| !a.is_empty());
    if has_kids && let Some(d) = resolve_now_delay(name, proxies) {
        return Some(d);
    }
    (!proxy.history.is_empty()).then_some(0)
}

fn resolve_now_delay(start: &str, proxies: &ProxyCatalog) -> Option<u64> {
    let mut current = start.to_string();
    let mut visited = HashSet::new();
    loop {
        if !visited.insert(current.clone()) {
            return None;
        }
        let proxy = proxies.resolve(current.as_str()).ok()?.proxy;
        let has_kids = proxy.all.as_ref().is_some_and(|a| !a.is_empty());
        if !has_kids {
            return pick_delay(proxy.history.last());
        }
        match proxy.now.as_deref() {
            Some(now) if now != current => current = now.to_string(),
            _ => return pick_delay(proxy.history.last()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::proxies::{self, Proxy};
    use crate::test_support::read_fixture;

    fn provider_fixture() -> ProxyCatalog {
        let mut catalog: ProxyCatalog =
            serde_json::from_str(&read_fixture("tests/apidata/mihomo/provider-groups.json"))
                .unwrap();
        let response: serde_json::Value =
            serde_json::from_str(&read_fixture("tests/apidata/mihomo/provider-nodes.json"))
                .unwrap();
        catalog.providers = serde_json::from_value(response["providers"].clone()).unwrap();
        catalog
    }

    fn load_fixture() -> ProxyCatalog {
        serde_json::from_str(&read_fixture("tests/apidata/mihomo/proxies.json")).unwrap()
    }

    fn load_singbox_fixture() -> ProxyCatalog {
        serde_json::from_str(&read_fixture("tests/apidata/sing-box/proxies.json")).unwrap()
    }

    #[test]
    fn provider_members_display_history_and_resolve_selector_now_chain() {
        let catalog = provider_fixture();
        assert_eq!(resolve_delay("Select", &catalog), Some(212));
        assert_eq!(resolve_delay("GLOBAL", &catalog), Some(212));
        let mut tree = ProxyTree::build(catalog.clone());
        assert_eq!(tree.nodes.len(), 2);
        tree.expand_at("Select", &catalog);
        let node = tree.nodes.iter().find(|n| n.name == "node /日本").unwrap();
        assert_eq!(node.delay, Some(212));
        assert_eq!(node.proxy_type, "Vless");
        assert_eq!(node.node_type, NodeType::File);
        assert!(node.tcp && node.udp && node.is_now && !node.ambiguous);
        assert_eq!(
            tree.nodes
                .iter()
                .find(|n| n.name == "failed")
                .unwrap()
                .delay,
            Some(0)
        );
        assert_eq!(
            tree.nodes
                .iter()
                .find(|n| n.name == "untested")
                .unwrap()
                .delay,
            None
        );
    }

    #[test]
    fn provider_members_sort_by_delay_and_refresh_without_losing_expansion() {
        let mut catalog = provider_fixture();
        let mut tree = ProxyTree::build(catalog.clone());
        tree.expand_at("Select", &catalog);
        let group = tree.find_folder_index("Select").unwrap();
        tree.nodes[group].sort_mode = SortMode::ByDelay;
        tree.rebuild_from_proxies(&catalog);
        let children = |tree: &ProxyTree| {
            tree.nodes
                .iter()
                .filter(|n| n.parent.as_deref() == Some("Select"))
                .map(|n| n.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(&children(&tree)[..2], ["inline", "node /日本"]);
        catalog.providers["subscription /一"].proxies[0]
            .history
            .push(proxies::DelayRecord { delay: 5 });
        tree.rebuild_from_proxies(&catalog);
        assert_eq!(&children(&tree)[..2], ["node /日本", "inline"]);
        assert!(tree.nodes[tree.find_folder_index("Select").unwrap()].expanded);
    }

    #[test]
    fn conflicting_provider_names_are_marked_without_borrowing_latency() {
        let mut catalog = provider_fixture();
        let mut other = catalog.providers["subscription /一"].clone();
        other.proxies[0].id = Some("different-id".into());
        other.proxies[0].history = vec![proxies::DelayRecord { delay: 999 }];
        catalog.providers.insert("other".into(), other);
        assert_eq!(resolve_delay("node /日本", &catalog), None);
        assert_eq!(resolve_delay("Select", &catalog), None);
        let mut tree = ProxyTree::build(catalog.clone());
        tree.expand_at("Select", &catalog);
        let node = tree.nodes.iter().find(|n| n.name == "node /日本").unwrap();
        assert!(node.ambiguous);
        assert_eq!(node.delay, None);
        assert_eq!(node.proxy_type, "");
    }

    #[test]
    fn tree_builds_top_level_groups_and_expands_children_for_both_cores() {
        let proxies = load_fixture();
        assert!(proxies.primary["hidden-proxy"].hidden);
        let mut tree = ProxyTree::build(proxies.clone());
        let top_count = proxies
            .primary
            .values()
            .filter(|p| !p.hidden && p.all.as_ref().is_some_and(|a| !a.is_empty()))
            .count();
        assert_eq!(tree.nodes.len(), top_count);
        assert!(
            tree.nodes
                .iter()
                .all(|n| n.node_type == NodeType::Folder && n.parent.is_none())
        );
        assert!(!tree.nodes.iter().any(|n| n.name == "hidden-proxy"));

        let entry_children = proxies.primary["Entry"].all.as_ref().unwrap().len();
        tree.expand_at("Entry", &proxies);
        tree.rebuild_from_proxies(&proxies);
        assert_eq!(
            tree.nodes
                .iter()
                .filter(|n| n.parent.as_deref() == Some("Entry") && n.depth == 1)
                .count(),
            entry_children
        );

        let sb = load_singbox_fixture();
        let sb_tree = ProxyTree::build(sb);
        let top_names: Vec<&str> = sb_tree.nodes.iter().map(|n| n.name.as_str()).collect();
        for expected in ["Entry", "Select-hajimi", "Select-manbo"] {
            assert!(top_names.contains(&expected));
        }
        assert!(!top_names.contains(&"hidden-node"));
    }

    #[test]
    fn delay_resolution_and_now_chain_edge_cases() {
        let proxies = load_fixture();
        for name in ["Sl-hajimi", "Sl-manbo", "Entry", "At-hajimi", "日本-优化"] {
            assert!(resolve_delay(name, &proxies).is_some_and(|d| d > 0));
        }
        assert_eq!(resolve_delay("台湾-优化3", &proxies), Some(0));
        assert_eq!(resolve_delay("nonexistent", &proxies), None);

        let mut custom = ProxyCatalog::default();
        custom.primary.insert(
            "A".into(),
            Proxy {
                name: "A".into(),
                now: Some("B".into()),
                all: Some(vec!["B".into()]),
                ..Default::default()
            },
        );
        custom.primary.insert(
            "B".into(),
            Proxy {
                name: "B".into(),
                now: Some("A".into()),
                all: Some(vec!["A".into()]),
                ..Default::default()
            },
        );
        assert_eq!(resolve_now_delay("A", &custom), None);

        custom.primary.insert(
            "empty".into(),
            Proxy {
                name: "empty".into(),
                proxy_type: "Vmess".into(),
                ..Default::default()
            },
        );
        assert_eq!(resolve_delay("empty", &custom), None);

        custom.primary.insert(
            "G1".into(),
            Proxy {
                name: "G1".into(),
                now: Some("G2".into()),
                all: Some(vec!["G2".into()]),
                ..Default::default()
            },
        );
        custom.primary.insert(
            "G2".into(),
            Proxy {
                name: "G2".into(),
                now: Some("LEAF".into()),
                all: Some(vec!["LEAF".into()]),
                ..Default::default()
            },
        );
        custom.primary.insert(
            "LEAF".into(),
            Proxy {
                name: "LEAF".into(),
                history: vec![proxies::DelayRecord { delay: 42 }],
                ..Default::default()
            },
        );
        assert_eq!(resolve_delay("G1", &custom), Some(42));

        custom.primary.insert(
            "self-ref".into(),
            Proxy {
                name: "self-ref".into(),
                now: Some("self-ref".into()),
                all: Some(vec!["self-ref".into()]),
                history: vec![proxies::DelayRecord { delay: 99 }],
                ..Default::default()
            },
        );
        assert_eq!(resolve_now_delay("self-ref", &custom), Some(99));
    }

    #[test]
    fn node_protocol_flags_propagate_for_mihomo_and_singbox() {
        let response: ProxyCatalog = serde_json::from_str(
            r#"{"proxies":{"node":{"name":"node","type":"Vmess","udp":true}}}"#,
        )
        .unwrap();
        let node = &response.primary["node"];
        assert!(node.udp && !node.tcp);

        let mihomo = load_fixture();
        let mut mihomo_tree = ProxyTree::build(mihomo.clone());
        mihomo_tree.expand_all(&mihomo);
        let tcp = mihomo_tree
            .nodes
            .iter()
            .find(|n| n.name == "tcp-only")
            .unwrap();
        assert!(tcp.tcp && !tcp.udp);

        let sb = load_singbox_fixture();
        let jp = &sb.primary["🇯🇵 日本-优化"];
        assert!(!jp.tcp && jp.udp);
        let mut sb_tree = ProxyTree::build(sb.clone());
        sb_tree.expand_all(&sb);
        let tcp_child = sb_tree.nodes.iter().find(|n| n.name == "tcp-node").unwrap();
        assert!(tcp_child.tcp && !tcp_child.udp);
    }
}
