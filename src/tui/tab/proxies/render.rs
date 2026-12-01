use super::super::dev::*;
use super::content::Proxies;
use super::tree::{NodeType, SortMode};
use crate::tui::theme::Theme;
use crate::tui::widget::footer::Footer;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem};

pub(super) fn render(content: &Proxies, f: &mut Frame, area: Rect, state: &mut ListState) {
    let theme = Theme::get();
    let section = theme.section("proxies");

    // Clamp cursor to valid range
    if let Some(idx) = state.selected() {
        let len = content.tree.len();
        if len == 0 {
            state.select(None);
        } else if idx >= len {
            state.select(Some(len.saturating_sub(1)));
        }
    } else if !content.tree.is_empty() {
        state.select(Some(0));
    }

    let block = Block::bordered()
        .border_style(section.border)
        .title(Proxies::TITLE);

    let spinner_str = content.testing_since.map(|since| {
        let elapsed = since.elapsed().as_millis() as usize;
        let spinner = ['|', '/', '-', '\\'];
        let c = spinner[(elapsed / 100) % 4];
        let msg = content.error.as_deref().unwrap_or("Testing...");
        format!("{c} {msg}")
    });

    if content.tree.is_empty() {
        let msg = spinner_str
            .as_deref()
            .unwrap_or(content.error.as_deref().unwrap_or(""));
        let widget = ratatui::widgets::Paragraph::new(msg).block(block);
        f.render_widget(widget, area);
        return;
    }

    // Compute filtered view
    let all_nodes = &content.tree.nodes;
    let filtered_indices: Vec<usize> = all_nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| {
            content
                .filter
                .as_deref()
                .is_none_or(|pat| node.name.to_lowercase().contains(&pat.to_lowercase()))
        })
        .map(|(i, _)| i)
        .collect();

    let current = state.selected().unwrap_or(0);
    let filter_cursor = if content.filter.is_some() && !filtered_indices.is_empty() {
        // Snap cursor to nearest visible match
        if filtered_indices.contains(&current) {
            filtered_indices.iter().position(|&i| i == current)
        } else {
            // Find nearest match (first index >= current, or last)
            filtered_indices
                .iter()
                .position(|&i| i >= current)
                .or_else(|| Some(filtered_indices.len().saturating_sub(1)))
        }
    } else {
        if current >= all_nodes.len() {
            None
        } else {
            Some(current)
        }
    };

    // Sort indicator
    let sort_label = if current < all_nodes.len() {
        let node = &all_nodes[current];
        let group_resolved: Option<&str> = match node.node_type {
            NodeType::Folder => Some(node.name.as_str()),
            NodeType::Link | NodeType::File => node.parent.as_deref(),
        };
        group_resolved
            .and_then(|gname| content.tree.find_folder_index(gname))
            .map(|idx| match content.tree.nodes[idx].sort_mode {
                SortMode::ByDelay => "delay",
                SortMode::ByName => "name",
                SortMode::None => "",
            })
            .unwrap_or("")
    } else {
        ""
    };

    let left = spinner_str
        .as_deref()
        .or(content.error.as_deref())
        .unwrap_or("");

    let block = Footer::new()
        .left(left)
        .filter(content.filter.as_deref())
        .status(sort_label)
        .apply(block);

    let items: Vec<ListItem> = filtered_indices
        .iter()
        .map(|&i| {
            let node = &all_nodes[i];
            let indent = "  ".repeat(node.depth);
            let prefix = match node.node_type {
                NodeType::Folder => {
                    if node.expanded {
                        "▼"
                    } else {
                        "▶"
                    }
                }
                NodeType::Link => {
                    if node.is_now {
                        "*"
                    } else {
                        " "
                    }
                }
                NodeType::File => {
                    if node.is_now {
                        "*"
                    } else {
                        " "
                    }
                }
            };
            let style = match node.node_type {
                NodeType::Folder => section.border,
                NodeType::Link => section
                    .extra
                    .get("node_link")
                    .copied()
                    .unwrap_or(section.text),
                _ => section
                    .extra
                    .get("node_file")
                    .copied()
                    .unwrap_or(section.text),
            };

            let mut spans = vec![Span::styled(
                format!("{indent} {prefix} {}  ", node.name),
                style,
            )];

            if !node.proxy_type.is_empty() {
                spans.push(Span::styled(format!("[{}]", node.proxy_type), style));
            }

            if node.node_type != NodeType::Folder {
                if node.tcp {
                    spans.push(Span::styled(
                        " TCP",
                        section
                            .extra
                            .get("node_tcp")
                            .copied()
                            .unwrap_or(section.text),
                    ));
                }
                if node.udp {
                    spans.push(Span::styled(
                        " UDP",
                        section
                            .extra
                            .get("node_udp")
                            .copied()
                            .unwrap_or(section.text),
                    ));
                }
            }

            if let Some(d) = node.delay {
                let delay_str = if d == 0 {
                    "  FAIL".to_owned()
                } else {
                    format!("  {}ms", d)
                };
                spans.push(Span::styled(delay_str, style));
            }
            if node.ambiguous {
                spans.push(Span::styled("  (ambiguous name)", style));
            }

            ListItem::new(Line::from(spans))
        })
        .collect();

    // Update state cursor for filtered view
    if content.filter.is_some() {
        if let Some(fc) = filter_cursor {
            if fc < items.len() {
                state.select(Some(fc));
            } else {
                state.select(None);
            }
        } else {
            state.select(None);
        }
    }

    let list = List::new(items)
        .block(block)
        .highlight_style(section.highlight);

    f.render_stateful_widget(list, area, state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::restful::proxies::ProxyCatalog;
    use crate::tui::tab::proxies::tree::ProxyTree;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn completed_test_errors_remain_visible_with_a_populated_tree() {
        let catalog: ProxyCatalog = serde_json::from_str(include_str!(
            "../../../../tests/apidata/mihomo/provider-groups.json"
        ))
        .unwrap();
        let content = Proxies {
            tree: ProxyTree::build(catalog.clone()),
            proxies: catalog,
            error: Some("Multiple proxies named node; test the parent group instead".into()),
            testing_since: None,
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal
            .draw(|frame| render(&content, frame, frame.area(), &mut ListState::default()))
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(screen.contains("test the parent group instead"));
        assert!(screen.contains("Select"));
    }

    #[test]
    fn left_status_coexists_with_filter_and_sort_and_yields_to_notice() {
        use crate::tui::widget::footer::{render_notice, with_notice_guard};
        use ratatui::style::{Modifier, Style};

        let catalog: ProxyCatalog = serde_json::from_str(include_str!(
            "../../../../tests/apidata/mihomo/provider-groups.json"
        ))
        .unwrap();
        let mut tree = ProxyTree::build(catalog.clone());
        let folder = tree.find_folder_index("Select").unwrap();
        tree.nodes[folder].sort_mode = SortMode::ByDelay;
        let content = Proxies {
            tree,
            proxies: catalog,
            error: Some("Multiple proxies named node; test the parent group instead".into()),
            filter: Some("hk".into()),
            testing_since: None,
            ..Default::default()
        };

        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        let mut state = ListState::default().with_selected(Some(folder));
        terminal
            .draw(|frame| render(&content, frame, frame.area(), &mut state))
            .unwrap();
        let buf = terminal.backend().buffer();
        let row: String = (0..100).map(|x| buf[(x, 11)].symbol()).collect();
        assert!(
            row.starts_with("└ Multiple proxies named node; test the parent group instead ─"),
            "row: {row:?}"
        );
        assert!(row.ends_with("─  / hk  delay ┘"), "row: {row:?}");

        let filter_start = row[..row.find(" / hk ").unwrap()].chars().count() as u16;
        let delay_start = row[..row.find("delay").unwrap()].chars().count() as u16;
        assert!(
            buf[(filter_start, 11)]
                .modifier
                .contains(Modifier::REVERSED)
        );
        assert!(!buf[(delay_start, 11)].modifier.contains(Modifier::REVERSED));

        // Short global notice suppresses the long left error, preventing trailing residue.
        terminal
            .draw(|frame| {
                with_notice_guard(true, || render(&content, frame, frame.area(), &mut state));
                render_notice(frame, frame.area(), "Copied", Style::default());
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let row: String = (0..100).map(|x| buf[(x, 11)].symbol()).collect();
        assert!(row.starts_with("└ Copied ─"), "row: {row:?}");
        assert!(!row.contains("Multiple proxies"), "row: {row:?}");
        assert!(row.ends_with("─  / hk  delay ┘"), "row: {row:?}");
    }
}
