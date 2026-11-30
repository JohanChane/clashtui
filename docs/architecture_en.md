# Development Documentation

This document describes the code architecture of Clashtui for developers to understand the project structure.

Service control follows the [script protocol](service_scripts_en.md). Platform service commands live in `contrib/scripts/coresrvctrl/`; Rust handles generic configuration, execution, terminal ownership and process management.


`scripts/config` loads immutable definitions, `scripts/variables` expands templates using caller-provided `ScriptEnv` and port resolver closures, and `scripts/action` owns action inputs and status parsing. `command` runs neutral process specifications; core checks use capture and permission repair uses inherit. `tui/commands` owns the loaded script config, schedules one task at a time, and returns completion events to App; `tui/term` provides cancellable terminal handoff and mode restoration. `functions/service` owns dual-core reload orchestration and the synchronous CLI bridge. Installers own default resources.

## Tech Stack

- Language: Rust (Edition 2024)
- Build System: Cargo
- TUI Framework: ratatui + crossterm
- Async Runtime: tokio
- Config/Persistence: serde + serde_yml
- HTTP Client: minreq
- CLI Parser: clap

## Directory Structure

```
src/
├── main.rs              # Entry point: five-phase startup flow
├── command.rs           # Neutral process engine: capture / inherit / run
├── command/             # Unix process groups / Windows Jobs and signal scopes
├── config.rs            # Config module entry (symmetric CoreType path & endpoint access)
├── config/
│   ├── core.rs          # CoreType enum, ConfigFile, MihomoOverride
│   ├── database.rs      # ProfileManager (per-core isolated; ProfileType: File/Url/Template)
│   ├── singbox.rs       # sing-box inbounds parser and local proxy port extraction
│   └── fs.rs            # Config dir resolution, atomic_write, load_save! macro, filename constants
├── scripts.rs           # Built-in action ID constants and protocol exports (no global state)
├── scripts/             # config.rs / variables.rs / action.rs
├── perms.rs             # Unix startup core directory permission checks and interactive sudo repair
├── darwin_dns.rs        # macOS launchd sing-box TUN DNS supervisor wrapper
├── functions.rs         # Headless business logic entry
├── functions/
│   ├── core_check.rs    # Dual-core merged config validation (mihomo -t / sing-box check)
│   ├── service.rs       # Dual-core reload state machine, proxy port lookup, and CLI script bridge
│   ├── http.rs          # External subscription/provider HTTP downloads, BasicAuth, domain parsing
│   ├── file.rs          # File domain entry (net_resource / profile / template)
│   ├── file/
│   │   ├── net_resource.rs   # Remote provider extraction and parallel updates
│   │   ├── profile.rs        # Profile CRUD, import, update, unified dual-core rendering & save
│   │   ├── profile/local.rs  # Local profile disk model
│   │   └── template.rs       # Placeholder resolution and expansion (mihomo.rs / singbox.rs)
│   ├── restful.rs       # Local core Clash REST API client (including core mismatch guard)
│   └── restful/         # types.rs / core_detect.rs / proxies.rs / utils.rs
├── cli.rs               # Clap CLI definitions and early-exit dispatch
├── cli/
│   ├── handler.rs       # CLI subcommand dispatch (profile/service/mode)
│   ├── update.rs        # GitHub Release version check and binary update
│   └── utils.rs         # Version info and shell completion generation
├── tui.rs               # TUI module entry
└── tui/
    ├── app.rs           # App struct, event loop (~50fps), key routing
    ├── app/
    │   ├── actions.rs   # Global actions, tab targets, and default bindings
    │   ├── hub.rs       # Tab list and CoreMonitor; Init, Shown, Hidden, broadcast
    │   └── tests.rs     # Global shortcut and tab-label regression tests
    ├── commands.rs      # Single-task scheduler (owns ScriptConfig), completion events, presentation
    ├── event.rs         # Event, CoreEvent, FileEvent, CoreStatus (+ event/bus.rs)
    ├── page.rs          # Page, Cx, Host, and Tick (+ page/split.rs)
    ├── monitor.rs       # CoreMonitor and dual-core service status snapshots
    ├── ops.rs           # Shared operations and event broadcasts
    ├── key.rs           # Keys, typed sequences, default-binding macro, loading (+ key/*)
    ├── signals.rs       # OS signal handling
    ├── input.rs         # Single reader with acknowledged pause
    ├── term.rs          # Exclusive terminal lease, raw_mode, and TerminalState restoration
    ├── theme.rs         # Theme loading
    ├── utils.rs         # Formatting utilities
    ├── popup.rs         # Modal popup container & definitions (+ popup/{builder,wrapper,confirm,input,fzf}.rs)
    ├── widget.rs        # Overlay widgets entry (+ widget/{help,which}.rs)
    └── tab.rs           # Tab enum, newtype_tab!/enum_dispatch! macros (+ tab/*)
```

