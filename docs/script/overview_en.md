# Scripts Quick Start

ClashTui delegates core service control, clipboard copying, file editing, and directory opening to `scripts.json` in your config directory. Edit this file to switch to your preferred tools or add custom menu actions.

## Guide Navigation

- **Manage core services or add custom menu commands**: see [Core Services and Custom Menu](service_en.md)
- **Edit configs with `nvim` or VS Code, open directories with `yazi`, or configure local/SSH clipboard**: see [Editing Files, Opening Directories, and Clipboard](files_clipboard_en.md)
- **Look up schema fields, built-in variables, or custom script contracts**: see [Configuration Fields and Custom Script Reference](reference_en.md)

## When to Edit `scripts.json`

Official installers (`install` or `install.ps1`) configure `scripts.json` and bundled scripts out of the box—**no manual edits are required**.

Edit `scripts.json` only when you want to:
- Use `nvim` / `vim` to edit configs and `yazi` to open directories on a headless SSH server
- Switch the default editor to a specific desktop app (such as VS Code)
- Pin a specific clipboard tool (for example, `osc52` or `wl-copy`)
- Add your own shortcut commands to the `CoreSrvCtl` (`7`) menu

## File Locations

Default config root (`CONFIG_ROOT`) locations:
- **Linux / macOS**: `~/.config/clashtui` by default (overridable via `--config-dir`, `CLASHTUI_CONFIG_DIR`, or a portable `data/` directory beside the executable)
- **Windows**: `%APPDATA%\clashtui` by default

Pressing `<C-g> c` in ClashTui opens the **active core's data directory** (`CONFIG_ROOT/<core>`, i.e. `CONFIG_ROOT/mihomo` or `CONFIG_ROOT/sing-box`); `CONFIG_ROOT` is its parent directory.

Script-related directory layout:

```text
CONFIG_ROOT/
├── config.yaml                 # Main config (stores service_name and core paths only; no script settings)
├── scripts.json                # Action definitions (the main file you edit)
└── scripts/                    # Bundled scripts
    ├── lib/                    # Shared shell library (Linux / macOS)
    │   └── clashtui.sh
    ├── coresrvctrl/            # Core service scripts (one backend installed per OS)
    │   ├── systemd/service.sh
    │   ├── openrc/service.sh
    │   ├── launchd/service.sh
    │   └── windows/
    │       ├── service.ps1
    │       └── sysproxy.ps1
    ├── clipboard/              # Clipboard scripts
    │   ├── copy.sh             # Linux / macOS
    │   └── copy.ps1            # Windows
    └── files/                  # Default file/directory opener scripts
        ├── open.sh             # Linux / macOS
        └── open.ps1            # Windows
```

## Applying Changes

1. Edit and save `CONFIG_ROOT/scripts.json`.
2. **Restart ClashTui**: the TUI loads and validates `scripts.json` once at startup. CLI `clashtui service` and profile-applying commands (`clashtui profile select --name` / `clashtui profile update`) reload `scripts.json` on each invocation.

Runtime and validation rules:
- ClashTui only reads `scripts.json` and script files; it never generates or overwrites your edits at runtime.
- `scripts.json` (with `status_core` covering both `mihomo` and `sing-box`) is **required** to start the TUI, run `clashtui service` (except `restart --soft`), or apply an active profile (`clashtui profile select --name` and `clashtui profile update` targeting the active profile); missing or invalid files exit immediately with an error. `clashtui mode`, `clashtui profile list`, bare `clashtui profile select`, and updates to non-active profiles skip loading `scripts.json`.
- The UI runs at most one script action at a time. Non-interactive commands run in the background without freezing the UI; triggering an action preempts any in-flight background status poll.

## Installation and Manual Setup

- **Installer & upgrades**: `install` / `install.ps1` detects your OS service manager (`systemd`, `openrc`, `launchd`, or `nssm`), installs the matching scripts, and generates `scripts.json` (`--is-user` on Unix sets `"user"` scope; default is `"system"`). Upgrades update bundled `scripts/*` (backing up modified files as `.bak.N`) while preserving `scripts.json` unless `--reset-config` / `-ResetConfig` is passed; see [Config Preservation and Reset](../getting_started_en.md#config-preservation-and-reset).
- **Manual setup**: Copy your platform's files from `contrib/scripts/` into `CONFIG_ROOT/scripts/` (`lib/clashtui.sh`, `coresrvctrl/<backend>/service.sh`, `clipboard/copy.sh`, `files/open.sh` with `chmod 755` on entrypoint `.sh` files on Unix; `coresrvctrl/windows/{service,sysproxy}.ps1`, `clipboard/copy.ps1`, `files/open.ps1` on Windows). Then copy `contrib/scripts/windows.json` to `CONFIG_ROOT/scripts.json` on Windows, or copy `contrib/scripts/unix.json` on Unix and replace install-time placeholders `${backend}` (`systemd` / `openrc` / `launchd`) and `"${scope}"` (`"system"` / `"user"`), leaving runtime variables (`${root}`, `${service_name}`, `${path}`, etc.) untouched; see [Manual Installation](../install_manually_en.md#3-populate-configclashtui-and-initial-core-configs).
