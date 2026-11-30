# File Structure and Config Design

## Feature Classification

- **Core API features**: Status, Proxies, Connections, and Settings tabs.
- **Non-API-centric features** (may still call the API): Files tab (Profile panel, Template panel) and CoreSrvCtl tab.

## Directory Layout

ClashTui config directory (e.g. `~/.config/clashtui`):

```
.
├── clashtui.db                     # Persistent state
├── clashtui.log                    # Application log
├── config.yaml                     # Main ClashTui config
├── scripts.json                    # External script actions (see script_en.md)
├── scripts                         # Bundled service, clipboard, and file scripts
├── mihomo
│   ├── core_override_config.yaml   # Top-level keys override Profile top-level keys when generating config_path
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

See [script_en.md](script_en.md) for the script architecture. Core installation directory (e.g. `/opt/clashtui`):

```
.
├── bin
│   └── clashtui -> /home/johan/.local/bin/clashtui
├── mihomo
│   ├── clashtui_mihomo.service       # Mihomo systemd unit
│   ├── config                        # Core Config Dir
│   │   └── config.yaml               # Core Config Path
│   └── mihomo -> /usr/bin/mihomo
└── sing-box
    ├── clashtui_singbox.service
    ├── config                        # Core Config Dir
    │   └── config.json               # Core Config Path
    └── sing-box -> /usr/bin/sing-box
```

## Dual-Core Isolation in `clashtui.db` and `config.yaml`

Design principle: Mihomo and sing-box share neither state nor config, so each has its own section in both `clashtui.db` and `config.yaml` (see [profile_and_merge_en.md](profile_and_merge_en.md) for profile entry schemas).

Top-level `clashtui.db` layout:

```yaml
core_type: mihomo
mihomo:
  cur_profile:
  profiles:
singbox:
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
singbox:
  core:
    bin_path: /opt/clashtui/sing-box/sing-box
    config_dir: /opt/clashtui/sing-box/config
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

## Core File Permission Management (Linux / macOS)

ClashTui uses Unix group permissions (`src/perms.rs`) across Linux and macOS: users gain read/write access by belonging to the group that owns each Core config directory.

Startup check and repair:
1. Read the group of each Core config directory (e.g. `/opt/clashtui/mihomo/config`), recursively check group consistency and group write bits underneath, and verify the directory SGID bit (`g+s`).
2. Skip if writable and consistent. Otherwise, prompt in CLI mode before starting the TUI and run `sudo` repairs (`chmod g+s` / `chown :<group>` / `chmod g+w`) so the user sees what is modified.
