# Filetree and Layered Responsibilities

See [README.md](README.md) for the framework diagram index.

## Layering and Unidirectional Dependencies

Module dependencies flow strictly bottom-up with no reverse references (`tui/` likewise maintains a strict acyclic DAG internally):

(`stdio` | `command`) → `config` → (`scripts` | `http`) → `api` → (`core_check` | `profile`) → (`perms` | `service`) → (`cli` | `tui` | `darwin_dns`) → `main`

- **`stdio`**: policy-free stdio write macros (`out!` / `outln!` / `errln!`, returning `io::Result` instead of panicking standard print macros) and `BrokenPipe` detection; zero internal dependencies.
- **`command`**: pure cross-platform synchronous process execution and process-group / Job primitives; unaware of config, cores, scripts, or UI.
- **`config`**: symmetric dual-core configuration model (`"mihomo"` / `"sing-box"`), single-pass path normalization (`CONFIG_ROOT`-relative resolution, `\\?\` stripping), and persistence (`clashtui.db`); never spawns external commands, touches the interactive terminal, or references `tui`.
- **`scripts`**: `scripts.json` schema validation (dual-core `status_core`, `ExecMode` / `OutputMode` / `refresh_core`), single-pass variable expansion, and action protocol; zero global static state.
- **`api` / `http` / `core_check` / `profile` / `perms` / `service`**: synchronous UI-free domain layer (external HTTP 2xx downloads with thread-pool concurrency, local Clash REST API client, dual-core config syntax validation, Profile/Template rendering and subscription traffic parsing, on-demand Unix core-directory permission repair, `switch_core`, and on-demand reload state machine); independent of `tokio`.
- **`cli` / `tui` / `darwin_dns`**: synchronous CLI subcommands, single-threaded event-driven TUI runtime, and macOS DNS daemon wrapper (single-threaded `current_thread` `tokio` is strictly confined inside `tui/`).
- **`main`**: startup orchestration (CLI parsing → Config init → logger init → CLI dispatch or `tui::run()` pre-flight validation of `scripts.json` / `keymap.yaml` / `theme.yaml`) and unified `ExitCode` / `BrokenPipe` exit handling.

## `src/` Directory Tree

The repository uses `foo.rs` + `foo/` module layout throughout (no `mod.rs`):

```text
src/
├── main.rs                          # Startup orchestration, single ExitCode exit, zero-dep UTC log timestamps, and umask
├── stdio.rs                         # Non-panicking stdio write macros (out! / outln! / errln!) and BrokenPipe detection
├── command.rs                       # Synchronous process execution engine (CommandSpec / run / capture / signal_scope / format_error)
├── command/
│   ├── unix.rs                      # POSIX process groups, tcsetpgrp foreground handover, wake pipes, signals, and non-blocking pipes
│   ├── windows.rs                   # Win32 Job Object, suspended creation/resume, UAC Job injection, and named pipes
│   ├── win_cmdline.rs               # Windows CreateProcessW command-line escaping and environment block construction
│   └── tests.rs                     # Unit tests for process execution, pipe truncation, timeout cancellation, and signal guards
├── config.rs                        # Global Config (symmetric CoreType access to paths/controller/proxy URLs and http_timeout) and dir init
├── config/
│   ├── core.rs                      # CoreType, ConfigFile, MihomoOverride, SingboxOverride, and controller URL normalization
│   ├── database.rs                  # ProfileManager (CoreType-isolated CRUD, kind serialization, and atomic disk writes)
│   ├── singbox.rs                   # sing-box 1.12+ inbounds / TUN DNS parsing and local proxy port extraction
│   └── fs.rs                        # XDG config dir discovery, relative path resolution, Windows verbatim stripping, and atomic_write
├── scripts.rs                       # Script protocol entry: built-in action ID constants and protocol type re-exports
├── scripts/
│   ├── config.rs                    # scripts.json loading and static validation (enforces dual-core status_core; supports symlinked dotfiles)
│   ├── variables.rs                 # ScriptEnv and single-pass non-recursive variable expansion (9 built-in vars + lazy port lookup callback)
│   ├── action.rs                    # ActionRequest/Result, menu filtering, forward_completed_output, and status_core protocol parsing
│   └── shell_tests.rs               # Contract tests for Unix contrib/scripts/**/*.sh elevation protocol, named options, and service dispatch
├── perms.rs                         # Unix on-demand targeted group permission check and batched sudo repair on PermissionDenied
├── darwin_dns.rs                    # macOS launchd sing-box TUN DNS daemon wrapper (clashtui singbox-darwin-run)
├── api.rs                           # Synchronous local Clash REST API client (enforces HTTP 2xx)
├── api/
│   ├── types.rs                     # ClashConfig / LogLevel / TunStack and other API data models
│   ├── connection.rs                # Active connection listing and single/all connection termination
│   ├── core_detect.rs               # /version core type identification and ensure_core_matches cross-core guard
│   ├── proxies.rs                   # Proxy group/node catalog and latency testing (+ proxies/tests.rs)
│   └── utils.rs                     # Synchronous HTTP requests, 2xx status validation, and Bearer auth wrapper
├── http.rs                          # Synchronous external subscription/resource HTTP 2xx downloads, parallel_map concurrency, and host extraction
├── core_check.rs                    # Post-merge config syntax validation for both cores (mihomo -t / sing-box check)
├── profile.rs                       # Profile CRUD, import/update, and dual-core recursive deep-merge rendering
├── profile/
│   ├── net_resource.rs              # Dual-core remote resource extraction (Yaml/Json/Binary validation) and parallel fetching
│   ├── traffic.rs                   # subscription-userinfo traffic header parsing, parallel probing, and byte-unit formatting
│   ├── template.rs                  # Template placeholder parsing and unified dual-core expansion entry
│   └── template/
│       ├── mihomo.rs                # Mihomo YAML template expansion
│       └── singbox.rs               # sing-box JSON template expansion and duplicate node disambiguation
├── service.rs                       # Core switching (switch_core), on-demand reload state machine, proxy port probing, and sync CLI script bridge
├── cli.rs                           # Clap CLI argument definitions and early-exit forwarding
├── cli/
│   ├── handler.rs                   # Synchronous profile / service (start|stop|restart|reload|status) / mode subcommand dispatch
│   └── utils.rs                     # Version constant and shell completion generation
├── test_support.rs                  # #[cfg(test)] shared temp-dir guards, fixture readers, exit codes, and single-threaded block_on helper
├── tui.rs                           # tui::run() pre-flight config validation entry and test helpers
└── tui/
    ├── theme.rs                     # Strongly typed Theme schema (deny_unknown_fields + OnceLock) and default theme loading
    ├── input.rs                     # Dedicated std::thread key reader (Unix TtyGuard and pause-drain handshake)
    ├── key.rs                       # Generic key engine entry (Key / KeySequence / DefaultBindings<A>)
    ├── key/
    │   ├── config.rs                # keymap.yaml schema, file.{profile,template} parsing, and override merging
    │   ├── matcher.rs               # Single-scope chord state machine and prefix hint lookup
    │   ├── notation.rs              # Key notation parsing, formatting, and shifted printable key normalization
    │   ├── runtime.rs               # Generic conflict-free binding lookup table (Keymaps<A> / Scope)
    │   └── tests.rs                 # Unit tests for key notation, conflict detection, and chord matching
    ├── event.rs                     # Reverse-dep-free event and cross-thread message bus (UiBus / UiTx / UiRx / UiMsg)
    ├── popup.rs                     # Modal popup stack container (PopUp), MsgBuilder, and type-erased wrappers
    ├── popup/
    │   ├── confirm.rs               # Confirmation and error alert popups
    │   ├── input.rs                 # Text input popup (CJK cursor handling and modifier interception)
    │   ├── select.rs                # Modal list selection popup (SelectPopup)
    │   └── fzf.rs                   # Built-in fuzzy-search list popup
    ├── term.rs                      # TerminalSession, raw-mode setup/restore, disconnect classification, and CancelToken
    ├── term/
    │   ├── sync.rs                  # SyncTerminal (?2026h/?2026l synchronized output and safe non-panicking drop)
    │   ├── handoff.rs               # Coordinator, TerminalClient leases, ExternalModeGuard, and Unix foreground suspend
    │   └── tests.rs                 # Unit tests for synchronized rendering, handoff leases, suspend gating, and disconnect errors
    ├── signals.rs                   # OS signal callbacks posting directly to UiTx::signal and synchronous Unix SIGTSTP/SIGCONT suspend/resume
    ├── monitor.rs                   # CoreMonitor background probing, read-only MonitorView snapshot, and true 0Hz offline policy
    ├── commands.rs                  # Single-slot background task scheduler (status-poll preemption and event-woken shutdown)
    ├── page.rs                      # Page trait, Host runtime, and EventCx / ActionCx (spawn / spawn_task)
    ├── widget/
    │   ├── filter.rs                # Shared FilteredList<K> filter/cursor/Fzf component and case-insensitive Filter
    │   ├── footer.rs                # Unified block-footer badges and bottom-left notice renderer (render_notice)
    │   ├── help.rs                  # Keyboard shortcut help overlay
    │   └── which.rs                 # Two-key chord prefix hint bar (Which-key)
    ├── tab.rs                       # enum Tab dispatch layer directly owning all tab pages
    ├── tab/
    │   ├── status.rs                # Read-only core runtime status and base config view (with sing-box inbound cache)
    │   ├── files.rs                 # Dual-panel File tab (composing Profile and Template)
    │   ├── files/
    │   │   ├── profile.rs           # Profile list management, traffic popup, validation, and update-all (U)
    │   │   └── template.rs          # Template list management and profile generation
    │   ├── proxies.rs               # Proxies tab entry and flat action definitions
    │   ├── proxies/
    │   │   ├── content.rs           # Proxy group state, FilteredList filtering, and sorting
    │   │   ├── handlers.rs          # Node switching and single-node / group latency test actions
    │   │   ├── render.rs            # Collapsed/expanded views, footer status, and latency color rendering
    │   │   └── tree.rs              # Proxy group chain tree expansion builder
    │   ├── connections.rs           # Active connection monitor, FilteredList filtering, ascending/descending sort, and close actions
    │   ├── logs.rs                  # VecDeque log buffer and lazy on-demand WebSocket log thread (delivering via UiMsg::Logs)
    │   ├── settings.rs              # Live core parameter editing and inline error display
    │   └── srvctl.rs                # Service control menu and dual-core status display
    ├── app.rs                       # Event-driven 0Hz-idle redraw loop, tabs: [Tab; 7] container, and footer notices
    └── app/
        ├── actions.rs               # Flat top-level AppAction / Action enums and 8-scope Keymaps assembly
        ├── keymap_tests.rs          # 8-scope keymap assembly and authoritative default_keymap.yaml reconciliation tests
        └── tests.rs                 # In-memory probe injection tests for monitor wakeups, core switching, and batched terminal events
```

## Companion Repository Directories

```text
contrib/
├── default_configs/                 # default_keymap.yaml, dual-core overrides (incl. no_tun), and provider templates
├── scripts/
│   ├── unix.json / windows.json     # Default per-platform scripts.json templates
│   ├── lib/clashtui.sh              # Shared Unix POSIX shell library (elevation protocol, named-option parsing, and service dispatch)
│   ├── coresrvctrl/                 # systemd / openrc / launchd / windows service control scripts
│   ├── clipboard/                   # Cross-platform clipboard and OSC 52 scripts (copy.sh / copy.ps1)
│   └── files/                       # Default file editor and directory opener scripts (open.sh / open.ps1)
├── templates/                       # Mihomo (generic_tpl*.yaml) and sing-box 1.12+ (v1.12-tun_*_tpl.json) config templates
└── themes/                          # Optional semantic theme presets (default, ansi, classic, dracula, gruvbox_dark, catppuccin_latte)

installs/                            # Unix (install) and Windows (install.ps1) install/upgrade/uninstall scripts
tests/                               # Installer (installer.rs + installer/), PTY hangup & broken-pipe (pty_hangup.rs) integration tests, and fixtures
docs/                                # User guides, feature design notes, and framework/ architecture diagrams
```
