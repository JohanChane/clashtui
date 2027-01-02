# Configuration Fields and Custom Script Reference

Related guides: [Quick Start](overview_en.md) · [Core Services and Custom Menu](service_en.md) · [Editing Files and Clipboard](files_clipboard_en.md)

This reference covers every field in `CONFIG_ROOT/scripts.json`, path resolution rules, built-in variables, and I/O contracts for custom scripts.

## Full `scripts.json` Schema

```json
{
  "root": "scripts",
  "actions": [
    {
      "id": "start_core",
      "label": "Start Core",
      "cores": ["mihomo", "sing-box"],
      "refresh_core": true,
      "cmd": {
        "program": "/bin/sh",
        "args": ["${root}/coresrvctrl/systemd/service.sh", "--operation", "start", "--scope", "system", "--service-name", "${service_name}"],
        "mode": "auto",
        "output": "error_only",
        "keep_children_on_success": false,
        "timeout_secs": null
      }
    }
  ]
}
```

Unknown fields in `scripts.json` are rejected during startup validation.

### Top-Level and Action (`actions`) Fields

| Field | Required | Description |
| --- | --- | --- |
| `root` | Required | Script root directory (must be non-empty). Relative paths (such as `"scripts"`) resolve against `CONFIG_ROOT`; absolute paths are also supported. Every command runs with `root` as its working directory. |
| `actions` | Required | List of action definitions (must provide `status_core` covering both `"mihomo"` and `"sing-box"`). |
| `actions[].id` | Required | Unique action identifier; must start with a lowercase ASCII letter and contain only `a-z`, `0-9`, `_`, `-`. |
| `actions[].label` | Optional | Display name in the `CoreSrvCtl` menu (cannot be whitespace-only when set). Omit or set `null` to hide; reserved actions `status_core` / `copy` / `edit_file` / `open_dir` forbid `label`. |
| `actions[].cores` | Optional | Target core list (`"mihomo"`, `"sing-box"`). Omit to apply to both cores; when specified, cannot be empty, contain duplicates, or be `null`. Multiple entries with the same `id` must not overlap in core coverage. |
| `actions[].refresh_core` | Optional | Whether completion invalidates cached service/API status for the target core and triggers an immediate re-probe. Defaults to `true` for core lifecycle actions (`start_core`, `stop_core`, `restart_core`, `reload_core`, `install_core`, `uninstall_core`) and `false` otherwise. Set to `true` on custom actions that change core runtime state. |
| `actions[].cmd` | Required | Executable specification and execution policy (see below). |

### Command (`cmd`) Fields and Defaults

| Field | Default | Description |
| --- | --- | --- |
| `program` | (Required) | Executable name or path (must be non-empty). |
| `args` | (Required) | Argument array passed to `program`; use `[]` when no arguments are needed. |
| `mode` | `"background"` | Execution mode: `"background"`, `"interactive"`, or `"auto"`:<br>• `"background"`: runs in the background inside the UI and captures output<br>• `"interactive"`: suspends ClashTui and hands the terminal screen and keyboard to the command<br>• `"auto"`: runs non-interactively in the background first; suspends the UI and re-runs once only if the child exits with code `77` and `stdin` is a terminal (`status_core` and `copy` must use `"background"` and forbid `"interactive"` or `"auto"`) |
| `output` | `"error_only"` | Applies when finishing in the background (`"mode": "background"`, or `"auto"` completing in phase 1; `"mode": "interactive"` forbids explicit `"show"` / `"raw_stdout"`):<br>• `"error_only"`: silent on exit `0`; shows escaped diagnostic output in the UI (or CLI `stderr`) on failure or non-zero exit<br>• `"show"`: always shows escaped command output on success or failure (displays exit status if output is empty; prints to `stdout` in CLI mode)<br>• `"silent"`: suppresses captured output body and reports only exit status on failure<br>• `"raw_stdout"`: on exit `0`, writes `stdout` bytes **unescaped** directly to the host terminal (for terminal control sequences—currently **OSC 52** clipboard writes in `copy`—without rendering as UI text) while displaying non-empty `stderr` diagnostics separately; fails without writing anything to the terminal on non-zero exit or if `stdout` exceeds `2 MiB` |
| `keep_children_on_success` | `false` | By default, all child processes spawned by a command are terminated as soon as it exits. When `true`, background processes spawned by the command are allowed to survive **only if the command exits with `0`** (used for GUI editor windows or background clipboard owners like `wl-copy` / `xclip` on Linux). Failed, timed-out, or canceled commands still clean up all managed child processes. |
| `timeout_secs` | `null` | Maximum runtime in seconds (positive integer, cannot be `0`; independent of `timeout` in `config.yaml`). Omit or set `null` for no timeout; applies in both interactive and background modes (including `stdin` write time). Defaults have `5` on `copy` and `status_core`, and no timeout on file openers. |

