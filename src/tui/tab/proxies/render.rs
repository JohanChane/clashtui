use super::super::dev::*;
use super::content::Proxies;
use super::tree::{NodeType, SortMode};
use crate::tui::theme::Theme;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem};

pub(super) fn render(
    content: &Proxies,
    f: &mut Frame,
    area: Rect,
    state: &mut ListState,
    notice_active: bool,
) {
    let theme = Theme::get();
    let section = theme.section("proxies");

    let base_block = Block::bordered()
        .border_style(section.border)
        .title(Proxies::TITLE);

    let spinner_str = content.testing_since.map(|since| {
        let c = spinner_char((since.elapsed().as_millis() / 100) as u8);
        let msg = content.error.as_deref().unwrap_or("Testing...");
        format!("{c} {msg}")
    });

    if content.tree.is_empty() {
        let block = Footer::new()
            .filter(&content.filter)
            .apply(base_block, notice_active);
        let msg = spinner_str
            .as_deref()
            .unwrap_or(content.error.as_deref().unwrap_or(""));
        let widget = ratatui::widgets::Paragraph::new(msg).block(block);
        f.render_widget(widget, area);
        return;
    }

    let all_nodes = &content.tree.nodes;
    let visible = content.visible_indices();
    filter::clamp_list_state(state, visible.len());

    let mut footer = Footer::new();
    if let Some(ref s) = spinner_str {
        footer = footer.left(s.as_str());
    } else if let Some(ref error) = content.error {
        footer = footer.left(error.as_str());
    }
    footer = footer.filter(&content.filter);

    if let Some(node_idx) = filter::selected_visible_index(state.selected(), &visible)
        && let Some(node) = all_nodes.get(node_idx)
    {
        let group_resolved: Option<&str> = match node.node_type {
            NodeType::Folder => Some(node.name.as_str()),
            NodeType::Link | NodeType::File => node.parent.as_deref(),
        };
        if let Some(gname) = group_resolved
            && let Some(idx) = content.tree.find_folder_index(gname)
        {
            match content.tree.nodes[idx].sort_mode {
                SortMode::ByDelay => footer = footer.right_text("sort: delay"),
                SortMode::ByName => footer = footer.right_text("sort: name"),
                SortMode::None => {}
            }
        }
    }

    let block = footer.apply(base_block, notice_active);

    const INDENT_SPACES: &str = "                    ";
    let items: Vec<ListItem> = visible
        .iter()
        .map(|&i| {
            let node = &all_nodes[i];
            let indent = &INDENT_SPACES[..node.depth.min(10) * 2];
            let prefix = match node.node_type {
                NodeType::Folder => {
                    if node.expanded {
                        "▼"
                    } else {
                        "▶"
                    }
                }
                NodeType::Link | NodeType::File => {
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
            .draw(|frame| {
                render(
                    &content,
                    frame,
                    frame.area(),
                    &mut ListState::default(),
                    false,
                )
            })
            .unwrap();
        let screen = crate::test_support::buffer_text(&terminal);
        assert!(screen.contains("test the parent group instead"));
        assert!(screen.contains("Select"));
    }

    #[test]
    fn left_status_coexists_with_filter_and_sort_and_yields_to_notice() {
        use crate::tui::widget::footer::render_notice;
        use ratatui::style::Modifier;

        let catalog: ProxyCatalog = serde_json::from_str(include_str!(
            "../../../../tests/apidata/mihomo/provider-groups.json"
        ))
        .unwrap();
        let mut tree = ProxyTree::build(catalog.clone());
        let folder = tree.find_folder_index("Select").unwrap();
        tree.nodes[folder].sort_mode = SortMode::ByDelay;
        let mut filter = Filter::default();
        filter.set("select");
        let content = Proxies {
            tree,
            proxies: catalog,
            error: Some("Multiple proxies named node; test the parent group instead".into()),
            filter,
            testing_since: None,
            ..Default::default()
        };

        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        let mut state = ListState::default().with_selected(Some(0));
        terminal
            .draw(|frame| render(&content, frame, frame.area(), &mut state, false))
            .unwrap();
        let buf = terminal.backend().buffer();
        let row = crate::test_support::buffer_row(&terminal, 11);
        assert!(
            row.starts_with("└ Multiple proxies named node; test the parent group instead ─"),
            "row: {row:?}"
        );
        assert!(row.ends_with("─  / select  sort: delay ┘"), "row: {row:?}");

        let filter_start = row[..row.find(" / select ").unwrap()].chars().count() as u16;
        let sort_start = row[..row.find("sort: delay").unwrap()].chars().count() as u16;
        assert!(
            buf[(filter_start, 11)]
                .modifier
                .contains(Modifier::REVERSED)
        );
        assert!(!buf[(sort_start, 11)].modifier.contains(Modifier::REVERSED));

        // Short global notice suppresses the long left error, preventing trailing residue.
        terminal
            .draw(|frame| {
                render(&content, frame, frame.area(), &mut state, true);
                render_notice(frame, frame.area(), "Copied");
            })
            .unwrap();
        let row = crate::test_support::buffer_row(&terminal, 11);
        assert!(row.starts_with("└ Copied ─"), "row: {row:?}");
        assert!(!row.contains("Multiple proxies"), "row: {row:?}");
        assert!(row.ends_with("─  / select  sort: delay ┘"), "row: {row:?}");
    }
}
