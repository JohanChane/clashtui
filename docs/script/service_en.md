# Core Services and Custom Menu

Related guides: [Quick Start](overview_en.md) · [Editing Files and Clipboard](files_clipboard_en.md) · [Configuration Fields and Script Reference](reference_en.md)

Press `7` to open `CoreSrvCtl`. Its service action menu comes from `CONFIG_ROOT/scripts.json`, which also backs the global core-restart shortcut, automatic reloads on profile switch, and `clashtui service` CLI subcommands.

## How the Menu Is Built

Each entry in the `actions` array of `scripts.json` follows these visibility rules in `CoreSrvCtl`:

- **Has `label`**: shown in the menu in file order.
- **Omits `label` (or sets it to `null`)**: hidden from the menu, but still callable via shortcuts, CLI subcommands, or automatic background workflows (for example, default configs hide `restart_core`, `reload_core`, and `status_core`).
- **Reserved actions**: `status_core`, `copy`, `edit_file`, and `open_dir` are internal reserved actions; setting `label` on them is rejected, and they never appear in the menu.

## Built-in Service Actions

Clashtui recognizes the following built-in service actions by fixed `id` (removing an entry from `scripts.json` reports that feature as unsupported):

| Action `id` | Purpose and Contract |
| --- | --- |
| `start_core` | Start the core service. Succeeds if already running; fails if the service is not installed. |
| `stop_core` | Stop the core service. Succeeds if already stopped or confirmed not installed. |
| `restart_core` | Restart the core service (used by the global shortcut and `clashtui service restart`). Starts the service if stopped; fails if not installed. |
| `reload_core` | Reload configuration of a running service in place (invoked automatically for `sing-box` when switching or updating the active profile; Mihomo reloads directly via REST API). Skips and succeeds if the service is stopped; fails if not installed. |
| `status_core` | **Required**: probes service status in the background to drive home-page status detection and the `CoreSrvCtl` footer. Must cover both `mihomo` and `sing-box` (missing coverage fails startup); errors or timeouts display `unknown` and log diagnostics to `CONFIG_ROOT/clashtui.log`. |
| `enable_autostart_core` | Enable boot (or login) autostart. Changes only the autostart setting and **does not start the service immediately**; requires the service to be installed, and enabling when already enabled succeeds. |
| `disable_autostart_core` | Disable boot (or login) autostart. Changes only the autostart setting and **does not stop the service immediately**; requires the service to be installed, and disabling when already disabled succeeds. |

Default Windows configs include 4 additional menu actions:
- `install_core` / `uninstall_core`: install or uninstall the core Windows service
- `enable_system_proxy` / `disable_system_proxy`: enable or disable the current Windows user's system proxy

## Adding Custom Menu Commands

Append new entries to the `actions` array in `scripts.json` without modifying Clashtui itself. Pick a unique `id` (starting with a lowercase letter, containing only `a-z`, `0-9`, `_`, `-`), set a `label`, and restart Clashtui.

### Example: Add a "View Service Logs" Menu Item

```json
{
  "id": "view_core_journal",
  "label": "View Service Logs",
  "cmd": {
    "program": "journalctl",
    "args": ["-u", "${service_name}", "-n", "100", "--no-pager"],
    "mode": "interactive"
  }
}
```

### Limiting an Action to Specific Cores (`cores`)

Restrict a command to Mihomo or sing-box with the `"cores"` field:
- Mihomo only: `"cores": ["mihomo"]`
- sing-box only: `"cores": ["sing-box"]`
- Omit `"cores"`: shared by both cores.

To run different commands per core for the same action (such as `start_core`), define two entries with the same `id`, one with `"cores": ["mihomo"]` and one with `"cores": ["sing-box"]`. Core scopes for the same `id` must not overlap—you cannot omit `cores` on one entry (matching both cores) and add a second `["sing-box"]` entry to override it.

## Terminal Behavior and Privilege Elevation (`sudo` / UAC)

### Terminal Handover and Keystrokes

