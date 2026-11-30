# Key Conflict Detection Design

At startup, Clashtui applies the active core config, default overrides, and unbindings to build one effective keymap per page/focus scope:

- Duplicate complete sequences in the same scope, or a single key overlapping a chord prefix, abort startup with an error.
- The same overlaps between `app` and any page also fail, reporting both scopes, sequences, and actions.
- Chords that only share a prefix (such as `gp` and `gg`) can coexist; separate pages and file panes may reuse complete sequences.
- User config overrides built-in bindings by complete sequence; `action: null` removes a binding before conflict validation.

`App` owns the single pending-chord state. Dispatch, `Which`, and help read the same effective keymap so display and behavior never diverge. Tab labels always show fixed 1-based positions regardless of key bindings.