## Startup Flow (5 Phases)

The program entry point is `src/main.rs`, which executes five phases in order:

1. **CLI Parse** — Parse command-line arguments and environment variables (`CLASHTUI_CONFIG_DIR`), handle early exits (e.g. `--generate-shell-completion`)
2. **Config Init** — Determine config directory, load `config.yaml` + `clashtui.db`, create missing directories and files
3. **TUI Init** — Load keymap (`keymap.yaml`), theme (`theme.yaml`), set terminal raw mode, register panic hook
4. **Event Loop** — Run `App::serve()`, looping to process rendering, events, and async tasks
5. **Restore & Save** — Exit raw mode, save `clashtui.db`

If the command line has subcommands (`profile`, `service`, `mode`, `update`), phases 3-5 are skipped and the subcommand executes directly before exiting.

## Config System

### Config Directory Resolution

Priority from high to low:
1. `--config-dir` command-line argument
2. `CLASHTUI_CONFIG_DIR` environment variable
3. `data/` subdirectory next to the executable (portable mode)
4. `$XDG_CONFIG_HOME/clashtui`
5. `~/.config/clashtui`

### Config Loading

- `ConfigFile` — Loads core paths and service config from `config.yaml`
- `MihomoOverride` / `core_override_config.json` — Loads API address, secret, and local proxy address for each core
- `ProfileManager` — Loads per-core isolated profile lists and current selections from `clashtui.db`
- The three are merged into a `Config` struct, globally accessible via `config::CONFIG`

### Persistence

Uses the `load_save!` macro to auto-generate `from_file()` and `to_file()` methods. Format is YAML.

## TUI Architecture

### Event Loop

Runs in `App::serve()`, looping at ~50fps (20ms/frame):

```
Per-frame flow:
1. Handle resize (atomic flag, processed at frame top to avoid races)
2. terminal.draw(render) — render current frame
3. sync() — advance completed async tasks
4. tokio::select! wait for next event (key/tick/resize)
5. Handle key event
```

### Effective Binding Maps and Input State

`Key` represents normalized terminal input; page `Action` enums represent commands. `KeySequence` distinguishes a single key from a two-key chord throughout configuration and runtime. `key_map!` declares typed defaults and configuration parsers. `Keymaps::from_config` applies core-specific scopes, default overrides, and unbindings, then checks each page against global bindings. Identical complete sequences and single-key/chord prefix overlaps stop startup with an error; `gp` and `gg` can share a prefix.

`Keymaps` owns each `RuntimeBinding` once. `scope_bindings` indexes IDs by source, and `key_lookup` compiles global and page IDs for each focus context. Profile and Template have separate lookup tables; Status uses the global table. The store is installed in a read-only `OnceLock` only after all validation succeeds.

Input handling:

1. Popups capture raw keys and cancel any pending chord.
2. Help handles scrolling and dismissal. Starting a global chord closes help and retains only global candidates for that sequence.
3. App's `Matcher` uses the effective map and returns `Pending`, `Execute(Action)`, `Cancelled`, or `Unmatched`.
4. App executes global actions or passes typed page actions to `TuiTab::handle_action`.

App owns the only mutable pending-chord state. Tab changes, focus changes, and popups do not inherit old candidates. Esc and unmatched second keys are consumed. Help borrows the binding store. Tab labels display fixed one-based positions, independent of key bindings. Which borrows candidates from the original prefix branch and sorts them at display time without persistent copies of descriptions or candidate order. Its title shows the pending prefix; pages need no matching state.

### Popups and Tabs

`PopUp` manages stacked modal popups via inherent `render(&mut self, f)` and `sync(&mut self)` methods. Text popups handle raw keys through their own `handle_key_event` methods.

`TuiTab` is the tab surface: `title`, `input_scope`, `handle_action`, `render`, `deliver`, and `sync(now)`. Page containers receive resolved actions.

### Tab System

`Page` is the content trait: `on_event`, `on_action`, `render`, and an optional `TICK`. `Host<P>` runs one page. Event tasks and action tasks are separate. The next `Tick` is sent only while the page is shown, after its event tasks have finished, and then after `TICK`. Action tasks (popups, delay tests) do not delay `Tick`.

`Split<L, R>` holds two pages (Profile and Template). Both receive each event. Only the focused side receives actions. The File tab switches focus itself.

