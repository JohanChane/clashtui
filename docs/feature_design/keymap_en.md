# Key Event Handling and Conflict Detection Design

## KeyEvent Normalization

### Problem Scenarios

1. **Inconsistent `Shift` reporting across platforms and terminals**:
   - For ASCII letters, terminals variously report `Char('G')`, `Char('G') + SHIFT`, or `Char('g') + SHIFT`.
   - For printable symbols and digits (e.g. pressing `Shift + /` to type `?` on a US keyboard, `Shift + 7` to type `/` on a German keyboard, or `Shift + &` to type `1` on a French AZERTY keyboard), traditional Unix terminals report only the resulting character (`Char('?')`, `Char('/')`, `Char('1')`), whereas the native Windows console reader (`crossterm`) and some enhanced terminal protocols attach `SHIFT` alongside the resulting character.

### Unified Cross-Platform Normalization (`Key::normalize`)

- **Never guess keyboard layouts**: ClashTui never translates `<S-/>` into `?` or `<S-1>` into `!`, avoiding US-layout assumptions that break non-US keyboards.
- **Normalize resulting characters once at entry**:
  1. `BackTab` normalizes to `Tab + SHIFT` (`<S-Tab>`).
  2. ASCII letters and `SHIFT` normalize both ways: `Char('G')`, `Char('G') + SHIFT`, `Char('g') + SHIFT`, and config entries `"G"` or `"<S-g>"` all collapse to `"G"`.
  3. Non-letter, non-whitespace, non-control printable characters with *only* `SHIFT` (no `Ctrl`/`Alt`/`Super`) strip the redundant `SHIFT` flag (`Char('?') + SHIFT` -> `?`, `Char('/') + SHIFT` -> `/`, `Char('1') + SHIFT` -> `1`). In `keymap.yaml`, writing redundant `<S-?>` or `<S-1>` is rejected at parse time with a hint to write the resulting character (`?` or `1`) directly.
  4. Whitespace (`<S-Space>`), named keys (`<S-Tab>`, `<S-Up>`, `<S-F5>`), and multi-modifier combinations (`<C-S-f>`, `<A-S-/>`) preserve `SHIFT` untouched.

## Key Conflict Detection

At startup, ClashTui applies the active core config, default overrides, and unbindings (`action: null`) to compile one immutable effective keymap per page/focus scope:

- Duplicate complete sequences in the same scope, or a single key overlapping a chord prefix, abort startup with an error.
- The same overlaps between `app` and any page also fail, reporting both scopes, sequences, and actions.
- Chords that only share a prefix (such as `gp` and `gg`) can coexist; separate pages and file panes may reuse complete sequences.
- User config overrides built-in bindings by complete sequence; `action: null` removes a binding before conflict validation.

`App` owns the single pending-chord state. While modal overlays (`PopUp` or `HelpPanel`) are open, pending chords are cancelled and keys are routed exclusively to the active modal. Dispatch, `Which?`, and help read the same effective keymap so display and behavior never diverge. Tab labels always show fixed 1-based positions regardless of key bindings.
