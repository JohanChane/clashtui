# Key Conflict Detection Design

Startup applies the active core configuration, default overrides, and unbindings before composing an effective map for each page/focus context.

- Duplicate complete sequences within a scope, and single keys overlapping chord prefixes, stop startup with an error.
- The same conflicts between `app` and any page are also rejected. Errors identify both scopes, sequences, and actions.
- `gp` and `gg` can share their prefix. Separate pages and file panes can reuse complete sequences.
- User configuration overrides built-in bindings by complete sequence. `action: null` removes a binding before conflict validation.

App owns the single pending-chord state. Dispatch, Which, and help read the same effective map so their behavior stays consistent. Tab labels show fixed one-based positions, independent of key bindings.
