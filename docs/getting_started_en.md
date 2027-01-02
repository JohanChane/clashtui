# ClashTui User Guide

ClashTui is a terminal UI and CLI for managing **Mihomo** (Clash.Meta) and **sing-box** proxy cores: switch nodes, update subscriptions, inspect connections and logs, and control core services.

## Installation and First Run

Install ClashTui, proxy cores, bundled scripts, and templates with the release installer in [README — Installation](../README.md#installation), or deploy components manually via [Manual Installation](install_manually_en.md).

```sh
clashtui
```

The default core is `mihomo`. To use `sing-box` instead, open `7` (`CoreSrvCtl`) → `Switch Core` and restart `clashtui` first (profiles are isolated per core).

1. Press `2` (`File`), press `i` to import a profile, and press `Enter` to activate it.
2. Press `7` (`CoreSrvCtl`) to start the core service (on Windows, install the service via `nssm` in this menu first) and optionally enable autostart for **one** core.
3. Press `3` (`Proxies`) to test latency and select nodes.

### Config Directory and Requirements

- **Default config directory (`CONFIG_ROOT`)**: `${XDG_CONFIG_HOME:-~/.config}/clashtui` on Linux/macOS; `%APPDATA%\clashtui` on Windows.
- **Custom or portable config directory**: Pass `--config-dir <DIR>` (or `--config-dir=<DIR>`), set `CLASHTUI_CONFIG_DIR`, or create a `data/` directory beside the `clashtui` executable (portable mode).
- **Mandatory `scripts.json`**: A valid `scripts.json` defining `status_core` for both `mihomo` and `sing-box` is required before entering the TUI, running `clashtui service`, or applying an active profile via `clashtui profile select --name` / `clashtui profile update` (generated automatically by the installer).

## TUI Interface

### Tabs

| Key | Tab | Purpose & Common Keys |
|-----|-----|-----------------------|
| `1` | Status | Up/down traffic rates, memory usage, uptime, and basic core config |
| `2` | File | `h`/`l` switch `Profile` / `Template` panels; `i` import, `Enter` select (`Profile`) or generate (`Template`), `e` edit (`E` edit template providers), `u`/`U` update selected/all, `O` toggle proxy update, `n` traffic, `y s` copy URL, `y p` copy path |
| `3` | Proxies | `Enter` select node, `h`/`l` collapse/expand group, `t`/`a t` test selected/all latency, `s d`/`s n` sort, `f` group select, `F` fuzzy find |
| `4` | Connections | `/` filter, `f` fuzzy find, `p` pause/resume, `d d`/`a c` close single/all, `s ...` sort |
| `5` | Logs | Live core logs (`p` pause/resume; `c` clear buffer while keeping active filter; `t d`/`i`/`w`/`e` toggle level; logs emitted while paused or on other tabs are not replayed) |
| `6` | Settings | Toggle runtime core settings (mode, TUN, etc.) |
| `7` | CoreSrvCtl | Start, stop, restart, toggle autostart, run custom actions, or `Switch Core` |

### Global Shortcuts

Press `?` in any tab to view all shortcuts for the current context.

| Shortcut | Action |
|----------|--------|
| `1` ~ `7` | Jump to tab (tab bar always displays fixed `1`~`7` indices regardless of rebinding) |
| `Tab` / `Shift-Tab` | Next / previous tab (wraps around) |
| `q` or `Ctrl-c` | Quit (`Ctrl-c` cancels a running command or closes an open popup/help/chord first) |
| `Ctrl-z` | Suspend to shell (Unix; resume with `fg`) |
| `?` | Open shortcut help |
| `Ctrl-g` then `c` | Open ClashTui core directory (`CONFIG_ROOT/{mihomo,sing-box}`) |
| `Ctrl-g` then `m` | Open active core `config_dir` (from `config.yaml`) |
| `Ctrl-g` then `f` | Start or restart the active core service |
| `Ctrl-g` then `t` | Close all active connections |

### Custom Key Bindings (`keymap.yaml`)

Override only the keys you want to change in `CONFIG_ROOT/keymap.yaml` (missing, empty, or `{}` uses built-in defaults; see [`default_keymap.yaml`](../contrib/default_configs/default_keymap.yaml) for the full action list). Restart `clashtui` after editing.

```yaml
app:
  - on: ["<C-g>", "r"]
    action: RestartCoreService
    desc: Restart core
  - on: ["<C-g>", "f"]
    action: null
  - on: "<F1>"
    action: Help

logs:
  - on: "j"
    action: null
  - on: ["j", "j"]
    action: MoveDown
  - on: "x"
    action: Clear
    desc: Clear logs

file:
  profile:
    - on: "e"
      action: Edit
```

- **Scopes**: `app` (global), `connections`, `proxies`, `srvctl`, `settings`, `logs`, and nested `file.profile` / `file.template`. You can also nest page sections under top-level `mihomo:` or `sing-box:` (the active core's section replaces the common section before merging with defaults). Only this list format is supported.
- **Key syntax (`on`)**: A single key string (`"j"`, `"G"`, `"?"`, `"<Enter>"`, `"<Up>"`, `"<F1>"`) or a two-key chord list (`["g", "e"]`, `["<C-g>", "c"]` — never `"gg"`). Prefixes `C-`, `A-`, `S-`, `D-` denote Ctrl, Alt, Shift, and Super. Write ordinary characters bare; use `<...>` only for named keys or modifier combinations (`<S>` is invalid, standalone Shift cannot be bound, and `"G"` equals `"<S-g>"`).
- **Actions (`action` & `desc`)**: Plain action names only (no shell commands or parameters). `action: null` unbinds a sequence; identical full sequences replace defaults, while adding a new key does not remove the original key. Optional `desc` overrides the label in `?` Help and **Which?**.
- **Global (`app`) actions**: `OpenClashtuiCoreDir`, `OpenCoreConfigDir`, `RestartCoreService`, `CloseAllConnections`, `Quit`, `Suspend`, `Help`, `TabNext`, `TabPrev`, `TabStatus`, `TabFile`, `TabProxies`, `TabConnections`, `TabLogs`, `TabSettings`, `TabCoreSrvCtl`.
- **Chords, Which?, and Help**:
  - Pressing a chord's first key opens the bottom **Which?** panel (combining `app` and page candidates when prefixes overlap, e.g. `gp` and `gg`). `Esc` or an unmatched key cancels and consumes that input (plain `<Esc>` cannot be a chord's second key; while pending, `q`, `?`, and `Tab` belong to the chord). Input and confirmation popups take priority.
  - `?` Help is modal: scroll long lists with `↑`/`↓` or `j`/`k`, `PageUp`/`PageDown`, `Home`/`End`; any other key or `Esc` closes it. Narrow or short terminals switch to one column and show hidden candidate counts.
- **Conflicts and key matching**:
  - Startup rejects duplicate sequences and single-key vs chord-prefix overlaps (such as `d` and `dd`) within a scope or between `app` and any page, naming both scopes, keys, and actions. Separate pages may reuse keys, and chords may share a prefix (`gg` and `ge`).
  - Keys match the terminal's reported character and modifiers without layout translation: write shifted printable symbols directly as the resulting character (`"!"` or `"?"` — `<S-1>` and `<S-?>` are rejected; `"<S-g>"` equals `"G"`, while `<S-Space>`, `<S-Tab>`, and `<C-S-*>` remain distinct). Traditional terminals may conflate `Ctrl-i`/`Tab` or `Ctrl-m`/`Enter` (Unix terminals supporting the Kitty keyboard protocol disambiguate them automatically). Design details: [Keymap Design](feature_design/keymap_en.md).

### Custom Themes (`theme.yaml`)

Copy any preset from [`contrib/themes/`](../contrib/themes/) (`default.yaml`, `ansi.yaml`, `classic.yaml`, `dracula.yaml`, `gruvbox_dark.yaml`, `catppuccin_latte.yaml`) to `CONFIG_ROOT/theme.yaml`, or override only specific tokens among the 9 flat semantic styles (`text`, `muted`, `accent`, `border`, `selection`, `ok`, `warn`, `error`, `info`; omitted tokens inherit built-in defaults). Restart `clashtui` after editing.

## CLI Mode

Run subcommands non-interactively for scripts or `cron` jobs (`clashtui --help` for all flags, including `--generate-shell-completion`):

```sh
# Profiles
clashtui profile select                              # Show active profile
clashtui profile list [--name-only] [--type file|url|template]
clashtui profile select --name "my-sub"              # Switch active profile
clashtui profile update --name "my-sub"              # Update a specific profile
clashtui profile update --all [--with-proxy] [--type url]
clashtui profile update --all --without-proxyprovider # Inline proxy-providers (Mihomo only, without modifying DB)

# Proxy mode (Mihomo or custom sing-box clash_mode)
clashtui mode                                        # Show current mode
clashtui mode rule                                   # Set mode (e.g. rule / global / direct)

# Core service
clashtui service status
clashtui service start
clashtui service stop
clashtui service restart                             # Hard restart via scripts.json restart_core
clashtui service restart --soft                      # Soft restart via Mihomo POST /restart API
clashtui service reload                              # Reload active service config
```

## Upgrade and Maintenance

### Upgrading

```sh
# Linux / macOS: upgrade ClashTui and installed cores (omit `sudo -v` for user installs)
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --upgrade -y

# Upgrade ClashTui only, keeping existing core binaries
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --upgrade --no-core-upgrade -y

# Upgrade to the latest release including pre-releases
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --upgrade --prerelease -y
```

On Windows, exit `clashtui` before upgrading if a newer `clashtui` release will be installed (skipped automatically when `clashtui -V` already matches the target release):

```powershell
# Windows: upgrade ClashTui and installed cores (add -InstallDir 'D:\Tools\ClashTui' for custom directories)
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -Upgrade -y"

# Upgrade ClashTui only, keeping existing core binaries
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -Upgrade -NoCoreUpgrade -y"

# Upgrade to the latest release including pre-releases
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -Upgrade -Prerelease -y"
```

- **Auto-detection**: When `--is-user` or `--core` / `-Core` is omitted, the installer reuses an unambiguous Unix system/user installation (pass `--is-user` if both exist) or the default Windows `%LOCALAPPDATA%\ClashTui` directory (pass `-InstallDir` for custom directories; preflight aborts if `config.yaml` points elsewhere), and upgrades only the cores already installed there.
- **Release versions**: `clashtui` and `contrib.tar.gz` always use the same release tag (`--version <tag>` / `-Version <tag>` pins a tag and cannot be combined with `--prerelease` / `-Prerelease`). Upgraded cores always fetch their latest stable upstream releases.
- **Running services**: On Linux and macOS, run `clashtui service restart` after upgrading cores to load the new binary. On Windows, active core services (`clashtui_mihomo` / `clashtui_singbox`) stay running during downloads and restart automatically when their core binary or `rules-dat` is updated.

### Config Preservation and Reset

Reinstalling or upgrading updates bundled `scripts/*` (and Unix service units) while preserving existing `config.yaml`, `scripts.json`, active core configs, `core_override_config.*`, `template_proxy_providers.yaml`, and `templates/*`.

Pass `--reset-config` (`-ResetConfig` on Windows; run standalone to restore defaults without re-downloading binaries, or combine with `--upgrade` / `-Upgrade`) to reset `config.yaml`, `scripts.json`, active core configs, and `core_override_config.*` to installer defaults:

```sh
# Linux / macOS (omit `sudo -v` for user installs)
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --reset-config -y
```

```powershell
# Windows (add -InstallDir 'D:\Tools\ClashTui' for custom directories)
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -ResetConfig -y"
```

Modified bundled scripts and reset configs are backed up as `<filename>.bak.N` when their contents differ. `profiles/`, `templates/`, `template_proxy_providers.yaml`, `clashtui.db`, `keymap.yaml`, and `theme.yaml` are never overwritten.

### Uninstalling

Stops and removes selected core services and binaries while preserving configs, backups, logs, and Unix system accounts (on Windows, run PowerShell as Administrator if core services are registered):

```sh
# Linux / macOS (omit `sudo -v` for user installs; pass --is-user if both system and user installs exist)
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) -u -y
```

```powershell
# Windows (add -InstallDir for custom directories)
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -u -y"
```

### Local Checkout and Advanced Options

From a local checkout, run `bash installs/install [OPTIONS]` or `.\installs\install.ps1 [OPTIONS]` with the same flags (`--help` / `-Help` for full usage):

- **Local `contrib` and binary**: Downloads `contrib.tar.gz` and `clashtui` from the matching release tag by default; pass `--contrib-dir <PATH>` / `-ContribDir <PATH>` (must contain `scripts/`, `default_configs/`, and `templates/`) to use local `contrib` resources, and `--clashtui-bin <PATH>` / `-ClashtuiBin <PATH>` to install a locally built `clashtui` binary directly.
- **Service controller and repository**: `--service-controller auto-detect|systemd|openrc|launchd` on Unix (OpenRC user services write to `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d` without `sudo`); `--repo <owner/repo>` / `-Repo <owner/repo>` changes the ClashTui download repository.

## Profile Types

Raw profile files live under `CONFIG_ROOT/<core>/profiles/` and remain untouched by overrides; `core_override_config.*` is deep-merged only when activating/updating a profile and writing `<install_dir>/<core>/config/config.*`.

1. **File**: Points to a local YAML (Mihomo) or JSON (sing-box) config file.
2. **URL**: Tracks a remote subscription URL and downloads referenced `proxy-providers` resources on update.
3. **Template**: Combines a skeleton template (`mihomo/templates/` built-ins: `generic_tpl.yaml`, `generic_tpl_with_filter.yaml`, `generic_tpl_with_all.yaml`, `generic_tpl_with_ruleset.yaml`; `sing-box/templates/` 1.12+ built-ins: `v1.12-tun_common_tpl.json`, `v1.12-tun_bypass_tpl.json`) with subscription URLs defined in `template_proxy_providers.yaml`, expanding placeholders like `${PPG.group_name}` into concrete proxy groups and outbounds.

## Configuration Reference

### Directory Layout (`CONFIG_ROOT`)

```text
~/.config/clashtui/                 # %APPDATA%\clashtui on Windows
├── clashtui.db                     # Active core, profile list, and current selection
├── clashtui.log                    # Application log
├── config.yaml                     # Core paths, service names, and HTTP timeout
├── scripts.json                    # Required: service, clipboard, editor, and opener actions
├── scripts/                        # Bundled helper scripts
├── keymap.yaml                     # Optional key binding overrides
├── theme.yaml                      # Optional theme overrides
├── mihomo/
│   ├── core_override_config.yaml
│   ├── profiles/
│   ├── templates/
│   └── template_proxy_providers.yaml
└── sing-box/
    ├── core_override_config.json
    ├── profiles/
    ├── templates/
    ├── proxy-providers/            # Cached subscription nodes for templates (created on demand)
    └── template_proxy_providers.yaml
```

### `config.yaml`

```yaml
mihomo:
  core:
    config_dir: /opt/clashtui/mihomo/config
    bin_path: /opt/clashtui/mihomo/mihomo
    config_path: /opt/clashtui/mihomo/config/config.yaml
  core_service:
    service_name: clashtui_mihomo
sing-box:
  core:
    config_dir: /opt/clashtui/sing-box/config
    bin_path: /opt/clashtui/sing-box/sing-box
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

### `core_override_config.yaml` & `core_override_config.json`

Both cores merge overrides recursively into the active profile: **mappings/objects** merge recursively (override keys win, profile-only keys stay), **sequences/arrays** are replaced as a whole, and **scalars** override directly.

- **Mihomo (`mihomo/core_override_config.yaml`)**: e.g. `mixed-port: 7890`, `allow-lan: false`, `mode: Rule`, `log-level: info`.
- **sing-box (`sing-box/core_override_config.json`)**: overrides `experimental.clash_api`, `inbounds`, `log`, etc. Because `sing-box` has no global `allow-lan` toggle (`Allow LAN` is hidden in `Settings`), expose LAN access by setting `"listen": "0.0.0.0"` (or `"::"`) on the inbound and pressing `Enter` on the active profile in `File` (`2`).

### Terminal Editor and Directory Opener (`scripts.json`)

File editing (`e` / `E` in `File`) and directory shortcuts (`<C-g> c` / `<C-g> m`) invoke `edit_file` and `open_dir` in `CONFIG_ROOT/scripts.json` (defaulting to the desktop opener). For headless SSH or terminal tools like `nvim` and `yazi` (must be in `PATH` or given as absolute paths), set `"mode": "interactive"` and restart `clashtui`:

```json
{
  "id": "edit_file",
  "cmd": { "program": "nvim", "args": ["${path}"], "mode": "interactive" }
},
{
  "id": "open_dir",
  "cmd": { "program": "yazi", "args": ["${path}"], "mode": "interactive" }
}
```

See [File Actions](script/files_clipboard_en.md#editing-files-and-opening-directories), [Service Scripts](script/service_en.md), and [Script Reference](script/reference_en.md) for full details.

## Permissions and Logging

- **Unix group permissions**: System installations on Linux/macOS manage core `config_dir` access via Unix group permissions; if writing `config_path` or provider files hits `PermissionDenied`, ClashTui prompts on demand to repair group permissions on the affected paths (or advises re-logging in if group membership has not taken effect yet).
- **Logging**: Written to `CONFIG_ROOT/clashtui.log`. Pass `-v` (info) or `-vv` (debug) to increase verbosity.

## FAQ

- **Core cannot download rule/GeoIP files after starting in system mode?**
  System mode enables TUN by default, which can intercept initial rule downloads before routing is ready. Switch temporarily to Direct (`clashtui mode direct`), wait for downloads to finish, then switch back (`clashtui mode rule`).
- **TUI shows no data after startup?**
  Ensure the configured core service is running in `CoreSrvCtl` (`7`).
- **"core mismatch" popup?**
  The running core daemon differs from `core_type` in `clashtui.db`. Open `CoreSrvCtl` (`7`), choose `Switch Core` (which stops the current core and exits), and launch `clashtui` again.
