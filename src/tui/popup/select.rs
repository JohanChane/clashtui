use super::dev::*;
use crate::tui::theme::Theme;
use ratatui::crossterm::event::KeyModifiers;
use ratatui::widgets::{List, ListItem, ListState};
use unicode_width::UnicodeWidthStr;

/// Standard modal list selector popup.
pub(in crate::tui) struct SelectPopup {
    items: Vec<String>,
    state: ListState,
}

impl SelectPopup {
    pub fn new(items: Vec<String>, selected: Option<usize>) -> Self {
        let initial = if items.is_empty() {
            None
        } else {
            Some(selected.map_or(0, |i| i.min(items.len() - 1)))
        };
        Self {
            items,
            state: ListState::default().with_selected(initial),
        }
    }

    pub fn with_title(self, title: impl Into<String>) -> MsgBuilder<Self> {
        MsgBuilder::new(self, title.into())
    }
}

impl Msg for SelectPopup {
    type Result = usize;

    fn match_key_event(&mut self, kv: &Key) -> Route {
        if kv
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return Route::Keep;
        }
        match kv.code {
            KeyCode::Enter => {
                if self.state.selected().is_some() {
                    Route::Send
                } else {
                    Route::Drop
                }
            }
            KeyCode::Esc | KeyCode::Char('q') => Route::Drop,
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(idx) = self.state.selected() {
                    self.state.select(Some(idx.saturating_sub(1)));
                }
                Route::Keep
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(idx) = self.state.selected()
                    && idx + 1 < self.items.len()
                {
                    self.state.select(Some(idx + 1));
                }
                Route::Keep
            }
            // Modal selector uses single-key 'g' (alongside Home) to jump to top since modals do not run chord matching.
            KeyCode::Home | KeyCode::Char('g') => {
                if !self.items.is_empty() {
                    self.state.select(Some(0));
                }
                Route::Keep
            }
            KeyCode::End | KeyCode::Char('G') => {
                if !self.items.is_empty() {
                    self.state.select(Some(self.items.len() - 1));
                }
                Route::Keep
            }
            _ => Route::Keep,
        }
    }

    fn send(self, tx: Sender<Self::Result>) {
        if let Some(selected) = self.state.selected() {
            let _ = tx.send(selected);
        }
    }

    fn render(&mut self, f: &mut Frame, area: Rect, block: Block, is_focused: bool) {
        let items: Vec<ListItem> = self
            .items
            .iter()
            .map(|item| ListItem::new(format!("  {item}")))
            .collect();
        let theme = Theme::get();
        let highlight = if is_focused {
            theme.selection
        } else {
            ratatui::style::Style::new()
        };
        let list = List::new(items)
            .block(block)
            .style(theme.text)
            .highlight_style(highlight);
        f.render_stateful_widget(list, area, &mut self.state);
    }

    fn size(&self) -> (u16, u16) {
        let width = self
            .items
            .iter()
            .map(|item| UnicodeWidthStr::width(item.as_str()) as u16 + 4)
            .max()
            .unwrap_or(16)
            .max(16);
        let height = (self.items.len() as u16).max(1);
        (width, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_popup_navigates_and_swallows_unmapped_keys() {
        let mut popup = SelectPopup::new(
            vec!["Rule".into(), "Global".into(), "Direct".into()],
            Some(1),
        );
        assert_eq!(popup.state.selected(), Some(1));

        assert!(matches!(
            popup.match_key_event(&KeyCode::Char('j').into()),
            Route::Keep
        ));
        assert_eq!(popup.state.selected(), Some(2));
        assert!(matches!(
            popup.match_key_event(&KeyCode::Down.into()),
            Route::Keep
        ));
        assert_eq!(popup.state.selected(), Some(2));
        assert!(matches!(
            popup.match_key_event(&KeyCode::Char('k').into()),
            Route::Keep
        ));
        assert_eq!(popup.state.selected(), Some(1));
        assert!(matches!(
            popup.match_key_event(&KeyCode::Char('g').into()),
            Route::Keep
        ));
        assert_eq!(popup.state.selected(), Some(0));
        assert!(matches!(
            popup.match_key_event(&KeyCode::Char('G').into()),
            Route::Keep
        ));
        assert_eq!(popup.state.selected(), Some(2));

        // Arbitrary global keys (e.g. tab switch digits or '?') stay inside modal.
        assert!(matches!(
            popup.match_key_event(&KeyCode::Char('1').into()),
            Route::Keep
        ));
        assert!(matches!(
            popup.match_key_event(&KeyCode::Char('?').into()),
            Route::Keep
        ));
        assert!(matches!(
            popup.match_key_event(&KeyCode::Esc.into()),
            Route::Drop
        ));
        assert!(matches!(
            popup.match_key_event(&KeyCode::Enter.into()),
            Route::Send
        ));

        let (tx, rx) = tokio::sync::oneshot::channel();
        popup.send(tx);
        assert_eq!(rx.blocking_recv().unwrap(), 2);
    }
}
