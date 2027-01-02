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

    let base_block = Block::bordered()
        .style(theme.text)
        .border_style(theme.border)
        .title(Proxies::TITLE);

    let spinner_str = content.progress.as_ref().map(|(msg, since)| {
        let c = spinner_char((since.elapsed().as_millis() / 100) as u8);
        format!("{c} {msg}")
    });

    if content.tree.is_empty() {
        let block = Footer::new()
            .filter(&content.list.filter)
            .apply(base_block, notice_active);
        let msg = spinner_str
            .as_deref()
            .unwrap_or(content.error.as_deref().unwrap_or(""));
        let style = if content.progress.is_some() {
            theme.info
        } else {
            theme.muted
        };
        let widget = ratatui::widgets::Paragraph::new(msg)
            .style(style)
            .block(block);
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
    footer = footer.filter(&content.list.filter);

    if let Some(node_idx) = filter::selected_visible_index(state.selected(), &visible)
        && let Some(gname) = content.resolve_group_for_sort(node_idx)
        && let Some(idx) = content.tree.find_folder_index(&gname)
    {
        match content.tree.nodes[idx].sort_mode {
            SortMode::ByDelay => footer = footer.right_text("sort: delay"),
            SortMode::ByName => footer = footer.right_text("sort: name"),
            SortMode::None => {}
        }
    }

    let block = footer.apply(base_block, notice_active);

    const INDENT_SPACES: &str = "                    ";
    let items: Vec<ListItem> = visible
        .iter()
        .map(|&i| {
            let node = &all_nodes[i];
            let indent = &INDENT_SPACES[..node.depth.min(10) * 2];
            let mut spans = Vec::with_capacity(6);
            match node.node_type {
                NodeType::Folder => {
                    let arrow = if node.expanded { "▼" } else { "▶" };
                    spans.push(Span::styled(
                        format!("{indent} {arrow} {}  ", node.name),
                        theme.accent,
                    ));
                }
                NodeType::Link | NodeType::File => {
                    let base_style = if node.node_type == NodeType::Link {
                        theme.info
                    } else {
                        theme.text
                    };
                    if node.is_now {
                        spans.push(Span::styled(format!("{indent} * "), theme.accent));
                        spans.push(Span::styled(
                            format!("{}  ", node.name),
                            base_style.add_modifier(ratatui::style::Modifier::BOLD),
                        ));
                    } else {
                        spans.push(Span::styled(
                            format!("{indent}   {}  ", node.name),
                            base_style,
                        ));
                    }
                }
            }

            if let Some(badge) = node.type_badge() {
                spans.push(Span::styled(badge, theme.muted));
            }

            if node.node_type != NodeType::Folder {
                if node.tcp {
                    spans.push(Span::styled(" TCP", theme.muted));
                }
                if node.udp {
                    spans.push(Span::styled(" UDP", theme.muted));
                }
            }

            if let (Some(delay_ms), Some(delay)) = (node.delay, node.delay_badge()) {
                spans.push(Span::styled(delay, theme.delay_style(delay_ms)));
            }
            if node.ambiguous {
                spans.push(Span::styled("  (ambiguous name)", theme.warn));
            }

            ListItem::new(Line::from(spans))
        })
        .collect();

    let list = List::new(items)
        .block(block)
        .style(theme.text)
        .highlight_style(theme.selection);

    f.render_stateful_widget(list, area, state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::proxies::ProxyCatalog;
    use crate::test_support::read_fixture;
    use crate::tui::tab::proxies::tree::ProxyTree;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn completed_test_errors_remain_visible_with_a_populated_tree() {
        let catalog: ProxyCatalog =
            serde_json::from_str(&read_fixture("tests/apidata/mihomo/provider-groups.json"))
                .unwrap();
        let mut content = Proxies {
            tree: ProxyTree::build(catalog.clone()),
            proxies: catalog,
            error: Some("Multiple proxies named node; test the parent group instead".into()),
            progress: None,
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
        let screen = crate::tui::buffer_text(&terminal);
        assert!(screen.contains("test the parent group instead"));
        assert!(screen.contains("Select"));

        // Periodic reload clearing `error` does not wipe active delay-test `progress`.
        content.progress = Some((
            "Testing all (3 groups)...".into(),
            std::time::Instant::now(),
        ));
        content.error = None;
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
        assert!(crate::tui::buffer_text(&terminal).contains("Testing all (3 groups)..."));
    }

    #[test]
    fn latency_and_protocol_badges_use_semantic_theme_colors() {
        use crate::tui::tab::proxies::tree::NodeItem;
        use ratatui::style::Modifier;

        let make_node = |name: &str,
                         node_type: NodeType,
                         is_now: bool,
                         delay: Option<u64>,
                         tcp: bool,
                         udp: bool| {
            NodeItem {
                name: name.into(),
                depth: 1,
                node_type,
                proxy_type: "SS".into(),
                delay,
                ambiguous: false,
                parent: Some("Select".into()),
                expanded: false,
                is_now,
                sort_mode: SortMode::None,
                tcp,
                udp,
            }
        };
        let content = Proxies {
            tree: ProxyTree {
                nodes: vec![
                    make_node("link-grp", NodeType::Link, true, Some(120), true, true),
                    make_node("med", NodeType::File, true, Some(420), false, false),
                    make_node("slow", NodeType::File, false, Some(850), false, false),
                    make_node("fail", NodeType::File, false, Some(0), false, false),
                    make_node("cursor", NodeType::File, false, Some(90), true, false),
                ],
            },
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
        let mut state = ListState::default().with_selected(Some(4));
        terminal
            .draw(|frame| render(&content, frame, frame.area(), &mut state, false))
            .unwrap();

        let buf = terminal.backend().buffer();
        let cell_at = |y: u16, needle: &str| {
            let row: String = (0..60).map(|x| buf[(x, y)].symbol()).collect();
            let col = row[..row.find(needle).unwrap()].chars().count() as u16;
            &buf[(col, y)]
        };
        let theme = Theme::get();
        // Active Link vs active File keep distinct hues (`info` vs `text`) while `*` uses `accent`.
        assert_eq!(Some(cell_at(1, "*").fg), theme.accent.fg);
        assert_eq!(Some(cell_at(1, "link-grp").fg), theme.info.fg);
        assert_eq!(Some(cell_at(2, "*").fg), theme.accent.fg);
        assert_ne!(Some(cell_at(2, "med").fg), theme.info.fg);
        assert_ne!(Some(cell_at(2, "med").fg), theme.accent.fg);

        assert_eq!(Some(cell_at(1, "TCP").fg), theme.muted.fg);
        assert_eq!(Some(cell_at(1, "UDP").fg), theme.muted.fg);
        assert_eq!(Some(cell_at(1, "120ms").fg), theme.ok.fg);
        assert_eq!(Some(cell_at(2, "420ms").fg), theme.warn.fg);
        assert_eq!(Some(cell_at(3, "850ms").fg), theme.error.fg);
        assert_eq!(Some(cell_at(4, "FAIL").fg), theme.error.fg);

        // Selected row highlights the background while preserving latency foreground color.
        let selected_badge = cell_at(5, "90ms");
        assert_eq!(Some(selected_badge.fg), theme.ok.fg);
        assert_eq!(Some(selected_badge.bg), theme.selection.bg);
        assert!(selected_badge.modifier.contains(Modifier::BOLD));
    }
}