- **Default Linux / macOS service actions (`"mode": "auto"` + default `"output": "error_only"`)**: run silently in the background inside the TUI whenever possible—in `user` scope, when the target state is already met, under passwordless `sudoers` rules, or within an active `sudo` credential cache—without leaving the UI or showing output. Clashtui suspends the TUI only when interactive authentication (password or Touch ID) is actually required, prints `<core>: <id>` to identify the caller, and hands the terminal to `sudo`. On exit `0`, it returns straight to the TUI **without waiting for Enter**; on failure, it keeps the output visible and waits for Enter before returning.
- **Default Windows service and system-proxy actions (default `"mode": "background"` + `"output": "error_only"`)**: run in the background without leaving the TUI; elevation prompts appear in a separate system UAC dialog when needed, and failures show diagnostics in the UI.
- **Explicit interactive actions (`"mode": "interactive"`, such as log viewers or `nvim`)**: always hand over the terminal screen and wait for Enter after the command exits before returning to Clashtui (CLI mode does not wait for an extra Enter).
- Press **`Ctrl-C`** at any time while a command is running to cancel it.

### Linux / macOS `sudo` Rules

- **Elevate only when needed**: bundled scripts invoke `sudo` only for write operations (start, stop, autostart changes) on system-level services (`system`). User-level services (`user`) never call `sudo`, and running as `root` skips `sudo` as well.
- **No password prompts for status checks**: `status_core` never calls `sudo` under `systemd`, `OpenRC`, or `launchd`, so background polls never trigger unexpected password prompts.
- **Credential caching**: repeated password prompts depend entirely on your system's `sudo` policy. Credentials typically persist within the same terminal session, whereas per-process ticket policies (`tty_tickets` / `ppid`) may prompt on each script run. Clashtui never stores passwords, refreshes `sudo` tickets in the background, or modifies `sudoers`. If you configure passwordless `sudoers` rules, match the exact commands invoked by the scripts.

### Windows UAC Rules

- Installing a core service (one UAC prompt) automatically grants the current user start/stop permissions on that service, so everyday start, stop, restart, and profile-switch reloads (`reload_core`) require no further UAC prompts. (Services installed by older versions without this ACL fall back to UAC on first start/stop; re-run "Install Core Service" once to apply the permission in place.)
- Installing or uninstalling a service and toggling boot autostart still trigger a system UAC prompt; canceling or denying UAC fails the operation.
- Enabling or disabling the system proxy only updates the current user's settings and requires neither administrator privileges nor UAC.

## Platform-Specific Script Details

- **Linux (`systemd`)**: enabling/disabling autostart updates boot state only (without `--now`); user-level mode (`user`) does not run `loginctl enable-linger` automatically. `reload_core` on a running service runs `systemctl reload` (sending `SIGHUP`).
- **Linux (`OpenRC`)**: user-level mode (`user`) passes `--user` to all operations, requiring an OpenRC version with user-service support and `XDG_RUNTIME_DIR` set; autostart targets the `default` runlevel only. Reloading a running service executes `rc-service <service_name> reload`.
- **macOS (`launchd`)**: manual start and restart use `launchctl load -F` (allowing manual starts even when autostart is disabled without altering the autostart setting), stop and unload use `launchctl bootout`, and login/boot autostart uses `launchctl enable` / `disable`. Status checks read the domain and `plist` with current user permissions, recording a status error if unreadable. Reloading a running service sends `launchctl kill SIGHUP`.
- **Windows (`NSSM`)**: registers and supervises core services via NSSM, while querying status and executing start/stop/reload through the Windows Service Control Manager (SCM / `.NET ServiceController`; because Windows lacks `SIGHUP`, `reload_core` restarts running services via SCM). Newly installed services default to Manual startup; toggling autostart switches between Automatic and Manual. Bundled `.ps1` scripts are saved with UTF-8 BOM, while status output is BOM-free; if Windows Group Policy blocks PowerShell scripts, `-ExecutionPolicy Bypass` in default arguments cannot override Group Policy.
- **Windows system proxy**: updates `HKCU` proxy registry values for the current user and notifies the system to refresh. Enabling queries and fills in the running core's local proxy port (`${proxy_port}`); disabling works even when the core is offline.
