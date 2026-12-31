# Scripts Quick Start

Clashtui delegates core service control, clipboard copying, file editing, and directory opening to `scripts.json` in your config directory. Edit this file to switch to your preferred tools or add custom menu actions.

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

Pressing `<C-g> c` in Clashtui opens the **active core's data directory** (`CONFIG_ROOT/<core>`, i.e. `CONFIG_ROOT/mihomo` or `CONFIG_ROOT/sing-box`); `CONFIG_ROOT` is its parent directory.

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
2. **Restart Clashtui**: the TUI loads and validates `scripts.json` once at startup. (CLI `clashtui service` and profile-applying commands `clashtui profile select --name` / `clashtui profile update` reload `scripts.json` on each invocation.)

Runtime and validation rules:
- Clashtui only reads `scripts.json` and script files; it never generates or overwrites your edits at runtime.
- `scripts.json` (including `status_core` actions covering both `mihomo` and `sing-box`) is **required** to start the TUI, run `clashtui service` (except `restart --soft`), or apply an active profile (`clashtui profile select --name`, or `clashtui profile update` targeting the active profile); missing or malformed files cause an immediate exit with an error. Only `clashtui mode`, `clashtui profile list`, argument-less `clashtui profile select` (printing the active profile name), and updating a non-active profile skip reading `scripts.json`.
- The UI runs at most one script action at a time. Non-interactive commands run in the background without freezing the UI; if you trigger an action while an automatic background status poll is running, Clashtui cancels the status poll and runs your action first.

## Installation, Reinstallation, and Manual Setup

### Using the Installer

The installer detects your OS service manager (`systemd` or `OpenRC` on Linux, `launchd` on macOS, `NSSM` on Windows), installs only the matching scripts, and generates `scripts.json`:
- Passing `--is-user` on Linux / macOS configures user-level services (`user`); omitting it configures system-level services (`system`).
- Re-running the installer or passing `--upgrade` preserves existing `scripts.json` and `config.yaml` by default, updating only bundled files under `scripts/` (backing up modified files as `.bak.N` first) while keeping your other custom files. Pass `--reset-config` (`-ResetConfig` on Windows) to reset configs to installer defaults.

### Manual Setup or Restoring Missing Files

If you deploy binaries manually without the installer, copy the required files from `contrib/scripts/` in the source repository in two steps:

1. **Copy script files into matching subdirectories under `CONFIG_ROOT/scripts/`**:
   - Shared library (Linux / macOS): copy `contrib/scripts/lib/clashtui.sh` to `CONFIG_ROOT/scripts/lib/`
   - Service scripts: copy your platform's directory from `contrib/scripts/coresrvctrl/` (for example, `systemd/service.sh`; on Windows, copy `windows/service.ps1` and `windows/sysproxy.ps1`)
   - Clipboard script: copy `contrib/scripts/clipboard/copy.sh` (Unix) or `copy.ps1` (Windows) to `CONFIG_ROOT/scripts/clipboard/`
   - File opener script: copy `contrib/scripts/files/open.sh` (Unix) or `open.ps1` (Windows) to `CONFIG_ROOT/scripts/files/`
   - Make entrypoint scripts executable on Linux / macOS: `chmod 755 CONFIG_ROOT/scripts/coresrvctrl/*/service.sh CONFIG_ROOT/scripts/clipboard/copy.sh CONFIG_ROOT/scripts/files/open.sh`
2. **Generate `CONFIG_ROOT/scripts.json`**:
   - **Windows**: copy `contrib/scripts/windows.json` directly to `CONFIG_ROOT/scripts.json`.
   - **Linux / macOS**: copy `contrib/scripts/unix.json` to `CONFIG_ROOT/scripts.json` and replace two template placeholders:
     - Replace every `${backend}` with your service manager (`systemd`, `openrc`, or `launchd`).
     - Replace every `"${scope}"` with `"system"` or `"user"`.
     - Note: `${backend}` and `${scope}` are install-time template placeholders unrecognized by Clashtui at runtime. Leave `${root}`, `${service_name}`, `${path}`, and other runtime variables untouched.
