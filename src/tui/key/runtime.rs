//! Immutable bindings for each page/focus context. All shortcut views use these maps.

use super::config::{self, ResolvedBinding};
use super::{Key, KeySequence, Scope, ScopedAction, notation};
use anyhow::{Context, Result, bail, ensure};
use serde_yml::{Mapping, Value};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

/// An index into one immutable Keymaps instance; never a copy of a binding.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::tui) struct BindingId(usize);

/// The sole owner of a resolved binding's action and presentation text.
#[derive(Debug)]
pub(in crate::tui) struct RuntimeBinding<A> {
    /// The defining scope, even when another page indexes this binding.
    pub source_scope: Scope,
    pub on: KeySequence,
    pub action: A,
    pub desc: String,
    /// Format once; help borrows this text every frame.
    pub key_text: String,
}

#[derive(Default)]
struct KeyLookup {
    dispatch: HashMap<Key, DispatchEntry>,
    // Guards only: these never become executable bindings or help rows.
    disabled: HashSet<KeySequence>,
}

pub(super) enum DispatchEntry {
    Single(BindingId),
    Chord(ChordIndex),
}

#[derive(Default)]
pub(super) struct ChordIndex {
    submap: HashMap<Key, BindingId>,
}

/// Ordered references into the binding store, without copying descriptions.
pub(in crate::tui) struct BindingView<'a, A> {
    bindings: &'a [RuntimeBinding<A>],
    ids: &'a [BindingId],
}

impl<A> Clone for BindingView<'_, A> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<A> Copy for BindingView<'_, A> {}

impl<'a, A> BindingView<'a, A> {
    pub fn iter(self) -> impl ExactSizeIterator<Item = &'a RuntimeBinding<A>> + Clone {
        self.ids.iter().map(move |id| &self.bindings[id.0])
    }

    pub fn len(self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(self) -> bool {
        self.ids.is_empty()
    }
}

/// A transient presentation of the exact branch used for matching.
/// Only the reference list is allocated.
#[derive(Debug)]
pub(in crate::tui) struct ChordView<'a, A> {
    pub prefix: Key,
    bindings: Vec<&'a RuntimeBinding<A>>,
}

impl<'a, A> ChordView<'a, A> {
    pub fn bindings(&self) -> &[&'a RuntimeBinding<A>] {
        &self.bindings
    }

    pub fn rows(&self) -> impl Iterator<Item = (String, &'a str)> + '_ {
        self.bindings
            .iter()
            .map(|binding| (binding.on.as_slice()[1].to_string(), binding.desc.as_str()))
    }
}

/// Case-grouped alphabetical key order (`a`, `A`, `b`, `B`, ...) so paired bindings
/// like `d`/`D`, `u`/`U`, `f`/`F`, `g g`/`G`, and `s *`/`S *` stay adjacent in Help and Which?.
fn cmp_key_text(a: &str, b: &str) -> std::cmp::Ordering {
    for (ca, cb) in a.chars().zip(b.chars()) {
        let ka = (ca.to_ascii_lowercase(), ca.is_ascii_uppercase(), ca);
        let kb = (cb.to_ascii_lowercase(), cb.is_ascii_uppercase(), cb);
        match ka.cmp(&kb) {
            std::cmp::Ordering::Equal => continue,
            non_eq => return non_eq,
        }
    }
    a.len().cmp(&b.len())
}

pub(in crate::tui) struct Keymaps<A> {
    // Only this array owns binding data; all other collections store IDs.
    bindings: Box<[RuntimeBinding<A>]>,
    // Source-only lists, sorted for help; App is not repeated in page lists.
    scope_bindings: HashMap<Scope, Box<[BindingId]>>,
    // Effective execution tables: global bindings plus each page's bindings.
    key_lookup: HashMap<Scope, KeyLookup>,
}

pub(in crate::tui) type ScopeLoader<A> = fn(Value) -> Result<Vec<ResolvedBinding<A>>>;

impl<A: ScopedAction> Keymaps<A> {
    pub fn from_loaders(
        value: Mapping,
        core: &str,
        loaders: [(Scope, ScopeLoader<A>); 8],
    ) -> Result<Self> {
        let mut sections = config::sections(value, core)?;
        let mut scopes = HashMap::new();
        for (scope, load) in loaders {
            let bindings = load(sections.remove(&scope).unwrap_or_default())
                .with_context(|| format!("failed to load keymap for {}", scope.name()))?;
            scopes.insert(scope, bindings);
        }
        Self::from_bindings(scopes)
    }

