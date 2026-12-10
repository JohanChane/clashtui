use super::super::dev::*;
use crate::api::proxies;
use std::time::Instant;

use super::content::Proxies;
use super::tree::{NodeType, ProxyTree};

async fn fetch_catalog() -> anyhow::Result<proxies::ProxyCatalog> {
    tokio::task::spawn_blocking(proxies::fetch_proxies)
        .await
        .unwrap()
}

impl Proxies {
    pub(super) fn select_inline(
        &mut self,
        group: String,
        node: String,
        cx: &mut ActionCx<'_, Self>,
    ) {
        if self.unavailable(cx.monitor()) {
            return;
        }
        self.error = Some(format!("Switching to {node}..."));
        self.testing_since = Some(Instant::now());
        cx.spawn(async move {
            let switched =
                tokio::task::spawn_blocking(move || proxies::select_proxy(&group, &node))
                    .await
                    .unwrap();
            let catalog = if switched.is_ok() {
                fetch_catalog().await.ok()
            } else {
                None
            };
            move |content: &mut Self| {
                if let Some(response) = catalog {
                    content.proxies = response;
                    content.tree.rebuild_from_proxies(&content.proxies);
                }
                content.error = None;
                content.testing_since = None;
            }
        });
    }

    pub(super) fn test_delay(
        &mut self,
        name: String,
        ntype: NodeType,
        cx: &mut ActionCx<'_, Self>,
    ) {
        if self.unavailable(cx.monitor()) {
            return;
        }
        let timeout = crate::config::CONFIG.http_timeout() * 1000;

        match ntype {
            NodeType::Folder => {
                let test_url = self
                    .proxies
                    .primary
                    .get(&name)
                    .and_then(|p| p.test_url.clone());
                let before_test = self.proxies.clone();
                self.error = Some(format!("Testing group {name}..."));
                self.testing_since = Some(Instant::now());
                let n = name.clone();
                cx.spawn(async move {
                    let (delays, test_error) = match tokio::task::spawn_blocking(move || {
                        proxies::test_group_delay(&n, test_url.as_deref(), timeout)
                    })
                    .await
                    .unwrap()
                    {
                        Ok(v) => (v, None),
                        Err(e) => (Default::default(), Some(e.to_string())),
                    };
                    // Failed health checks also update mihomo history; always refresh it.
                    let refreshed = fetch_catalog().await;
                    move |content: &mut Self| {
                        match refreshed {
                            Ok(mut response) => {
                                response.record_group_delays(&before_test, &name, &delays);
                                content.proxies = response;
                                content.tree.rebuild_from_proxies(&content.proxies);
                                content.error = test_error;
                            }
                            Err(_) => {
                                content.error =
                                    Some("Failed to refresh proxies after test".to_owned());
                            }
                        }
                        content.testing_since = None;
                    }
                });
            }
            NodeType::Link | NodeType::File => {
                let resolved = match self.proxies.resolve(&name) {
                    Ok(proxy) => proxy,
                    Err(error) => {
                        self.error = Some(error.message(&name));
                        return;
                    }
                };
                let target = resolved.target();
                let test_url = resolved.test_url.map(str::to_owned);
                self.error = Some(format!("Testing {name}..."));
                self.testing_since = Some(Instant::now());
                let request_target = target.clone();
                cx.spawn(async move {
                    let (delay, test_error) = match tokio::task::spawn_blocking(move || {
                        proxies::test_proxy_delay(&request_target, test_url.as_deref(), timeout)
                    })
                    .await
                    .unwrap()
                    {
                        Ok(v) => (v, None),
                        Err(e) => (None, Some(e.to_string())),
                    };
                    let refreshed = fetch_catalog().await;
                    move |content: &mut Self| {
                        match refreshed {
                            Ok(mut response) => {
                                if let Some(delay) = delay {
                                    response.record_delay(&target, delay);
                                }
                                content.proxies = response;
                                content.tree.rebuild_from_proxies(&content.proxies);
                                content.error = test_error;
                            }
                            Err(_) => {
                                content.error =
                                    Some("Failed to refresh proxies after test".to_owned());
                            }
                        }
                        content.testing_since = None;
                    }
                });
            }
        }
    }

    pub(super) fn test_all_delay(&mut self, cx: &mut ActionCx<'_, Self>) {
        if self.unavailable(cx.monitor()) {
            return;
        }
        let folders: Vec<String> = self
            .tree
            .nodes
            .iter()
            .filter(|n| n.node_type == NodeType::Folder)
            .map(|n| n.name.clone())
            .collect();
        if folders.is_empty() {
            return;
        }
        let proxies_map = self.proxies.clone();
        let timeout = crate::config::CONFIG.http_timeout() * 1000;
        self.error = Some(format!("Testing all ({} groups)...", folders.len()));
        self.testing_since = Some(Instant::now());
        cx.spawn(async move {
            let mut group_delays = Vec::new();
            for name in &folders {
                let url = proxies_map
                    .primary
                    .get(name.as_str())
                    .and_then(|p| p.test_url.clone());
                let n = name.clone();
                if let Ok(delays) = tokio::task::spawn_blocking(move || {
                    proxies::test_group_delay(&n, url.as_deref(), timeout)
                })
                .await
                .unwrap()
                {
                    group_delays.push((name.clone(), delays));
                }
            }
            let refreshed = fetch_catalog().await;
            move |content: &mut Self| {
                match refreshed {
                    Ok(mut response) => {
                        for (group, delays) in group_delays {
                            response.record_group_delays(&proxies_map, &group, &delays);
                        }
                        content.proxies = response;
                        content.tree.rebuild_from_proxies(&content.proxies);
                        content.error = None;
                    }
                    Err(_) => {
                        content.error = Some("Failed to refresh proxies after test".to_owned());
                    }
                }
                content.testing_since = None;
            }
        });
    }

    fn unavailable(&mut self, monitor: &MonitorView) -> bool {
        match monitor.status().ready() {
            Ok(()) => false,
            Err(reason) => {
                self.proxies = proxies::ProxyCatalog::default();
                self.tree = ProxyTree::default();
                self.error = Some(reason);
                true
            }
        }
    }

    pub(super) fn reload(&mut self, cx: &mut EventCx<'_, Self>) {
        if self.unavailable(cx.monitor()) {
            return;
        }
        cx.spawn(async {
            let result = fetch_catalog().await;
            move |content: &mut Self| match result {
                Ok(response) => {
                    content.proxies = response;
                    content.tree.rebuild_from_proxies(&content.proxies);
                    content.error = None;
                }
                Err(e) => content.error = Some(e.to_string()),
            }
        });
    }
}
