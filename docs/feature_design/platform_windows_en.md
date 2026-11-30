# Windows Platform Design

## Support Windows

### Windows Core File Structure

ClashTui Core file structure (System mode, e.g. `C:\Program Files\clashtui`):

```
.
├── bin
│   └── clashtui.exe
├── mihomo
│   ├── config                          # Core Config Dir
│   │   └── config.yaml                 # Core Config Path
│   └── mihomo.exe -> C:\bin\mihomo.exe # or place .exe directly
└── sing-box
    ├── config                          # Core Config Dir
    │   └── config.json                 # Core Config Path
    └── sing-box.exe -> C:\bin\sing-box.exe
```

User mode default path is `%LOCALAPPDATA%\clashtui` (e.g. `C:\Users\<User>\AppData\Local\clashtui`).

ClashTui config file structure is the same as Linux/macOS, stored at `%APPDATA%\clashtui` (e.g. `C:\Users\<User>\AppData\Roaming\clashtui`).

Like Linux/macOS, Windows supports symlinks (`mklink` / `mklink /D`) to point to binary paths, but requires Administrator privileges. Without admin rights, users can place `.exe` files directly.

### Core Services Management (Windows SCM API)

Windows uses the Rust [`windows-service`](https://crates.io/crates/windows-service) crate to directly call the Windows SCM (Service Control Manager) API — no external tools required (sc.exe / WinSW / NSSM). Both Clash Verge Rev and FlClash use the same approach.

#### systemd vs launchd vs Windows SCM Comparison

| Operation       | Linux (systemd)                          | macOS (launchd)                               | Windows (SCM API)                                      |
|-----------------|------------------------------------------|-----------------------------------------------|--------------------------------------------------------|
| **User Mode**   |                                          |                                               |                                                        |
| install service | `systemctl --user link <unit>`           | (plist in `~/Library/LaunchAgents/` = installed)| `ServiceManager::create_service()`                     |
| uninstall       | `systemctl --user disable <name>`        | (delete plist + `launchctl bootout`)           | `service.stop()` → `service.delete()`                  |
| start service   | `systemctl --user start <name>`          | `launchctl bootstrap gui/$UID <plist>`         | `service.start()`                                      |
| stop service    | `systemctl --user stop <name>`           | `launchctl bootout gui/$UID/<name>`            | `service.stop()`                                       |
| check status    | `systemctl --user is-active <name>`      | `launchctl print gui/$UID/<name>`              | `service.query_status()` → `ServiceState`              |
| crash restart   | `Restart=always` (unit file)             | `KeepAlive=true` (plist)                       | `SERVICE_CONFIG_FAILURE_ACTIONS` (via SCM API)          |
| **System Mode** |                                          |                                               |                                                        |
| install service | `sudo systemctl link <unit>`             | `sudo launchctl bootstrap system <plist>`      | `ServiceManager::create_service()` (Admin required)     |
| uninstall       | `sudo systemctl disable <name>`          | `sudo launchctl bootout system/<name>`         | `stop()` → `delete()`  (Admin required)                 |
| start service   | `sudo systemctl start <name>`            | `sudo launchctl bootstrap system <plist>`      | `service.start()` (Admin required)                      |
| stop service    | `sudo systemctl stop <name>`             | `sudo launchctl bootout system/<name>`         | `service.stop()` (Admin required)                       |
| check status    | `systemctl is-active <name>`             | `sudo launchctl print system/<name>`           | `service.query_status()`                                |
| TUN access      | `setcap` (Linux capabilities)            | root (no setcap)                               | Administrator suffices (LocalSystem by default)         |

Key differences:
- **Zero external dependencies**: The `windows-service` crate calls the SCM API directly — the SCM is a core Windows OS component. No third-party tools need to be installed by the user.
- **Type-safe API**: Uses Rust's strong typing (`ServiceState`, `ServiceType`, `ServiceStartType`) instead of parsing CLI string output, avoiding parsing errors.
- **Crash restart**: Configured via SCM API `ChangeServiceConfig2W` + `SERVICE_CONFIG_FAILURE_ACTIONS`. The `windows-service` crate doesn't expose this directly yet; may require supplemental `windows` crate calls, or post-install `sc failure` configuration.

#### Installation Example

ClashTui calls the SCM API directly (no external commands):

```rust
// Pseudocode
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

let manager = ServiceManager::local_computer(None, ServiceManagerAccess::CREATE_SERVICE)?;
let service = manager.create_service(
    &ServiceInfo {
        name: "clashtui_mihomo".into(),
        display_name: "ClashTui Mihomo".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: r"C:\Program Files\clashtui\mihomo\mihomo.exe",
        launch_arguments: vec![r#"-d "C:\Program Files\clashtui\mihomo\config""#.into()],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    },
    ServiceAccess::START | ServiceAccess::STOP,
)?;
```

#### CoreSrvCtl New Operations

Since Windows command line is inconvenient, CoreSrvCtl tab provides three additional operations on Windows:

**1. Install Srv**

- Calls SCM API via the `windows-service` crate: `ServiceManager::create_service()`
- service type: `OWN_PROCESS`, start type: `AutoStart`, account: `LocalSystem` (Administrator privileges)
- `executable_path` = `bin_path`, `launch_arguments` derived from CoreType
- After installation, service status becomes `installed`
- Optional: post-install crash restart configuration via `sc failure`

**2. Uninstall Srv**

- If the service is running, first `service.stop()`
- Then `service.delete()` to remove the service
- After uninstallation, service status becomes `uninstalled`

**3. Toggle System Proxy**

Based on clashtui v0.2.3 implementation, system proxy is toggled via Windows Registry:

| Interface              | Action                                                                    |
|------------------------|--------------------------------------------------------------------------|
| Check proxy status     | Read `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings\ProxyEnable` (REG_DWORD): `0` = disabled, `1` = enabled |
| Enable system proxy    | `ProxyEnable` → `1`; `ProxyServer` → `127.0.0.1:<port>`; `ProxyOverride` → `<-loopback>`; broadcast `WM_SETTINGCHANGE` |
| Disable system proxy   | `ProxyEnable` → `0`; broadcast `WM_SETTINGCHANGE`                        |

The proxy port is obtained from the core's mixed port (typically `7890`) via REST API `GET /configs` reading the mixed inbound's `listen_port`.

Implementation: Use the `winreg` crate to directly manipulate the registry (recommended for better error handling). After modifying registry values, call `SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, ...)` to notify the system to refresh proxy settings.

#### CoreSrvCtl Operation List (Windows)

| Operation        | Description                                                 |
|------------------|-------------------------------------------------------------|
| Stop Service     | Stop the current core's service                             |
| Start Service    | Start the current core's service                            |
| Install Srv      | Install current core as Windows Service (SCM API create_service) |
| Uninstall Srv    | Uninstall current core's Windows Service (stop then delete) |
| Toggle SysProxy  | Toggle system proxy (enable/disable)                        |

#### Service States

| State          | Meaning                                  |
|----------------|------------------------------------------|
| `active`       | Service is running                       |
| `inactive`     | Service installed but not running         |
| `installed`    | Windows Service registered (not started)    |
| `uninstalled`  | No Windows Service found (needs Install)    |
| `?`            | Unable to determine (e.g. insufficient permissions) |

State detection priority:
1. Query via SCM API `service.query_status()` to get `ServiceState`
2. `Running` → `"active"`, `Stopped` → `"inactive"`
3. Service not found (ERROR_SERVICE_DOES_NOT_EXIST) → `"uninstalled"`

### File Permissions

Windows uses NTFS ACL (Access Control List) for file permissions, which is fundamentally different from Unix mode bits.

**Windows strategy:**
- `check_file_permissions()` → always returns `true` (permissions always considered OK)
- `repair_file_permissions()` → always returns `Ok("Permissions OK on Windows")` (no repair needed)
- `correct_cap_for_tun()` → always returns `Ok("No setcap on Windows")` (TUN capabilities managed by the core)
- `check_startup_perms()` → no-op (skip permission checks)

Rationale: Windows' permission model is based on user/group ACLs — concepts like group sticky bit and mode bits do not exist. Core files running as Administrator have sufficient privileges. The regular user's TUI tool only needs read/write access to `%APPDATA%\clashtui` config directory (which users have by default).

### CoreSrvCtl execution

The menu uses labeled actions from `scripts.json`, filtered by core. Windows service operations and proxy settings run through bundled PowerShell scripts. Rust owns a neutral process engine and a single TUI task slot; App consumes completion events. Internal status queries use the same scheduler and write errors and stderr diagnostics to `CONFIG_ROOT/clashtui.log`, including stderr from successful queries. See [script guide (中文)](../script/overview_zh.md) and [framework (中文)](../framework/README_ZH.md).

### Install Script

To lower the deployment barrier for Windows users, a PowerShell install script (`installs/install.ps1`) handles the following:

#### Features

1. **Choose install directory**: Default `C:\Program Files\clashtui`, user can specify a custom path via parameter (e.g. `D:\clashtui`)
2. **Create directory structure**: Automatically creates `mihomo/config/`, `sing-box/config/` etc.
3. **Copy files**:
   - Copy or prompt user to place `mihomo.exe` / `sing-box.exe` in the respective core directory
   - Copy `clashtui.exe` to `bin/`
4. **Register Windows Services**: clashtui registers both core services via the `windows-service` crate's SCM API (no external tools needed)
5. **Generate config.yaml template**: Auto-fill `bin_path` and `config_dir` with the user's chosen install directory

#### Usage

```powershell
# Default install to C:\Program Files\clashtui
.\installs\install.ps1

# Install to custom directory
.\installs\install.ps1 -InstallDir "D:\MyTools\clashtui"
```

#### Windows-specific Parameters

| Parameter      | Default                              | Description                 |
|----------------|--------------------------------------|-----------------------------|
| `-InstallDir`  | `C:\Program Files\clashtui`          | Installation root directory |

#### Post-Install File Structure

Assuming `-InstallDir "D:\clashtui"`:

```
D:\clashtui\
├── bin
│   └── clashtui.exe
├── mihomo
│   ├── config
│   │   └── config.yaml             # Core config (managed by clashtui)
│   └── mihomo.exe -> C:\bin\mihomo.exe  # symlink or direct copy
├── sing-box
    ├── config
    │   └── config.json             # Core config (managed by clashtui)
    └── sing-box.exe -> C:\bin\sing-box.exe
```

#### Service Registration

The script registers Windows Services via clashtui's own `clashtui service install` subcommand, which uses the `windows-service` crate to call the SCM API — no external tools required.


## Windows Cmd String Generation: Problems and Solutions (Three Major Issues)

### 1. `canonicalize()` Injects `\\?\` Prefix

`init()` calls `canonicalize()` on `DATA_DIR`, which on Windows prepends `\\?\` (verbatim path) to the path. All derived paths (`core_data_dir`, profile path, etc.) inherit this prefix. Neither explorer nor cmd recognize the `\\?\` format.

**Log evidence:**
```
core_data_dir=\\?\C:\Users\johan\AppData\Roaming\clashtui\mihomo
```

**Fix:** After `canonicalize()`, use [dunce](https://lib.rs/crates/dunce) to obtain a path that applications can work with.

References:
- [std::fs::canonicalize returns UNC paths on Windows, and a lot of software doesn't support UNC paths](https://github.com/rust-lang/rust/issues/42869)

### 2. Rust `Command::args` Double-Escapes Arguments Containing Quotes

After substituting `%s` in the template, a complete command string with embedded quotes is produced (e.g., `start "" "C:\..."`) and passed as a single argument to `Command::args`. Rust re-escapes arguments containing quotes when constructing the `CreateProcessW` command line, causing `cmd /c` to parse an incorrect command.

**Correct way** (separate args):
```rust
spawn("cmd", vec!["/c", "start", "", path])
```

**Problematic way** (embedded quotes in arg):
```rust
spawn("cmd", vec!["/c", "start \"\" \"C:\\path\""])
```

**Fix:** Use `raw_arg` to bypass Rust's re-escaping and pass the command string verbatim to `CreateProcessW`:
```rust
use std::os::windows::process::CommandExt;
let safe_path = path.replace('\\', "/");
let replaced = template.replace("%s", &safe_path);
Command::new("cmd")
    .raw_arg("/c")
    .raw_arg(replaced)   // verbatim, no re-escaping
    .spawn()?;
```

**Why this wasn't triggered before:** The HEAD version's empty-string fallback uses separate args, which is correct. However, `Default for Extra` returned non-empty templates that took the path concatenation path, which has the same bug — users were simply either blocked by bug #1 or had custom commands configured that avoided it.

### 3. `explorer.exe` Exit Code 1

Calling `explorer.exe` from a child process as `explorer "path"` returns exit code 1 (failure). On Windows, the correct approach is `cmd /c start "" "path"` (which goes through ShellExecute).

### Windows Path Solution Summary

Since the only operation is substituting `%s` with a path, the focus is on ensuring the path doesn't break within the command string. This type of issue is mostly Windows-specific; Unix-like systems generally don't have these problems. The Windows path issues can be solved as follows:
- When a Windows path appears in a command-line string, use `C:/Users/Foo` format instead of `C:\\Users\\Foo` to avoid escaping issues.
- For the `canonicalize()` UNC paths issue, convert UNC paths to cmd-compatible paths only when passing them to cmd (many applications don't support UNC paths).
- Do not run `explorer "path"`; use `cmd /c start "" "path"` instead.
- To prevent `Command::args` from double-escaping quoted arguments, use `raw_arg`.

## serde_yaml and Windows BOM

```
❯ ./clashtui
Failed to load Config
Failed to parse \\?\C:\Users\johan\AppData\Roaming\clashtui\config.yaml
```

The error occurs because serde_yaml fails to handle files with a BOM (Byte Order Mark).
A temporary workaround is to generate BOM-free files in install.ps1; the better approach is to handle this directly in the Rust code of clashtui.
