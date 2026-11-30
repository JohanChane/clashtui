# Key Event Handling and Conflict Detection Design

## KeyEvent Normalization and Matching Fallback

### Problem Scenarios

1. **Inconsistent `Shift` reporting across platforms and terminals**:
   - For ASCII letters, terminals variously report `Char('G')`, `Char('G') + SHIFT`, or `Char('g') + SHIFT`.
   - For punctuation (e.g. pressing `Shift + /` to type `?` on a US keyboard), traditional Unix terminals report only `Char('?')`, whereas the native Windows console reader (`crossterm`) reports both the generated character and `SHIFT` (`Char('?') + SHIFT`, i.e. `<S-?>`), and enhanced protocols (Kitty / VT) may report extra modifiers or base keys.
2. **Keyboard layout differences**: Symbol-to-`Shift` mappings vary across layouts (US, German, French, JIS, etc.). On some layouts, typing `/` itself requires `Shift + 7` (`<S-/>`), while `?` lives on another key.

### Trade-offs

- **Never guess keyboard layouts**: Clashtui never translates `<S-/>` into `?` or `<S-1>` into `!`, avoiding US-layout assumptions that break non-US keyboards.
- **Exact match first, single cross-platform defaults**: Built-in bindings declare only the resulting character (e.g. `?`), relying on minimal normalization and a scoped fallback instead of duplicating `<S-?>` bindings on Windows.

### Current Approach: Normalization + Windows Character Fallback

1. **Cross-platform normalization (`Key::normalize`)**:
   - `BackTab` normalizes to `Tab + SHIFT` (`<S-Tab>`).
   - ASCII letters and `SHIFT` normalize both ways: `Char('G')`, `Char('G') + SHIFT`, `Char('g') + SHIFT`, and config entries `"G"` or `"<S-g>"` all collapse to `"G"`.
   - All other characters (digits, punctuation, whitespace, control characters, non-ASCII characters) preserve `SHIFT` as-is — `"?"` and `"<S-?>"` remain distinct keys in the keymap.
2. **Match-time character fallback (`InputPolicy::WindowsNative`, Windows only)**:
   - Lookup always checks exact matches first: an explicit `<S-?>` binding or an explicit `action: null` unbinding (including chord prefixes) takes precedence and blocks fallback.
   - If exact lookup misses under `WindowsNative`, keys with a non-whitespace, non-control `Char(c)` and *only* the `SHIFT` modifier (no `Ctrl`/`Alt`/`Super`) retry without `SHIFT` (so `<S-?>` falls back to `?`). Unix uses `InputPolicy::Exact` with no fallback.

### Unsupported Edge Cases

- **Distinguishing `Shift + g` from uppercase `G`**: On both Unix and Windows, `Shift + g`, `CapsLock`-produced `G`, and `<S-g>` normalize to `"G"` and cannot be bound to separate actions.
- **Unix enhanced keyboard protocols reporting `Shift` on symbols**: If a Unix terminal with Kitty keyboard protocol reports `<S-?>`, `Exact` mode will not fall back to `?` unless `<S-?>` is bound explicitly.
- **Layout-dependent physical key translation**: Binding `<S-/>` matches only `'/' + SHIFT` events, never `'?'`. On layouts where `/` requires `Shift`, pressing `/` on Windows without an explicit `<S-/>` binding falls back to `'/'`, not `'?'`.
- **Unbound `Shift + special character` on Windows**: If a layout or IME emits a non-whitespace character `c` with `Shift` and `<S-c>` is neither bound nor unbound, Windows fallback triggers the plain `c` binding.

## Key Conflict Detection

At startup, Clashtui applies the active core config, default overrides, and unbindings to build one effective keymap per page/focus scope:

- Duplicate complete sequences in the same scope, or a single key overlapping a chord prefix, abort startup with an error.
- The same overlaps between `app` and any page also fail, reporting both scopes, sequences, and actions.
- Chords that only share a prefix (such as `gp` and `gg`) can coexist; separate pages and file panes may reuse complete sequences.
- User config overrides built-in bindings by complete sequence; `action: null` removes a binding before conflict validation.

`App` owns the single pending-chord state. Dispatch, `Which`, and help read the same effective keymap so display and behavior never diverge. Tab labels always show fixed 1-based positions regardless of key bindings.
