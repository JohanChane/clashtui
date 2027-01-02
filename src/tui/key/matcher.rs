use super::runtime::DispatchEntry;
use super::{ChordView, Key, KeyCode, Keymaps, Scope};

#[derive(Debug, PartialEq, Eq)]
pub(in crate::tui) enum Match<A> {
    Pending,
    Execute(A),
    Cancelled,
    Unmatched,
}

struct Pending {
    // Focus at the first key; a focus change cancels this sequence.
    scope: Scope,
    prefix: Key,
}

/// One input state owned by App; maps and their presentation data stay immutable.
pub(in crate::tui) struct Matcher<'a, A> {
    keymaps: &'a Keymaps<A>,
    pending: Option<Pending>,
}

impl<'a, A: Copy> Matcher<'a, A> {
    pub fn new(keymaps: &'a Keymaps<A>) -> Self {
        Self {
            keymaps,
            pending: None,
        }
    }

    pub fn feed(&mut self, key: &Key, scope: Scope) -> Match<A> {
        if let Some(pending) = self.pending.take()
            && pending.scope == scope
        {
            if *key == Key::from_code(KeyCode::Esc) {
                return Match::Cancelled;
            }
            return self
                .keymaps
                .second(pending.scope, &pending.prefix, key)
                .map(|id| Match::Execute(self.keymaps.binding(id).action))
                .unwrap_or(Match::Cancelled);
        }
        match self.keymaps.lookup(scope, key) {
            Some(DispatchEntry::Single(id)) => Match::Execute(self.keymaps.binding(*id).action),
            Some(DispatchEntry::Chord(_)) => {
                self.pending = Some(Pending {
                    scope,
                    prefix: *key,
                });
                Match::Pending
            }
            None => Match::Unmatched,
        }
    }

    pub fn hints(&self, scope: Scope) -> Option<ChordView<'a, A>> {
        self.pending
            .as_ref()
            .filter(|pending| pending.scope == scope)
            .and_then(|pending| self.keymaps.chord_view(pending.scope, pending.prefix))
    }

    pub fn cancel(&mut self) {
        self.pending = None;
    }
}
