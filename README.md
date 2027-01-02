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
- **Live Control Dashboard** — Group/node switching with latency testing, real-time connection monitoring and closing, live core logs, traffic stats, and mode settings
- **Subscription & Service Management** — Import and update File, URL, and Template profiles with non-destructive `core_override_config` overrides; control cross-platform core services and customize actions via `scripts.json`
- **Template System** — Auto-generate config files using templates + proxy node groups, with variable expansion (recommended for sing-box to avoid cross-version config compatibility issues)
- **CLI Mode** — Supports `profile`, `mode`, and `service` (`start` / `stop` / `restart` / `reload` / `status`) subcommands for scripting and automation
- **SSH Friendly** — Runs purely in the terminal with no desktop environment required, ideal for headless servers or routers over SSH (supports `nvim`, `yazi`, and OSC 52 clipboard via `scripts.json`)
- **Custom Key Bindings** — Customize shortcuts for each tab via `keymap.yaml`
- **Custom Themes** — User-definable via `theme.yaml`
- **Chord Hints (`Which?`)** — Displays candidate shortcuts at the bottom after pressing the first key of a multi-key chord
- **Built-in Fuzzy Search** — Search proxies, profiles, templates, connections, and logs directly in the TUI without external tools

## Installation

The installer downloads the latest `clashtui` release, `contrib.tar.gz` (scripts, default configs, and templates), `mihomo`, `sing-box`, and Mihomo GeoIP/GeoSite data from GitHub Releases. If GitHub downloads fail, enable a proxy in your terminal first.

### Prerequisites

- **Linux / macOS**: `curl`, `tar`, `gzip`, and `sudo` (system mode only; not needed for `--is-user`).
- **Windows**: PowerShell 5.1+ (Windows 10 1803+ built-in `tar.exe`) and [`nssm`](https://nssm.cc/) (used by `CoreSrvCtl` to register the Windows core service, e.g. `scoop install nssm`).

### Linux & macOS

1. **\[Optional\] Pre-install binaries via package manager** — On first install, binaries already found in `PATH` are copied directly instead of being downloaded from GitHub, speeding up installation:

```sh
sudo pacman -S mihomo sing-box clashtui   # Arch Linux
brew install mihomo sing-box              # macOS (Homebrew)
```

2. **Run the install script**:

```sh
# Interactive install
bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install)

# Default system install without prompts (enables TUN)
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) -y

# User install without root (~/.local/clashtui, no TUN)
bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --is-user -y
```

- **System mode** (default): installs to `/opt/clashtui` on Linux or `/usr/local/opt/clashtui` on macOS, creates `/usr/local/bin/clashtui` if absent, and generates `systemd`, `openrc`, or `launchd` service units. On Linux, log out and back in (or run `su - "$USER"`) afterward so core group permissions take effect.
- **User mode** (`--is-user`): installs to `~/.local/clashtui`, creates `~/.local/bin/clashtui` if absent (add `~/.local/bin` to `PATH` if needed), and disables TUN.
- **Common options**: `--core mihomo|sing-box|all` (default: `all`), `--prerelease` (latest release including pre-releases), `--version <tag>`, `--templates no`, `--rules-dat no`.

### Windows (PowerShell)

1. **\[Optional\] Pre-install binaries via Scoop** — On first install, binaries already found in `PATH` are copied directly instead of being downloaded from GitHub, speeding up installation:

```powershell
scoop install mihomo sing-box clashtui
```

2. **Run the install script**:

```powershell
# Interactive install
irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1 | iex

# Default install (%LOCALAPPDATA%\ClashTui) without prompts
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -y"

# Custom install directory (must not be under Program Files)
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -InstallDir 'D:\Tools\ClashTui' -y"
```

- **Common options**: `-Core mihomo|sing-box|all` (default: `all`), `-Prerelease`, `-Version <tag>`, `-Templates no`, `-RulesDat no`.
- After installation, run the PowerShell command printed by the script once to add `<InstallDir>\bin` to your user `PATH`.

### Next Steps

The installer does not start services or enable autostart. Run `clashtui`, import and select a profile in `File` (`2`), then open `CoreSrvCtl` (`7`) to start a core service (on Windows, install the service via `nssm` first) and optionally enable autostart for **one** core.

For upgrading, resetting configs, uninstalling, and local installer options, see [Getting Started — Upgrade and Maintenance](docs/getting_started_en.md#upgrade-and-maintenance). For manual setup without the script, see [Manual Installation](docs/install_manually_en.md).

## FAQ

- **Permission denied when writing core configs (Linux system mode)**: Log out and back in (or run `su - "$USER"`) after first install so `mihomo` / `sing-box` group permissions take effect.
- **No data in TUI or `connection refused`**: Confirm the active core service is running in `CoreSrvCtl` (`7`), then verify its Clash API controller address (default `127.0.0.1:9090`) is listening.

## Documentation

| Document | Description |
|----------|-------------|
| [Getting Started](docs/getting_started_en.md) | Detailed usage guide: UI operations, CLI, subscription management, config reference, FAQ |
| [Scripts & Custom Actions](docs/script/overview_en.md) | `scripts.json` guide: service control, custom menu actions, editor/directory opener, and clipboard |
| [Manual Installation](docs/install_manually_en.md) | Step-by-step manual installation for system/user mode |
| [Feature Design](docs/feature_design/README.md) | Feature design: config structure, subscription management, Template expansion, sing-box merge algorithm |
| [Framework](docs/framework/README.md) | Filetree responsibilities and Excalidraw framework diagrams |
| [Development Conventions](docs/development_conventions.md) | Branch naming, commit format, CHANGELOG conventions |

## Contributing

Issues and pull requests are welcome. Please read the [Development Conventions](docs/development_conventions.md) before contributing.

To get up to speed quickly:
1. [Feature Design](docs/feature_design/README.md) — understand the feature design
2. [Framework](docs/framework/README.md) — understand the module structure and framework diagrams
