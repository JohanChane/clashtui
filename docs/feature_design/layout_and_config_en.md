# File Structure and Config Design

## Feature Classification

- Core API-related features:
    - Status, Proxies, Connections, and Settings tabs
- Non-API features (may also use API):
    - Files tab
        - Profile panel
        - Template panel
    - CoreSrvCtl tab

## ClashTui File Structure Design

ClashTui config file structure:

```
.
├── clashtui.db                     # Stores ClashTui's persistent data
├── clashtui.log                    # ClashTui logs
├── config.yaml                     # ClashTui configuration
├── mihomo
│   ├── core_override_config.yaml   # When generating the config_path file, this file's top-level keys override the Profile's top-level keys
│   ├── profiles                    # YAML files corresponding to Profiles (Mihomo config format is YAML)
│   ├── template_proxy_providers.yaml    # Stores pvd_name-url pairs needed for generating template type profiles
│   └── templates                   # Template storage directory
└── sing-box
    ├── proxy-providers             # Root directory for proxy-provider files
    ├── core_override_config.json
    ├── profiles                    # JSON files corresponding to Profiles (sing-box config format is JSON)
    ├── template_proxy_providers.yaml
    └── templates
```

ClashTui Core file structure design:

```
.
├── bin
│   └── clashtui -> /home/johan/.local/bin/clashtui
├── mihomo
│   ├── clashtui_mihomo.service       # Mihomo Core systemd unit file
│   ├── config                        # Core Config Dir
│   │   └── config.yaml               # Core Config Path
│   └── mihomo -> /usr/bin/mihomo
└── sing-box
    ├── clashtui_singbox.service
    ├── config                        # Core Config Dir
    │   └── config.json               # Core Config Path
    └── sing-box -> /usr/bin/sing-box
```

## Service scripts

The installer selects the platform backend and writes `scripts.json`: systemd or OpenRC on Linux, launchd on macOS, and PowerShell/NSSM on Windows. Rust executes configured actions through the shared process engine. Backend and scope are installer choices, not compile-time service controllers. See [script guide (中文)](../script/overview_zh.md).

## ClashTui clashtui.db Format Design

```yaml
core_type: mihomo
mihomo:
  cur_profile:
  profiles:
sing-box:
  cur_profile:
  profiles:
```

Design principle: Mihomo and sing-box cannot be used together, so they are placed in separate `mihomo` and `sing-box` sections.

## ClashTui Config Design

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

Design principle: Mihomo and sing-box cannot be used together, so they are placed in separate `mihomo` and `sing-box` sections.

## ClashTui Core File Management Design

ClashTui uses Unix group file permissions to manage Core files: the user only needs to join the group that owns each Core's files.

File permission detection and repair:
- On ClashTui startup, obtain the group name of the Core directory (e.g. `/opt/clashtui/mihomo`)
- Recursively check whether files under the Core directory have consistent group names
- If inconsistent, repair uniformly. Otherwise, do nothing.
- Also ensure the Core directory has the group sticky bit set.

This works on both Linux and macOS (`src/perms.rs`).

To let the user know what was modified, ClashTui switches to CLI mode and prompts the user for their password. After fixing file permissions, ClashTui restarts.
