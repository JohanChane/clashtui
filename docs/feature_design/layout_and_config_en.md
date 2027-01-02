# File Structure and Config Design

## Feature Classification

The 7 top-level tabs fall into two categories:
- **Core API features**: `Status`, `Proxies`, `Connections`, `Logs`, and `Settings` tabs.
- **File and service features** (may still call the API): `File` tab (`Profile` panel, `Template` panel) and `CoreSrvCtl` tab.

## Directory Layout

ClashTui config directory (e.g. `~/.config/clashtui`):

```
.
├── clashtui.db                     # Persistent state
├── clashtui.log                    # Application log
├── config.yaml                     # Main ClashTui config
├── keymap.yaml                     # Optional: custom keybinding overrides
├── theme.yaml                      # Optional: custom theme palette
├── scripts.json                    # Required: external script actions (see script_en.md)
├── scripts                         # Bundled service, clipboard, and file scripts
│   ├── lib/clashtui.sh             # Shared Unix POSIX shell library
│   ├── coresrvctrl/                # Service scripts (systemd / openrc / launchd / windows)
│   ├── clipboard/                  # Clipboard scripts (copy.sh / copy.ps1)
│   └── files/                      # File/directory openers (open.sh / open.ps1)
├── mihomo
│   ├── core_override_config.yaml   # Recursively deep-merged over the selected Profile when generating config_path
│   ├── profiles                    # Raw YAML profile files
│   ├── template_proxy_providers.yaml # pvd_name-url pairs for generating template profiles
│   └── templates                   # Templates directory
└── sing-box
    ├── proxy-providers             # Root directory for cached proxy-provider files
    ├── core_override_config.json
    ├── profiles                    # Raw JSON profile files
    ├── template_proxy_providers.yaml
    └── templates
```

See [script_en.md](script_en.md) for the script architecture. Core installation directory (e.g. `/opt/clashtui`, with optional `/usr/local/bin/clashtui -> /opt/clashtui/bin/clashtui` symlink; systemd units live separately under `/usr/lib/systemd/system/` for system mode or `~/.config/systemd/user/` for user mode):

```
.
├── bin
│   └── clashtui
├── mihomo
│   ├── config                        # Core Config Dir
│   │   └── config.yaml               # Core Config Path
│   └── mihomo
└── sing-box
    ├── config                        # Core Config Dir
    │   └── config.json               # Core Config Path
    └── sing-box
```

## Dual-Core Isolation in `clashtui.db` and `config.yaml`

Design principle: Mihomo and sing-box share neither state nor config, so each has its own section in both `clashtui.db` and `config.yaml` (see [profile_and_merge_en.md](profile_and_merge_en.md) for profile entry schemas).

Top-level `clashtui.db` layout:

```yaml
core_type: mihomo
mihomo:
  cur_profile:
  profiles:
sing-box:
  cur_profile:
  profiles:
```

`config.yaml` layout:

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
    bin_path: /opt/clashtui/sing-box/sing-box
    config_dir: /opt/clashtui/sing-box/config
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

## Core File Permission Management (Linux / macOS)

ClashTui uses Unix group permissions (`src/perms.rs`) across Linux and macOS: users gain read/write access by belonging to the group that owns each Core config directory, while `atomic_write` preserves `g+rw` (`0664`) inside SGID (`g+s`) directories.

On-demand targeted repair (no startup directory scan):
1. When writing `config_path` or cached provider/rule files under `core.config_dir` fails with `PermissionDenied`, ClashTui inspects only the blocked target files and their ancestor directories up to `core.config_dir` (ignoring unrelated core runtime files such as `0600` `cache.db`).
2. If the current process does not belong to `core.config_dir`'s group, ClashTui fails immediately with a relogin hint instead of prompting for `sudo`. Otherwise, it repairs only the affected paths via batched `sudo` commands (`chmod g+s` / `chown :<group>` / `chmod g+rwX`) — prompting for confirmation in CLI mode or borrowing the terminal via `TerminalClient` in TUI mode — and retries the write once.
