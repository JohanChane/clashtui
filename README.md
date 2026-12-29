# ClashTui

<p>
  <a href="https://github.com/JohanChane/clashtui/releases"><img src="https://img.shields.io/github/v/release/JohanChane/clashtui" alt="Release"></a>
  <a href="https://github.com/JohanChane/clashtui/releases"><img src="https://img.shields.io/github/v/release/JohanChane/clashtui?include_prereleases&label=pre-release" alt="Pre-release"></a>
  <a href="https://github.com/JohanChane/clashtui/blob/main/LICENSE"><img src="https://img.shields.io/github/license/JohanChane/clashtui" alt="License"></a>
  <a href="https://github.com/JohanChane/clashtui/actions/workflows/ci.yml"><img src="https://github.com/JohanChane/clashtui/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/JohanChane/clashtui/actions/workflows/release.yml"><img src="https://github.com/JohanChane/clashtui/actions/workflows/release.yml/badge.svg" alt="Release CI"></a>
</p>

https://github.com/user-attachments/assets/37a3467d-1d84-47a6-be61-2bb7b437ab5c

Language: [English](./README.md) | [中文](./README_ZH.md)

ClashTui is a terminal user interface (TUI) proxy management tool supporting both **Mihomo** (Clash.Meta) and **sing-box** proxy cores. Switch nodes, update subscriptions, manage connections, and control services — all from the terminal.

## Features

- **Dual Core Support** — Supports both Mihomo and sing-box cores
- **Multi-Platform Support**:
  - Linux
  - macOS
  - Windows
- **RESTful Dashboard** — Group/node switching with latency testing, real-time connection monitoring and closing, live core logs, traffic stats, and mode settings
- **Subscription & Service Management** — Import and update File, URL, and Template profiles with non-destructive `core_override_config` overrides; control cross-platform core services and customize actions via `scripts.json`
- **Template System** — Auto-generate config files using templates + proxy node groups, with variable expansion (recommended for sing-box to avoid configuration version issues)
- **CLI Mode** — Supports `profile`, `mode`, and `service` (`start` / `stop` / `restart` / `reload` / `status`) subcommands for scripting and automation
- **SSH Friendly** — Runs purely in the terminal with no desktop environment required, ideal for headless servers or routers over SSH (supports `nvim`, `yazi`, and OSC 52 clipboard via `scripts.json`)
- **Custom Key Bindings** — Customize shortcuts for each tab via `keymap.yaml`
- **Custom Themes** — User-definable via `theme.yaml`
- **which panel** — Convenient shortcut hints for user operations
- **Built-in Fuzzy Search** — Search proxies, profiles, templates, connections, and logs directly in the TUI without external tools

## Installation

### Requirements

Linux and macOS:
-   sudo

Windows:
-   nssm

### Shell installer (Linux/macOS)

The installer prompts by default. Defaults are a system installation with both cores, their templates, and mihomo rules data. The default `--service-controller auto-detect` detects systemd or OpenRC on Linux, launchd on macOS. `--no-prompt` (or `-y` / `--yes`) uses the same defaults without asking.

```sh
# Interactive installation from a local checkout
git clone https://github.com/JohanChane/clashtui.git
cd clashtui
bash installs/install

# Use a specific contrib directory
bash installs/install --contrib-dir /path/to/contrib

# Install for the current user without prompts
bash <(curl -fsSL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install) --is-user --no-prompt
```

Use `--core mihomo` or `--core sing-box` to select one core. `--templates no` skips templates; `--rules-dat no` skips mihomo rules data. User installations use `~/.local/clashtui` (creating `~/.local/bin/clashtui` if absent) and disable TUN. See `bash installs/install --help` for all options.

Scripts, default configs, and templates are selected in this order: `--contrib-dir PATH`, `contrib/` beside the installer or in its parent directory (only when using the default `latest` release without `--version <tag>` or `--prerelease`), then the release's `contrib.tar.gz`. `PATH` can be relative or absolute and must contain `scripts/`, `default_configs/`, and `templates/`. An explicit directory that is missing or incomplete causes an error without falling back. This option only selects resources; missing binaries and enabled rules data may still be downloaded.

The installer reuses existing installed binaries, then checks `PATH`, and downloads only missing binaries. Pass `--upgrade` (`-Upgrade` on Windows) to overwrite existing ClashTui and core binaries with newer releases; add `--no-core-upgrade` (`-NoCoreUpgrade` on Windows) to upgrade ClashTui while keeping existing core binaries. When `--is-user` or `--core` / `-Core` is omitted, `--upgrade`, `--reset-config`, and `--uninstall` automatically detect an unambiguous Unix system/user install (or the default Windows `%LOCALAPPDATA%\ClashTui` install; pass `-InstallDir` for custom Windows directories) and installed core selection. Downloaded `clashtui` and `contrib.tar.gz` use the same selected release: `--version <tag>` (`-Version <tag>`) pins a specific release tag, and `--prerelease` (`-Prerelease`) selects the latest release including pre-releases (mutually exclusive with `--version <tag>`). Both download the matching release's `contrib.tar.gz` unless `--contrib-dir` (`-ContribDir`) is given. Missing cores always use their latest stable releases. `--repo <owner/repo>` changes the ClashTui download repository.