`Hub` owns the seven tabs and `CoreMonitor`. Startup delivers `Init` to every tab, then `Shown` to the first. Changing tabs delivers `Hidden`, then `Shown`. Broadcast events go to `CoreMonitor` and the visible tab; hidden tabs reload on `Shown`.

`enum_dispatch!` unifies the tab newtypes into one `Tab` enum. `newtype_tab!` wraps `Host<P>` and implements `TuiTab`.

### Async Task Model

Async work uses `FutureSet<P>` (`tokio::task::JoinSet`):

- Pages spawn with `async { ... }.spawn_at(cx)`
- A finished task returns `Box<dyn FnOnce(&mut P) + Send>`
- `Host::sync(now)` applies those callbacks on the UI thread, then checks `Tick`

`emit` queues a broadcast. `App::serve` owns the `Inbox` and handles one event at a time on the UI thread. Lifecycle events are not broadcast; `Hub` and `Host` deliver them directly.

Error handling:
- `tri!()` macro — capture errors and display a popup to the user
- `tri!(, or_cancel)` — silently swallow errors

### Popups

Popups use a `oneshot` channel pattern:
- Call `Input::new().with_title(...).build_and_send().await` to block and wait for user input
- Popup events are managed by `PopUp::check()` and `PopUp::handle_key_event()`
- Use popups only when user input is required; simple confirm/error uses inline state display

## Core Macros

| Macro | Location | Purpose |
|-------|----------|---------|
| `tri!` | `tab.rs` | Error handling in async callbacks |
| `key_map!` | `key.rs` | Declare default bindings and parsers, without mutable runtime state |
| `newtype_tab!` | `tab.rs` | Generate a tab wrapper around `Host`, implement `TuiTab` |
| `enum_dispatch!` | `tab.rs` | Dispatch Tab enum variants to trait methods |
| `load_save!` | `config/fs.rs` | Generate `from_file()` / `to_file()` for YAML config types |

### key_map! Macro

`key_map!(Logs, Action, DefaultBindings::new()...)` declares the scope's action variant and defaults. `DefaultBindings::with_keys` and `with_chords` declare single keys and chords. Configuration resolves nested sections directly to `Scope`, without intermediate path strings. The generated `km::bindings` applies overrides and returns typed `Action` bindings for context composition.

`keymap.yaml` uses lists such as `[{on: j, action: MoveDown, desc: "Move down"}]`. The `on` field accepts a single key or a two-key sequence; `action: null` unbinds it. See [Getting Started](getting_started_en.md) for the configuration contract.

## Features

| Feature | Default | Description |
|---------|---------|-------------|
| `customized-theme` | ☑ | Custom theme support (auto-enables `tui`) |
| `tui` | (indirect) | ratatui + crossterm + tokio dependencies |
| `deprecated` | ☐ | Deprecated functionality |

Use `#[cfg(feature = "tui")]` rather than `#[cfg(feature = "customized-theme")]` for conditional compilation, unless it's theme-specific code.

## Business Logic

Dual-core config validation, service reload bridging, external HTTP downloads, file operations, and local Clash REST APIs live in `functions/`:

| Module | Responsibility |
|--------|----------------|
| `core_check` | Dual-core merged config validation (`mihomo -t` / `sing-box check`) through `command::capture` |
| `service` | Dual-core reload state machine, proxy port lookup, and synchronous CLI script bridge |
| `http` | External subscription downloads, BasicAuth handling, and domain extraction |
| `file` | Profile import/update/unified rendering, remote provider fetches, and Template expansion |
| `restful` | Local core Clash REST API: get/set config, switch proxies, query connections, stream logs |

## Build Script

`build.rs` generates a version number via git, formatted as `{CARGO_PKG_VERSION}-{git-short-hash}[-dirty]`, stored in the `CLASHTUI_VERSION` environment variable.

## Version Naming Convention

- Crate name is `clashtui` (Cargo.toml)
- Internal identifiers use `clashtui` (`CLASHTUI_VERSION`, `CLASHTUI_CONFIG_DIR`, config directory `~/.config/clashtui`)
- All environment variables, YAML keys, and user-visible strings use `clashtui`

## Adding a Tab

1. Define content implementing `BasicTabContent` and `TabContent` (or the dual-panel traits).
2. Add `Scope`, `Action`, and a configuration loader in `key/runtime.rs`; register the configuration scope in `key/config.rs`.
3. Declare defaults with `key_map!`, generate the wrapper with `newtype_tab!(MyTab(MyContent), MyScope)`, and register it in `tab.rs`'s `enum_dispatch!`.
4. Add the tab to `App::new()` and update `TabTarget` and default navigation bindings. Keep their order consistent with the tab list.
5. Dual panels expose separate actions and scopes; `input_scope` selects the effective map by focus.