> [!NOTE]
> When a `keep_children_on_success: true` command succeeds, ClashTui closes output pipes once the main process finishes without waiting for surviving background children to exit; surviving children should detach from the original stdio descriptors and manage their own lifetime (exiting ClashTui will not close them either). This flag neither exempts `timeout_secs` nor preserves an unfinished main command. Automatic child cleanup covers only the managed Unix process group or Windows Job (processes that have already detached themselves are outside its scope, and UAC-elevated children on Windows rely on bundled script cooperation to join the managed Job).

---

## Path Syntax and Special Characters

ClashTui **spawns the target executable directly without passing command strings through a shell**:
- **No shell syntax expansion**: `~`, environment variables (`$HOME`, `%USERPROFILE%`), wildcards (`*`), quotes, and `$(...)` are never expanded; they are passed literally as plain text arguments.
- **Specify an interpreter for scripts**: to run `.sh` or `.ps1` files, set `program` to `/bin/sh` or `powershell.exe` (or on Linux / macOS, add a `#!/bin/sh` shebang and `chmod +x`).
- **`program` resolution**:
  - Bare binary name (e.g. `"sudo"`, `"nvim"`): looked up via system `PATH`.
  - Relative path containing a slash (e.g. `"./my.sh"`, `"systemd/service.sh"`): resolved relative to `root`.
  - Absolute path: used directly.
  - Note: plain relative paths inside `args` are **not** automatically prefixed with `root`; explicitly write `"${root}/..."` or `"${config_root}/..."` when passing script or config paths.