Reinstalling or upgrading syncs built-in scripts (and Unix service units) while keeping existing `config.yaml`, `scripts.json`, core configs and overrides, `template_proxy_providers.yaml`, and templates untouched. Pass `--reset-config` (`-ResetConfig` on Windows) to reset `config.yaml`, `scripts.json`, core configs, and overrides to installer defaults; modified scripts or reset configs are saved as `<filename>.bak.N` (identical files are not backed up again). The installer does not start services or enable autostart.

Without prompts, privileged commands use `sudo -n` and fail if authorization is unavailable. For a system installation, run `sudo -v` beforehand or run as root. OpenRC user services are written to `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d` without sudo.

To uninstall without prompts, use `bash installs/install --uninstall --no-prompt` (pass `--is-user` if both system and user installations exist), or `-Uninstall -NoPrompt` on Windows (run PowerShell as Administrator if core services are registered). Uninstalling preserves configs, backups, logs, and system accounts.

### With root access (for TUN mode)

#### Linux

1. \[Optional\] Install mihomo and clashtui from your package repository:

```sh
sudo pacman -S mihomo sing-box clashtui  # ArchLinux
```

This step ensures mihomo, sing-box, and clashtui are available in your environment so the install script will skip downloading them. You can also download them manually and run `which mihomo sing-box clashtui` to verify they are correctly configured.

2. Run the install script:

```sh
bash <(curl -fsSL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install) --core all
```

Tip: The install script downloads resources from GitHub. If downloads keep failing, try enabling a proxy before running the script.

3. \[Optional\] Enable `clashtui_mihomo.service` / `clashtui_singbox.service` on boot:

```sh
sudo systemctl enable clashtui_mihomo.service
# OR
sudo systemctl enable clashtui_singbox.service
```

#### macOS

1. \[Optional\] Install mihomo and clashtui from Homebrew:

```sh
brew install mihomo sing-box # Note: clashtui was NOT uploaded, please install it manually
```

2. Run the install script (same as Linux):

```sh
bash <(curl -fsSL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install) --core all
```

3. \[Optional\] Enable `clashtui_mihomo` / `clashtui_singbox` launchd plists on boot:

```sh
sudo launchctl enable system/clashtui_mihomo
# OR
sudo launchctl enable system/clashtui_singbox
```

#### Windows

1. \[Optional\] Install mihomo and clashtui from Scoop:

```powershell
scoop install mihomo sing-box clashtui
# Verify
Get-Command mihomo sing-box clashtui
```

This step ensures mihomo, sing-box, and clashtui are in PATH so the install script will skip downloading them.

2. Run the install script:

```powershell
# Default install to %LOCALAPPDATA%\ClashTui
irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1 | iex

# Upgrade existing binaries
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Upgrade -NoPrompt"

# Install latest release including pre-releases
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Prerelease -NoPrompt"

# Custom directory
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Core all -InstallDir 'D:\MyTools\ClashTui'"

# Only install mihomo core
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Core mihomo"

# Uninstall core services and binaries (preserves configs, backups, and logs)
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Uninstall -Core all"
```

3. Start clashtui, then use CoreSrvCtl to install and start core services:

Service and clipboard commands are configured in `CONFIG_ROOT/scripts.json`. See [scripts guide (中文)](docs/script/overview_zh.md) for custom commands, per-core scopes and autostart.

The install script does NOT register Windows Services. Launch clashtui and use the built-in CoreSrvCtl to manage services. Enable only one core service at boot (do not enable both simultaneously).

### Without root access (no TUN)

#### Linux

```sh
bash <(curl -fsSL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install) --core all --is-user
```

Enable on boot:

```sh
systemctl --user enable clashtui_mihomo.service
# OR
systemctl --user enable clashtui_singbox.service
```

#### macOS

```sh
bash <(curl -fsSL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install) --core all --is-user
```

Enable on boot:

```sh
launchctl enable gui/$(id -u)/clashtui_mihomo
# OR
launchctl enable gui/$(id -u)/clashtui_singbox
```

## FAQ

-   File permission issues: Since clashtui requires group permissions, please log in again for the group permissions to take effect.
-   Connection refused issues (e.g., with mihomo): Please use `netstat -utapln | grep 9090` to check whether the Clash API port is open.

## Documentation

| Document | Description |
|----------|-------------|
| [Getting Started](docs/getting_started_en.md) | Detailed usage guide: UI operations, CLI, subscription management, config reference, FAQ |
| [Scripts & Custom Actions (中文)](docs/script/overview_zh.md) | `scripts.json` guide: service control, custom menu actions, editor/directory opener, and clipboard |
| [Manual Installation](docs/install_manually_en.md) | Step-by-step manual installation for system/user mode |
| [Feature Design](docs/feature_design/README.md) | Feature design: config structure, subscription management, Template expansion, sing-box merge algorithm |
| [Framework (中文)](docs/framework/README_ZH.md) | Filetree responsibilities and Excalidraw framework diagrams |
| [Development Conventions](docs/development_conventions.md) | Branch naming, commit format, CHANGELOG conventions |

## Contributing

Issues and pull requests are welcome. Please read the [Development Conventions](docs/development_conventions.md) before contributing.

To get up to speed quickly:
1. [Feature Design](docs/feature_design/README.md) — understand the feature design
2. [Framework (中文)](docs/framework/README_ZH.md) — understand the module structure and framework diagrams
