# Windows Platform Design

## Directory Layout and Path Conventions

Core directory layout (System mode defaults to `D:\ClashTui`; User mode defaults to `%LOCALAPPDATA%\clashtui`):

```
.
├── bin
│   └── clashtui.exe
├── mihomo
│   ├── config                          # Core Config Dir
│   │   └── config.yaml                 # Core Config Path
│   └── mihomo.exe                      # or symlink
└── sing-box
    ├── config                          # Core Config Dir
    │   └── config.json                 # Core Config Path
    └── sing-box.exe                    # or symlink
```

- **Config directory**: Same layout as Linux/macOS under `%APPDATA%\clashtui` (e.g. `C:\Users\<User>\AppData\Roaming\clashtui`).
- **Binaries**: Symlinks (`mklink` / `mklink /D`) require Administrator privileges; without admin rights, place `.exe` binaries directly.
- **Paths and permissions**: Avoid installing Core files under `C:/Program Files` or `C:/Program Files (x86)` to prevent file permission issues. Starting a TUN-enabled Core service requires Administrator privileges, so automatic elevation is required. Config paths consistently use forward slashes (`D:/Foo/Bar`) for readability and to avoid backslash escaping issues.

## Core Service Management (`nssm`)

Plain executables cannot handle Windows SCM events directly, so ClashTui uses [nssm](https://nssm.cc/) (installed via `scoop install nssm` or [nssm.cc/download](https://nssm.cc/download)) to wrap `mihomo` and `sing-box` as Windows services with built-in crash restart and log management. ClashTui invokes `nssm.exe` via `std::process::Command`.

### `systemd` / `launchd` / `nssm` Comparison (System Mode)

| Operation | Linux (`systemd`) | macOS (`launchd`) | Windows (`nssm` CLI) |
|---|---|---|---|
| Install service | `sudo systemctl link <unit>` | `sudo launchctl bootstrap system <plist>` | `nssm install <name> <exe> <args...>` (Admin required) |
| Uninstall service | `sudo systemctl disable <name>` | `sudo launchctl bootout system/<name>` | `nssm remove <name> confirm` (Admin required) |
| Start service | `sudo systemctl start <name>` | `sudo launchctl bootstrap system <plist>` | `nssm start <name>` (Admin required) |
| Stop service | `sudo systemctl stop <name>` | `sudo launchctl bootout system/<name>` | `nssm stop <name>` (Admin required) |
| Restart service | `sudo systemctl restart <name>` | `bootout` then `bootstrap` | `nssm restart <name>` |
| Check status | `systemctl is-active <name>` | `sudo launchctl print system/<name>` | `nssm status <name>` → parse `SERVICE_RUNNING` / `STOPPED` |
| TUN access | `setcap` (Linux capabilities) | `root` | Administrator (`LocalSystem` by default) |

`nssm` invocation examples (arguments derived from ClashTui config):

```powershell
# General form
nssm install <servicename> <app> [<args> ...]
nssm {remove | stop | restart | status} [<servicename>]

# mihomo / sing-box registration examples
nssm install clashtui_mihomo "C:\Program Files\clashtui\mihomo\mihomo.exe" -d "C:\Program Files\clashtui\mihomo\config"
nssm install clashtui_singbox "C:\Program Files\clashtui\sing-box\sing-box.exe" -D "C:\Program Files\clashtui\sing-box\config" -c "C:\Program Files\clashtui\sing-box\config\config.json" run
```

### CoreSrvCtl Operations and States

Because `nssm` has no static unit file, CoreSrvCtl exposes the following operations on Windows:

| Operation | Behavior |
|---|---|
| `Start Service` / `Stop Service` | Start or stop the active core's service |
| `Install Srv` | Run `nssm install <name> <bin_path> <launch_args...>`; state becomes `installed` |
| `Uninstall Srv` | Run `nssm remove <name> confirm` (stops running service automatically first); state becomes `uninstalled` |
| `Toggle SysProxy` | Toggle Windows system proxy in the registry (below) |

System proxy registry keys (`HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`; mixed inbound `listen_port`, typically `7890`, is queried via `GET /configs`; update via the `winreg` crate or `reg.exe`, then call `SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, ...)` to refresh OS settings):

| Action | Registry Update |
|---|---|
| Check status | Read `ProxyEnable` (`REG_DWORD`): `0` = disabled, `1` = enabled |
| Enable proxy | `ProxyEnable` → `1`; `ProxyServer` → `127.0.0.1:<port>`; `ProxyOverride` → `<-loopback>`; broadcast `WM_SETTINGCHANGE` |
| Disable proxy | `ProxyEnable` → `0`; broadcast `WM_SETTINGCHANGE` |

Service states mapped from `nssm status <service_name>`:

| State | Source / Meaning |
|---|---|
| `active` | `SERVICE_RUNNING` (service is running) |
| `inactive` | `SERVICE_STOPPED` / `SERVICE_PAUSED` (installed, not running) |
| `installed` | Windows Service registered, not started |
| `uninstalled` | `nssm` reports service not found (needs Install) |
| `?` | Unable to determine status (e.g. insufficient permissions) |

## Install Script (`installs/install.ps1`)

```powershell
# Default install to D:\ClashTui
.\installs\install.ps1

# Custom directory (must contain no spaces and be writable by ClashTui)
.\installs\install.ps1 -InstallDir "D:\MyTools\ClashTui"
```

Because ClashTui already provides Core service installation, `install.ps1` does not install Core services.

## Windows Command String and Path Issues

Template commands only substitute `%s` with a path, exposing three Windows-specific pitfalls:

### 1. `canonicalize()` Injects `\\?\` Prefix

`init()` calls `canonicalize()` on `DATA_DIR`, prepending `\\?\` (e.g. `\\?\C:\Users\johan\AppData\Roaming\clashtui\mihomo`) to all derived paths, which `explorer` and `cmd` reject.

**Fix**: Convert verbatim UNC paths with [dunce](https://lib.rs/crates/dunce) before passing them to external commands (see [rust-lang/rust#42869](https://github.com/rust-lang/rust/issues/42869)).

### 2. `Command::args` Double-Escapes Embedded Quotes

Substituting `%s` yields a single string with embedded quotes (e.g. `start "" "C:\..."`). Passing that string to `Command::args` re-escapes quotes when building the `CreateProcessW` command line, breaking `cmd /c` parsing (the empty-string fallback passed separate args `vec!["/c", "start", "", path]`, whereas non-empty defaults in `Default for Extra` hit this bug).

**Fix**: Normalize path backslashes to `/` (`C:/Users/Foo`) and pass the command verbatim via `CommandExt::raw_arg`:

```rust
use std::os::windows::process::CommandExt;
let safe_path = path.replace('\\', "/");
let replaced = template.replace("%s", &safe_path);
Command::new("cmd")
    .raw_arg("/c")
    .raw_arg(replaced)   // verbatim, no re-escaping
    .spawn()?;
```

### 3. `explorer.exe` Exit Code 1

Spawning `explorer "path"` returns exit code `1`. Run `cmd /c start "" "path"` (`ShellExecute`) instead.

## `serde_yaml` and UTF-8 BOM

`serde_yaml` fails on BOM-prefixed YAML files (e.g. `Failed to parse ...\config.yaml`). Generating BOM-free files in `install.ps1` is a temporary workaround; stripping BOM directly in ClashTui's Rust loader is the proper fix.