    /// Move resolved data into one store, then compile ID-only lookup tables.
    pub fn from_bindings(mut scopes: HashMap<Scope, Vec<ResolvedBinding<A>>>) -> Result<Self> {
        let mut bindings = Vec::new();
        let mut scope_bindings = HashMap::new();
        let mut scope_disabled = HashMap::new();
        for scope in Scope::ALL {
            let mut ids = Vec::new();
            let mut disabled = HashSet::new();
            for binding in scopes.remove(&scope).unwrap_or_default() {
                let on = binding.on;
                let Some(action) = binding.action else {
                    disabled.insert(on);
                    continue;
                };
                on.validate_action()?;
                ensure!(
                    action.scope() == scope,
                    "binding action belongs to another scope"
                );
                ids.push(BindingId(bindings.len()));
                bindings.push(RuntimeBinding {
                    source_scope: scope,
                    on,
                    action,
                    desc: binding.desc,
                    key_text: notation::format_sequence(on.as_slice()),
                });
            }
            ids.sort_by(|a, b| cmp_key_text(&bindings[a.0].key_text, &bindings[b.0].key_text));
            scope_bindings.insert(scope, ids.into_boxed_slice());
            scope_disabled.insert(scope, disabled);
        }
        let mut maps = Self {
            bindings: bindings.into_boxed_slice(),
            scope_bindings,
            key_lookup: HashMap::new(),
        };
        for scope in Scope::ALL {
            maps.validate_global_conflicts(scope)?;
            let ids = maps.scope_bindings[&Scope::App]
                .iter()
                .chain(maps.page_ids(scope))
                .copied();
            let mut lookup = KeyLookup::compile(ids, &maps.bindings)?;
            lookup.disabled.extend(&scope_disabled[&Scope::App]);
            lookup.disabled.extend(&scope_disabled[&scope]);
            maps.key_lookup.insert(scope, lookup);
        }
        Ok(maps)
    }

    fn validate_global_conflicts(&self, scope: Scope) -> Result<()> {
        for global in self.global_bindings().iter() {
            for local in self.page_bindings(scope).iter() {
                ensure!(
                    !global.on.as_slice().starts_with(local.on.as_slice())
                        && !local.on.as_slice().starts_with(global.on.as_slice()),
                    "key binding conflict: `app` `{}` ({}) conflicts with `{}` `{}` ({}); rebind or unbind one of these sequences",
                    global.key_text,
                    global.action.get_doc(),
                    scope.name(),
                    local.key_text,
                    local.action.get_doc(),
                );
            }
        }
        Ok(())
    }
}

impl<A> Keymaps<A> {
    pub fn binding(&self, id: BindingId) -> &RuntimeBinding<A> {
        &self.bindings[id.0]
    }

    fn view<'a>(&'a self, ids: &'a [BindingId]) -> BindingView<'a, A> {
        BindingView {
            bindings: &self.bindings,
            ids,
        }
    }

    fn page_ids(&self, scope: Scope) -> &[BindingId] {
        if scope == Scope::App {
            &[]
        } else {
            &self.scope_bindings[&scope]
        }
    }

    pub fn global_bindings(&self) -> BindingView<'_, A> {
        self.view(&self.scope_bindings[&Scope::App])
    }

    pub fn page_bindings(&self, scope: Scope) -> BindingView<'_, A> {
        self.view(self.page_ids(scope))
    }

    fn effective_ids(&self, scope: Scope) -> Vec<BindingId> {
        let mut ids: Vec<_> = self.scope_bindings[&Scope::App]
            .iter()
            .chain(self.page_ids(scope))
            .copied()
            .collect();
        ids.sort_by(|a, b| cmp_key_text(&self.binding(*a).key_text, &self.binding(*b).key_text));
        ids
    }

    pub fn effective_bindings(
        &self,
        scope: Scope,
    ) -> impl ExactSizeIterator<Item = (BindingId, &RuntimeBinding<A>)> {
        self.effective_ids(scope)
            .into_iter()
            .map(|id| (id, self.binding(id)))
    }

    fn chord(&self, scope: Scope, prefix: &Key) -> Option<&ChordIndex> {
        match self.lookup(scope, prefix) {
            Some(DispatchEntry::Chord(chord)) => Some(chord),
            _ => None,
        }
    }

    pub(super) fn lookup(&self, scope: Scope, key: &Key) -> Option<&DispatchEntry> {
        self.key_lookup[&scope].dispatch.get(key)
    }

    pub(super) fn second(&self, scope: Scope, prefix: &Key, key: &Key) -> Option<BindingId> {
        self.chord(scope, prefix)?.submap.get(key).copied()
    }

    pub(super) fn has_disabled_prefix(&self, scope: Scope, key: Key) -> bool {
        self.key_lookup[&scope]
            .disabled
            .iter()
            .any(|sequence| sequence.as_slice()[0] == key)
    }

    pub(super) fn is_disabled(&self, scope: Scope, sequence: KeySequence) -> bool {
        self.key_lookup[&scope].disabled.contains(&sequence)
    }

    pub fn chord_view(&self, scope: Scope, prefix: Key) -> Option<ChordView<'_, A>> {
        let chord = self.chord(scope, &prefix)?;
        let mut bindings: Vec<_> = chord.submap.values().map(|id| self.binding(*id)).collect();
        // All candidates have the same prefix, so full key text orders second keys too.
        bindings.sort_by(|a, b| cmp_key_text(&a.key_text, &b.key_text));
        Some(ChordView { prefix, bindings })
    }

    /// Expand binding IDs and chord candidates for inspection.
    pub fn describe(&self, scope: Scope) -> String
    where
        A: std::fmt::Debug,
    {
        let mut output = String::from("ID\tScope\tKeys\tAction\tDescription\n");
        for (id, b) in self.effective_bindings(scope) {
            writeln!(
                output,
                "{}\t{}\t{}\t{:?}\t{}",
                id.0,
                b.source_scope.name(),
                b.key_text,
                b.action,
                b.desc
            )
            .unwrap();
        }
        let mut prefixes: Vec<_> = self.key_lookup[&scope]
            .dispatch
            .iter()
            .filter_map(|(key, entry)| matches!(entry, DispatchEntry::Chord(_)).then_some(*key))
            .collect();
        prefixes.sort_by_cached_key(ToString::to_string);
        for prefix in prefixes {
            let view = self.chord_view(scope, prefix).expect("indexed chord");
            let chord = self.chord(scope, &prefix).expect("indexed chord");
            let candidates = view
                .bindings
                .iter()
                .map(|binding| {
                    let second = binding.on.as_slice()[1];
                    format!("{second}={}", chord.submap[&second].0)
                })
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(output, "Prefix {prefix}: candidates [{candidates}]").unwrap();
        }
        output
    }
}

