# External Script (`scripts.json`) Architecture Design

## Motivation and Trade-offs

Maintaining cross-platform external integrations directly in Rust (`systemd`/`openrc`/`launchd`/`nssm` service control, Windows registry system proxy, `xdg-open`/`open`/Windows file launching and quote escaping, `wl-copy`/`xclip`/`pbcopy`/`osc52`/PowerShell clipboard) creates two problems:
1. **High maintenance cost in Rust**: Divergent OS tools, privilege models, desktop environments, and output formats lead to brittle `#[cfg]` branches and compile-time service features.
2. **Limited user adaptability**: Hardcoded commands cannot easily adapt to headless SSH servers, terminal workflows (`nvim`, `yazi`), or custom service supervisors.

**Design decision**: Delegate platform-specific operations to `scripts.json` and external scripts (Shell / PowerShell) under the config directory. The installer writes the platform- and `scope`-specific `scripts.json` at install time (`core_service` in `config.yaml` keeps only `service_name`), while Rust stays a **platform-neutral process runner and action protocol layer**. This keeps Rust simple and lets users customize commands or extend the `CoreSrvCtl` menu directly. For user configuration see [script guide (中文)](../script/overview_zh.md); for thread and channel architecture see [framework docs (中文)](../framework/README_ZH.md).

## Core Mechanisms

- **Built-in protocol IDs + custom menu actions**: Fixed IDs (`stop_core`, `restart_core`, `reload_core`, `status_core`, `copy`, `edit_file`, `open_dir`) back internal workflows by contract (e.g. `status_core` parses status keywords from stdout). Any action with a `label` (built-in or user-defined) is filtered by active `core` and rendered in the `CoreSrvCtl` menu.
- **`program` + argument array (no shell string concatenation)**: Actions specify an executable and discrete `args` entries. Rust expands variables (`${root}`, `${service_name}`, `${target_path}`, etc.) per argument, eliminating space-splitting and quote double-escaping bugs from `%s` command string templates.
- **Three interactive modes, error-only output, and single-slot preemption**:
  - `false` (`Capture`): runs in the background with `stdin` nullified (piped for `copy`) and output captured (status probes, clipboard, file openers, Windows service/system proxy) without blocking the UI.
  - `true` (`Interactive`): suspends the TUI and hands over the terminal (`vim`, `yazi`, interactive logs), waiting for Enter before restoring the TUI.
  - `"auto"` (on-demand interactive): runs in `Capture` mode first; only if the child exits with code `77` (interactive authentication required) and stdin is a terminal does it hand over the terminal and re-run in `Interactive` mode, returning straight to the TUI on exit `0` without waiting for Enter (non-zero exits still wait for Enter to keep diagnostics visible). Paired with `"output": "error_only"`, successful runs stay silent while failures display escaped captured diagnostics.
  - The TUI uses a single task slot: user-triggered actions automatically preempt in-flight background status polls.
- **Shared POSIX shell library and env injection**: Every script action receives `CLASHTUI_SCRIPT_DIR` (matching `${root}`). Unix ships `scripts/lib/clashtui.sh` (`run_privileged`, `fail`, exit code `77`) sourced in-process; when stdin is not a terminal, `run_privileged` runs `LC_ALL=C sudo -n` and exits `77` immediately on auth prompts without touching `/dev/tty`.
- **Safety and fault isolation**: Clashtui refuses to load `scripts.json` if any path component is a symlink. Missing or invalid `scripts.json` disables only script-backed actions without breaking other tabs or config validation, and Clashtui never overwrites user edits at runtime.

## Default Platform Script Responsibilities

| Platform / Backend | Service Control Script | System Proxy / Open / Clipboard |
|---|---|---|
| Linux (`systemd` / `openrc`) | `coresrvctrl/{systemd,openrc}/service.sh` + `lib/clashtui.sh` (`"interactive": "auto"`, `"output": "error_only"`; elevates writes via `sudo` as needed, never elevates status queries) | `files/open.sh`, `clipboard/copy.sh` |
| macOS (`launchd`) | `coresrvctrl/launchd/service.sh` + `lib/clashtui.sh` (`LaunchDaemons` / `LaunchAgents`, `"interactive": "auto"`, `"output": "error_only"`) | `files/open.sh`, `clipboard/copy.sh` |
| Windows (PowerShell + `nssm`) | `coresrvctrl/windows/service.ps1` (`"interactive": false`, `"output": "error_only"`; elevates via system UAC dialog) | `coresrvctrl/windows/sysproxy.ps1` (`false`, `error_only`), `files/open.ps1` (`Invoke-Item -LiteralPath`), `clipboard/copy.ps1` |

## Two Exceptions Kept in Rust

Two platform mechanisms remain in Rust due to startup ordering or process-lifetime constraints:
1. **Unix startup group permission check and repair** (see [layout_and_config_en.md](layout_and_config_en.md)): runs in CLI mode before TUI startup to ensure the Core config directory is writable.
2. **macOS `singbox-darwin-run` service wrapper** (see [platform_macos_en.md](platform_macos_en.md)): launched directly by `launchd` so its process session owns the temporary `SystemConfiguration` DNS handle for the lifetime of `sing-box`, which a one-shot script cannot hold.
