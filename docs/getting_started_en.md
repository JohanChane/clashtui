# Clashtui User Guide

Clashtui is a terminal tool for managing Mihomo (Clash.Meta) and sing-box proxy cores. In a clean interface, you can switch nodes, update subscriptions, view connection status, and control service start/stop.

## Download & Install

Download the appropriate platform binary (e.g. `clashtui-linux-amd64`) from [GitHub Releases](https://github.com/JohanChane/clashtui/releases), extract it, and place it in your `PATH`:

```sh
chmod +x clashtui
sudo mv clashtui /usr/local/bin/
```

## Starting

```sh
clashtui
```

On first run, Clashtui initializes the config directory under `~/.config/clashtui` (`%APPDATA%\clashtui` on Windows). A valid `scripts.json` defining `status_core` for both `mihomo` and `sing-box` is required to start the TUI, run `clashtui service`, or apply an active profile via `clashtui profile select --name` / `clashtui profile update` (created automatically by `installs/install` and `installs/install.ps1`, or copied from `contrib/scripts/` for manual setups).

### Specifying a Config Directory

Use `--config-dir` (`--config-dir /my/config/path` or `--config-dir=/my/config/path`) or the `CLASHTUI_CONFIG_DIR` environment variable to specify a different directory:

```sh
clashtui --config-dir /my/config/path
```

If a `data/` subdirectory exists next to the executable, it will be used automatically (portable mode, suitable for USB drives).

## TUI Interface

After entering the TUI, a row of tabs appears at the top, with a hint bar at the bottom.

### Tabs

| Key | Tab | Description |
|-----|-----|-------------|
| `1` | Status | View core status: up/down rate, memory, uptime |
| `2` | Files | Manage subscriptions (Profiles) and templates |
| `3` | Proxies | Switch proxy nodes, view latency, manage proxy groups |
| `4` | Connections | View all current connections, close individual or all connections |
| `5` | Logs | View core logs in real time |
| `6` | Settings | Modify runtime settings of the currently running core |
| `7` | CoreSrvCtl | Control core services: start, stop, restart, autostart settings |

### Shortcuts

**Global (works on all pages):**

| Shortcut | Action |
|----------|--------|
| `1` ~ `7` | Jump to corresponding tab |
| `Tab` / `Shift-Tab` | Next / previous tab |
| `q` or `Ctrl-c` | Quit |
| `?` | Show shortcut help |
| `Ctrl-g` then `c` | Open ClashTui core directory (`~/.config/clashtui/{mihomo,sing-box}`) |
| `Ctrl-g` then `m` | Open core config directory (`config_dir` from `config.yaml`) |
| `Ctrl-g` then `f` | Start/restart core service |
| `Ctrl-g` then `t` | Close all connections |

> For page-specific shortcuts, press `?` in each tab.

In Logs, `p` pauses or resumes log capture. Idle WebSocket streams disconnect automatically while paused or when you switch to another tab, and missed messages are not replayed on resume. Pressing `c` clears the log buffer while keeping any active filter.

### Custom Key Bindings

Use the `on / action / desc` list format in `keymap.yaml` in your config directory. The default Linux path is `~/.config/clashtui/keymap.yaml`. Configure only the bindings you want to change; omitted pages and bindings keep their built-in defaults.

```yaml
logs:
  - on: "x"
    action: Clear
    desc: Clear logs
  - on: ["g", "e"]
    action: GoBottom
    desc: Go to the end
  - on: "<C-j>"
    action: MoveDown

file:
  profile:
    - on: "e"
      action: Edit
      desc: Edit profile
```

- `on`: a single key string or a list of two keys. A modified key counts as one key, as in `["<C-g>", "c"]`. Write `gg` as `["g", "g"]`, not `"gg"`.
- Key notation includes `"j"`, `"G"`, `"<Enter>"`, `"<Up>"`, and `"<F1>"`. Prefixes `C-`, `A-`, `S-`, and `D-` mean Ctrl, Alt, Shift, and Super. ASCII uppercase letters imply Shift; `"<S-g>"` and `"G"` are equivalent.
- Write ordinary characters directly. Angle brackets are for named keys or modifier combinations: `<S>` is invalid; use `S` or `<S-s>` for uppercase S. Pressing Shift alone cannot be bound.
- `action`: an action for that page. Use a plain name, such as `Edit` on a file page or `SortByDelay` on the proxies page; `action: null` unbinds a key. Optional `desc` appears in the `?` help panel; omit it to use the action's default description.
- An identical complete key sequence replaces its default binding. Adding a new key for an action does not automatically remove the original key.

Keyboard limitations:

- Bindings match the character and modifiers reported by the terminal. Shift is preserved on digits, punctuation, spaces, and non-ASCII letters. `<S-1>`, `1`, and `!` are separate bindings and do not override each other; clashtui does not translate keyboard layouts.
- Bind generated characters directly: Help uses `?`. With the native Windows input backend, a non-whitespace, non-control character reported with only Shift first matches its exact binding or chord prefix across the global and current page maps. Only if undefined does matching retry the same character without Shift. For example, `Char('?') + Shift` can match `?`; `Char('/') + Shift` can match `/`, never a guessed `?`. Explicit Shift bindings remain distinct and take priority. Ctrl/Alt/Super combinations, whitespace, and named keys do not use this fallback.
- An explicit `action: null` also blocks fallback for that exact key or chord. A disabled chord with no active binding for its first key blocks fallback at that first key; it does not open a Which panel. Unbinding still lets you reuse the key for an active chord or in another scope, and active exact bindings take priority. Within a pending chord, only that branch is searched: the second key matches exactly before trying character fallback, and an unmatched second key cancels the chord.
- macOS/Linux keep exact matching and request keyboard disambiguation from terminals supporting the Kitty protocol. `<S-Space>` and `<Space>` can be configured separately, but the terminal must report a distinction for them to trigger separately. Traditional terminals may also conflate Ctrl+i with Tab, Ctrl+m with Enter, and similar combinations.

Use `action: null` to unbind a default sequence. For example, replace the default single key `j` with the chord `jj`:

```yaml
logs:
  - on: "j"
    action: null
  - on: ["j", "j"]
    action: MoveDown
```

Supported scopes are `app`, `connections`, `proxies`, `srvctl`, `settings`, `logs`, `file.profile`, and `file.template`. The two file scopes use the nested YAML structure shown above. The `app` scope configures global shortcuts, including the default number keys, Tab, `q`, `?`, and `<C-g>` chords. Conflicts are checked both within each scope and between each page and `app`. Separate pages can reuse the same keys.

Duplicate sequences and single-key/chord prefix conflicts (such as `d` and `dd`) stop startup with an error. This also applies across global and page scopes: identical complete sequences, or a single key matching the other scope's chord prefix, are rejected. The error identifies both scopes, sequences, and actions. Rebind one sequence or remove it with `action: null`. Validation runs after defaults and user overrides are merged. Chords such as `gg` and `ge` can share a prefix. Restart after editing; keymaps are not reloaded live.

After the first key of a chord, a **Which?** panel appears near the bottom with sorted remaining keys and their descriptions, including custom `desc` values. The file page uses the focused profile or template scope. A matching second key executes the action and closes the panel. Esc or an unmatched key cancels and consumes that input, so plain `<Esc>` cannot be configured as a chord's second key. While a chord is pending, keys such as `q`, `?`, and Tab belong to that chord; cancel first to use their standalone actions. Narrow terminals use one column, and limited height shows a count of hidden choices.

The default global `<C-g>` shortcuts work on every page. Press Ctrl+g to show these second keys in the which panel:

| Second key | Action |
|---|---|
| `c` | Open ClashTui core dir (`~/.config/clashtui/{mihomo,sing-box}`) |
| `m` | Open core config dir (`config_dir` from `config.yaml`) |
| `f` | Start/restart the active core service |
| `t` | Close all connections on the active core |

File editing and directory actions use `scripts.json` actions `edit_file` and `open_dir`, defaulting to the system associated application. See [Custom File Editor and Directory Opener (`scripts.json`)](#custom-file-editor-and-directory-opener-scriptsjson) for terminal tools like `nvim` and `yazi`, or [file actions (中文)](script/files_clipboard_zh.md#编辑文件与打开目录) for the full guide. Global and page chords can share a first key: for example, `gp` in `app` and `gg` on a page both remain available. The Which panel combines their candidates, and the second key selects the action. An effective binding map is compiled for each page and file pane. Dispatch, Which, and help all use that map. Tab labels always show their positions (1, 2, 3, ...), even when tab shortcuts are rebound or unbound. Conflicting configurations are rejected at startup instead of silently shadowing a binding. A pending second key cannot start another chord. Esc or an unmatched key cancels both scopes and consumes that input. Input and confirmation popups retain priority.

Global chords also work from the help panel, using only global candidates in that context. When help exceeds the screen height, scroll with Up/Down or `j`/`k`, use PageUp/PageDown to move a page, or Home/End to reach the beginning or end. Esc or another non-scrolling key closes help. Narrow terminals use a single column.

Customize global shortcuts under `app` using the same merge and unbinding rules as page scopes. For example, move restart from `<C-g> f` to `<C-g> r` and add F1 for help:

```yaml
app:
  - on: ["<C-g>", "r"]
    action: RestartCoreService
    desc: Restart core
  - on: ["<C-g>", "f"]
    action: null
  - on: "<F1>"
    action: Help
```

Available actions: `OpenClashtuiCoreDir`, `OpenCoreConfigDir`, `RestartCoreService`, `CloseAllConnections`, `Quit`, `Help`, `TabNext`, `TabPrev`, and `TabStatus`, `TabFile`, `TabProxies`, `TabConnections`, `TabLogs`, `TabSettings`, and `TabCoreSrvCtl`. Use plain names; shell commands and action parameters are not supported. Help and which panels show the configured bindings and descriptions.

`TabNext` switches to the next page (default `<Tab>`); `TabPrev` switches to the previous page (default `<S-Tab>`). Both wrap around at the ends. You can rebind or unbind them in `app`.

Place the same page sections under top-level `mihomo:` or `sing-box:` for core-specific configuration. An active core's page section replaces the corresponding common section before merging with built-in defaults.

Only the list format above is supported. Legacy structured Key mappings, `common/submap`, top-level `files/profile` paths, and nested actions such as `action: { Action: Edit }` are no longer accepted. Use nested `file.profile` sections and plain action names such as `action: Edit`.

See [`default_keymap.yaml`](../contrib/default_configs/default_keymap.yaml) for a complete reference. Missing files, empty files, and `{}` use the defaults.

In File → Profile, press `u` (`Update`) to update the selected Profile, `U` (`UpdateAll`) to update all Profiles, `y s` (`CopySubscription`) to copy the selected Profile's subscription URL, or `y p` (`CopyPath`) to copy the selected Profile/Template path. See [clipboard (中文)](script/files_clipboard_zh.md#复制到剪贴板) for details.

## CLI Mode

You can operate without entering the TUI, suitable for scripting or automation.

### Managing Subscriptions (Profiles)

```sh
# View current profile
clashtui profile select

# List all profiles
clashtui profile list

# Show names only
clashtui profile list --name-only

# Filter by type: file / url / template
clashtui profile list --type url

# Switch to a specific profile
clashtui profile select --name "my-subscription"

# Update current profile
clashtui profile update --name "my-subscription"

# Update all profiles (including the current one)
clashtui profile update --all

# Update with proxy
clashtui profile update --all --with-proxy
```

With the above commands, you can use [cron](https://wiki.archlinux.org/title/Cron) to schedule periodic profile updates.

### Switching Mode

```sh
# View current mode
clashtui mode

# Set to Rule mode
clashtui mode rule

# Set to Global mode
clashtui mode global

# Set to Direct mode
clashtui mode direct
```

### Controlling Services

```sh
# Start service
clashtui service start

# Stop service
clashtui service stop

# Hard restart (via restart_core in scripts.json)
clashtui service restart

# Soft restart (reload via API without restarting the process)
clashtui service restart --soft

# Reload running service configuration
clashtui service reload

# Check active core service status
clashtui service status
```

### Upgrading Binaries

Use the installer upgrade flags to update ClashTui and proxy core binaries while preserving existing configs (pass `-InstallDir` for custom Windows install directories; add `--no-core-upgrade` / `-NoCoreUpgrade` to keep existing core binaries, or `--reset-config` / `-ResetConfig` to reset configs to defaults with `.bak.N` backups):

```sh
# Linux / macOS
bash installs/install --upgrade --yes
```

```powershell
# Windows (PowerShell)
.\installs\install.ps1 -Upgrade -NoPrompt
```

## Profile (Subscription) Types

Clashtui supports three subscription types:

### 1. File Profile

Directly select a local YAML (Mihomo) or JSON (sing-box) config file as a profile. The file is not modified; Clashtui only applies overrides on top of it.

### 2. URL Profile

Enter a proxy subscription link. Clashtui will automatically download and track updates. When updating, proxy-provider resources are also downloaded.

### 3. Template Profile

The most flexible approach. You write a template file defining the skeleton (DNS, route rules, inbounds, etc.), then manage proxy node groups via `template_proxy_providers.yaml`.

**How Templates Work:**

- Templates are placed in `mihomo/templates/` (built-in: `generic_tpl.yaml`, `generic_tpl_with_filter.yaml`) or `sing-box/templates/` (built-in 1.14+: `tun_common_tpl.json`, `tun_bypass_tpl.json`)
- Node groups are defined in `template_proxy_providers.yaml`
- Templates use variables like `${PPG.group_name}` to reference nodes
- Clashtui automatically expands variables into specific proxies, generating the final config file

A simple example: in the Files tab, create a Template-type Profile, select the corresponding template file and proxy-provider groups, and Clashtui will automatically synthesize a usable final configuration.

## Config File Reference

### config.yaml

Clashtui's main config, defining core paths and service names:

```yaml
mihomo:
  core:
    config_dir: /opt/clashtui/mihomo/config     # Core config directory
    bin_path: /opt/clashtui/mihomo/mihomo       # Core binary path
    config_path: /opt/clashtui/mihomo/config/config.yaml  # Final config file path
  core_service:
    service_name: clashtui_mihomo                # systemd service name
sing-box:
  core:
    bin_path: /opt/clashtui/sing-box/sing-box
    config_dir: /opt/clashtui/sing-box/config
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

### core_override_config.yaml

When switching Mihomo profiles, this file is **recursively deep-merged** into the subscription config (mappings merged recursively, sequences replaced as a whole, scalars overridden directly).

```yaml
mixed-port: 7890
allow-lan: false
mode: Rule
log-level: info
```

For example, no matter what port your subscription specifies, `mixed-port` will always be `7890`.

> This is Mihomo-specific. For sing-box, edit `sing-box/core_override_config.json`.

### core_override_config.json (sing-box)

sing-box uses deep merge. You only need to write the parts you want to override; other fields retain the original subscription values.

```json
{
  "experimental": {
    "clash_api": {
      "external_controller": "127.0.0.1:9090",
      "secret": ""
    }
  },
  "inbounds": [
    {
      "type": "mixed",
      "tag": "mixed-in",
      "listen": "127.0.0.1",
      "listen_port": 7890
    }
  ],
  "log": { "level": "info" }
}
```

Override rules:
- Objects: recursive merge (your fields override the subscription's; subscription-only fields are kept)
- Arrays: full replacement (what you write is exactly what you get)
- Numbers/Strings: direct override

> `sing-box` has no global `allow-lan` toggle (so `Allow LAN` is omitted from the `Settings` tab). To accept LAN proxy connections, change the inbound's `"listen": "127.0.0.1"` to `"0.0.0.0"` (or `"::"`) and press `Enter` on the active profile in the `File` tab to re-apply it.

### Custom File Editor and Directory Opener (`scripts.json`)

File editing (`e` / `E` in Files) and global directory shortcuts (`<C-g> c` / `<C-g> m`) run the `edit_file` and `open_dir` actions in `CONFIG_ROOT/scripts.json` (default: `~/.config/clashtui/scripts.json` on Linux/macOS, `%APPDATA%\clashtui\scripts.json` on Windows). By default, they open the system's associated desktop application.

To use terminal tools such as `nvim` and `yazi` instead (also works over SSH without a desktop session), replace the `edit_file` and `open_dir` entries inside `actions` while keeping `"root"` and the other actions unchanged:

```json
{
  "id": "edit_file",
  "cmd": {
    "program": "nvim",
    "args": [
      "${path}"
    ],
    "mode": "interactive"
  }
},
{
  "id": "open_dir",
  "cmd": {
    "program": "yazi",
    "args": [
      "${path}"
    ],
    "mode": "interactive"
  }
}
```

- Set `"mode": "interactive"` so Clashtui hands over the current terminal and returns to the TUI after `nvim` or `yazi` exits.
- Make sure `nvim` and `yazi` are in `PATH`, or specify absolute paths in `"program"`.
- Restart Clashtui after editing `scripts.json` (it is loaded once at startup).

For GUI tools, path quoting, and full action options, see [file actions (中文)](script/files_clipboard_zh.md#编辑文件与打开目录) and [script reference (中文)](script/reference_zh.md).

### Config Directory Full Structure

```
~/.config/clashtui/
├── clashtui.db                     # Database: saves profile list, current selection, etc.
├── clashtui.log                    # Log file
├── config.yaml                     # Main config
├── scripts.json                    # Required: service, clipboard, editor, and directory commands
├── scripts/                        # Bundled helper scripts
├── keymap.yaml                     # Custom key bindings (optional)
├── theme.yaml                      # Custom theme (optional)
├── mihomo/
│   ├── core_override_config.yaml   # Override config
│   ├── profiles/                   # Downloaded or expanded profile files
│   ├── templates/                  # Template files
│   └── template_proxy_providers.yaml  # Template proxy node groups
└── sing-box/
    ├── core_override_config.json
    ├── profiles/
    ├── templates/
    ├── proxy-providers/            # Cached subscription outbounds for templates (created on demand)
    └── template_proxy_providers.yaml
```

## Core Management

### Core service actions

CoreSrvCtl (press `7`) lists actions for the configured core from `CONFIG_ROOT/scripts.json` (start, stop, restart, autostart, and custom actions), plus `Switch Core` to stop the current core and switch `core_type` in `clashtui.db`. See [service scripts (中文)](script/service_zh.md). After switching cores, restart Clashtui to use the new core.

Clashtui automatically detects whether the currently running core type matches the configured one. If there's a mismatch, a popup will warn you and prevent displaying incorrect data.

### File Permissions (Linux)

Clashtui uses Linux group file permissions to manage access to core directories. On startup, it automatically checks file permissions under `config_dir` and will prompt you to confirm if repairs are needed.

## Logging

Logs are written to `<config_dir>/clashtui.log`. To increase log verbosity for troubleshooting:

```sh
clashtui -v     # More info
clashtui -vv    # Debug info
```

## FAQ

**In non-is-user mode, the core can't download rule files after starting?**
System installations enable TUN by default, which may prevent the core from downloading required startup files (like rule-set, geoip, etc.). A temporary workaround: switch mode to Direct (`clashtui mode direct`), wait for the core to download the needed files, then switch back to the original mode (`clashtui mode rule`).

**No data displayed after startup?**
Make sure the Mihomo or sing-box core has been started. Go to the CoreSrvCtl tab (press `7`) to start the service.

**Seeing "core mismatch" warning?**
This means the running core does not match the core Clashtui is configured to use. Open the CoreSrvCtl tab, switch to the core you want, and start Clashtui again after it exits.

**How do I add a subscription?**
Go to the Files tab (press `2`), press `?` to see shortcuts, and press `i` by default to import a new Profile by entering its name and subscription URL or local file path. Clashtui will automatically download and update.

**How do I create a sing-box template subscription?**
1. Place a JSON template file in `sing-box/templates/`
2. Define your node groups and URLs in `template_proxy_providers.yaml`
3. In the Files tab, create a Template type Profile and select the template you just wrote

**What is the profiles directory in the config directory for?**
It stores the raw content of your subscriptions. These files are not affected by override configs — overrides only take effect when switching subscriptions and writing to the core config directory.