impl KeyLookup {
    fn compile<A>(
        ids: impl Iterator<Item = BindingId>,
        bindings: &[RuntimeBinding<A>],
    ) -> Result<Self> {
        let mut lookup = Self::default();
        for id in ids {
            let binding = &bindings[id.0];
            match binding.on {
                KeySequence::Single(key) => {
                    match lookup.dispatch.insert(key, DispatchEntry::Single(id)) {
                        None => {}
                        Some(DispatchEntry::Single(_)) => {
                            bail!("duplicate key binding `{}`", binding.key_text);
                        }
                        Some(DispatchEntry::Chord(_)) => {
                            bail!("prefix conflict for `{}`", binding.key_text);
                        }
                    }
                }
                KeySequence::Chord([first, second]) => {
                    let entry = lookup
                        .dispatch
                        .entry(first)
                        .or_insert_with(|| DispatchEntry::Chord(ChordIndex::default()));
                    let DispatchEntry::Chord(chord) = entry else {
                        bail!(
                            "prefix conflict: `{first}` is both a single-key binding and the first key of `{}`",
                            binding.key_text
                        );
                    };
                    ensure!(
                        chord.submap.insert(second, id).is_none(),
                        "duplicate key binding `{}`",
                        binding.key_text
                    );
                }
            }
        }
        Ok(lookup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::key::Document;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum StubAction {
        AppQuit,
        LogsClear,
    }

    impl Document for StubAction {
        fn get_doc(&self) -> &'static str {
            match self {
                Self::AppQuit => "Quit",
                Self::LogsClear => "Clear",
            }
        }
    }

    impl ScopedAction for StubAction {
        fn scope(self) -> Scope {
            match self {
                Self::AppQuit => Scope::App,
                Self::LogsClear => Scope::Logs,
            }
        }
    }

    #[test]
    fn empty_sources_keep_their_indices_without_phantom_bindings() {
        let maps = Keymaps::<StubAction>::from_bindings(HashMap::new()).unwrap();
        assert!(maps.bindings.is_empty());
        for scope in Scope::ALL {
            assert!(maps.scope_bindings[&scope].is_empty());
            assert!(maps.key_lookup[&scope].dispatch.is_empty());
            assert_eq!(maps.effective_bindings(scope).len(), 0);
        }
    }

    #[test]
    fn runtime_construction_rejects_unmatchable_sequences_and_wrong_sources() {
        let binding = ResolvedBinding {
            on: KeySequence::Chord(["g".parse().unwrap(), "<Esc>".parse().unwrap()]),
            action: Some(StubAction::LogsClear),
            desc: "Clear".into(),
        };
        assert!(Keymaps::from_bindings([(Scope::Logs, vec![binding])].into()).is_err());

        let binding = ResolvedBinding {
            on: KeySequence::Single("x".parse().unwrap()),
            action: Some(StubAction::AppQuit),
            desc: "Quit".into(),
        };
        assert!(Keymaps::from_bindings([(Scope::Logs, vec![binding])].into()).is_err());
    }
}
