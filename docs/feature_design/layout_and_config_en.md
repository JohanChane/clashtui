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
├── config.yaml                     # ClashTui configuration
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

Core installation directory (e.g. `/opt/clashtui`):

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

## Service Scripts

The installer selects the platform backend and scope and writes `scripts.json`: systemd or OpenRC on Linux, launchd on macOS, and PowerShell/NSSM on Windows. Backend and scope are installer choices rather than compile-time service controllers, and Rust runs actions through the shared process engine. See [script guide (中文)](../script/overview_zh.md).

## `clashtui.db` and `config.yaml` Design

Design principle: Mihomo and sing-box do not share state or config, so each has its own section in both `clashtui.db` and `config.yaml`.

`clashtui.db`:

```yaml
core_type: mihomo
mihomo:
  cur_profile:
  profiles:
sing-box:
  cur_profile:
  profiles:
```

`config.yaml`:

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

## Core File Permission Management

ClashTui manages Core files via Unix group permissions on Linux and macOS (`src/perms.rs`): users only need membership in the group owning each Core directory.

Startup check and repair:
1. Read the group of the Core directory (e.g. `/opt/clashtui/mihomo`), recursively check that all files underneath share that group, and verify the group sticky bit on the directory.
2. Do nothing if consistent. Otherwise, switch to CLI mode, prompt for a password so the user sees what changes, repair permissions uniformly, and restart ClashTui.