- **Windows path format**: both `/` and `\` are accepted, but incomplete paths such as drive-relative `C:foo` or root-relative `\foo` are rejected (use full paths with a drive letter like `C:/foo` or `C:\foo`).

---

## 9 Built-in Variables (`${...}`)

Every string in `cmd.program` and `cmd.args` supports these 9 built-in variables:

| Variable | Expanded Value |
| --- | --- |
| `${root}` | Full absolute path to the script root directory (`root`) |
| `${config_root}` | Full absolute path to ClashTui's config directory (`CONFIG_ROOT`) |
| `${core_type}` | Target core identifier: `mihomo` or `sing-box` |
| `${service_name}` | Target core service name configured in `config.yaml` |
| `${core_bin}` | Full absolute path to the target core executable (resolved via `PATH` when `config.yaml` specifies a binary name, or relative to `CONFIG_ROOT` when relative) |
| `${core_config_dir}` | Full absolute path to the target core's config directory |
| `${core_config_path}` | Full absolute path to the target core's main config file |
| `${proxy_port}` | Local proxy port of the running target core: prefers `mixed-port`, then `port` from `/configs`; if `sing-box` returns `0`, falls back to `listen_port` of the first valid `mixed` or `http` inbound in its core config file |
| `${path}` | Absolute path of the file or directory to open (**available only in `edit_file` and `open_dir`**; referencing it in other actions fails) |

Expansion rules:
- **Single-pass expansion**: expanded values are never re-parsed, even if they contain spaces, non-ASCII characters, quotes, or literal `${...}` substrings.
- **Escaping literal `${...}`**: double the leading dollar sign (e.g. `$${name}`) to pass literal `${name}` to the executable.
- **Validation timing**: unknown variable names outside the 9 above fail immediately on load, whereas empty/unavailable runtime values (such as an unconfigured path, or `${proxy_port}` when the core is offline) fail only when executing an action that references that variable—leaving actions that omit it unaffected (for example, disabling the Windows system proxy does not reference `${proxy_port}` and works while the core is stopped). Core API secrets are used only internally by ClashTui when querying ports and are never exposed to scripts.
- Inside shell scripts receiving `${path}` or other arguments, always quote positional parameters (`"$1"`) and never interpolate paths into `sh -c "..."` strings.

---

## I/O and Exit Code Contracts for Custom Scripts

### 1. Standard Actions and On-Demand Interactive (`mode: "auto"`)

- **Exit codes**: `0` indicates success (`exit 0` in shell scripts); non-zero indicates failure.
- **Exit code `77` (on-demand elevation protocol)**: under `"mode": "auto"`, phase 1 runs in background capture mode with `stdin` closed. Exiting with code `77` signals that interactive authentication is required: if ClashTui's `stdin` is a terminal, it suspends the TUI and re-runs the command once with inherited stdio and identical arguments; if `stdin` is not a terminal (e.g. piped input or headless automation without a TTY), it does not re-run and fails immediately with phase-1 diagnostics preserved.
- **Idempotency requirement**: `"mode": "auto"` scripts must not cause irreversible side effects before the privilege check that may exit `77`, or must remain idempotent across the phase-2 re-run.
- **`CLASHTUI_SCRIPT_DIR` environment variable and `lib/clashtui.sh`**: ClashTui injects `CLASHTUI_SCRIPT_DIR` (identical to `${root}`) into every script action. Custom Unix scripts can source the bundled POSIX shell library (`set -eu` compatible) to reuse elevation and named-option helpers:
  ```sh
  . "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"
  run_privileged systemctl reload "$service"
  ```
  Standalone helpers for custom scripts:
  - `CLASHTUI_AUTH_REQUIRED_EXIT_CODE=77`, `fail`, and `run_privileged`: executes directly when running as `root`; runs `sudo --` when `stdin` is a terminal; in the non-interactive phase, runs `LC_ALL=C sudo -n --` and exits `77` directly in the current shell on password/auth prompts (never touching `/dev/tty` and never allowing `|| fail` to swallow code `77`), while forwarding genuine errors back to `stderr` with their original exit code.
  - Named-option parsers `require_opt_value "$1" "$#" "${2-}"`, `require_opt_eq_value "$1" "$val"`, `parse_service_args`, `parse_open_args`, and `parse_copy_args` (`lib/clashtui.sh` also defines internal service-backend dispatchers `require_installed`, `print_status`, and `dispatch_service_op`, which require the caller script to define `query_status`, `check_environment`, and `*_service` callbacks as in `coresrvctrl/*/service.sh`).
- **Output size limits**: in background mode, `stdout` and `stderr` retain up to `64 KiB` each, marking overflow as truncated. With `"output": "raw_stdout"`, the `stdout` cap increases to `2 MiB` (for encoded clipboard sequences); exceeding `2 MiB` fails immediately without writing partial bytes to the terminal.

### 2. Clipboard Scripts (`copy`)

- **Input**: text to copy (up to `1 MiB`, UTF-8, preserving original line endings) is always piped in full via **`stdin`**, never passed as command-line arguments. The script inherits ClashTui's environment plus `CLASHTUI_SCRIPT_DIR`, with no extra copy-source or format metadata injected. `copy` must use `"mode": "background"` (`"auto"` and `"interactive"` are forbidden).
- **Output**: keep `stdout` empty when invoking local clipboard utilities; when emitting terminal control sequences (such as OSC 52), write the complete sequence to `stdout` paired with `"output": "raw_stdout"` so ClashTui forwards it unescaped to the terminal, and write error diagnostics to `stderr`.
- **Shell tip**: pipe `stdin` directly into the clipboard tool (e.g. `exec pbcopy`) rather than `text=$(cat)`—command substitution strips trailing newlines.

### 3. Service Status Scripts (`status_core`)

- **Configuration constraints**: `status_core` must use `"mode": "background"` (omitting `mode` uses this default), omit `label`, keep `"keep_children_on_success": false`, and ideally set `"timeout_secs": 5`.
- **No interactive prompts**: status probes run periodically in the background and must never trigger password prompts or UAC dialogs (if `sudo` is ever used, always pass `sudo -n` and fail immediately without passwordless access), nor detach processes from ClashTui's process management (actual core services started by the OS service manager are unaffected by script cleanup).
- **Strict stdout format**: on success, exit with code `0` and print **exactly one line of plain text** on `stdout` (UTF-8 without BOM, optionally terminated by `\n` or `\r\n`):
  - `active`: service is currently running (independent of whether autostart is enabled)
  - `inactive`: service is installed, but currently stopped or in a failed state
  - `missing`: service is confirmed not installed
- Any other text, extra blank lines, permission errors, missing tools, non-zero exit codes, timeouts, or output overflows map to `unknown`, logging `stderr` diagnostics to `CONFIG_ROOT/clashtui.log`.

---

## Debugging Scripts

Scripts do not print internal commands by default. To troubleshoot:
- Run the script manually with shell tracing in a terminal:
  ```sh
  /bin/sh -x ~/.config/clashtui/scripts/coresrvctrl/systemd/service.sh --operation restart --scope system --service-name clashtui_mihomo
  ```
- Wrap specific sections inside your script with `set -x` and `set +x`.
- To inspect trace output directly inside ClashTui, prepend `"-x"` **before** the script path in `"args"` in `scripts.json` (e.g. `["-x", "${root}/coresrvctrl/systemd/service.sh", ...]`). Shell trace lines go to `stderr` and will not corrupt the single-line `stdout` format of `status_core`.
