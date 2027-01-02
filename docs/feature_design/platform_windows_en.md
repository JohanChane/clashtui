# Windows Platform Design

## Directory Layout and Path Conventions

Core directory layout (default install path `%LOCALAPPDATA%\ClashTui`):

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
- **Install location and permissions**: `installs/install.ps1` rejects `Program Files` and `Program Files (x86)` unconditionally (even when elevated) and safely quotes paths containing spaces in `-InstallDir` (`config.yaml` and `nssm` parameters); manual deployments should likewise use a user-writable directory so the current user can write core config files without UAC. The installer does not register services directly (handled on demand from CoreSrvCtl). Symlinks (`mklink` / `mklink /D`) in manual deployments require Administrator privileges; otherwise place `.exe` binaries directly. Windows uses NTFS ACLs, so Unix group permission checks are no-ops.
- **Forward-slash convention**: Config file paths consistently use forward slashes (`D:/Foo/Bar`) for readability and to avoid backslash escaping.

## Service Wrapper (`nssm`) and System Proxy Scripts

Windows platform actions run through PowerShell scripts configured in `scripts.json` (see [script_en.md](script_en.md)):

### 1. Core Service Management (`coresrvctrl/windows/service.ps1` + `nssm`)

Plain console binaries cannot respond to Windows SCM events directly, so ClashTui uses [nssm](https://nssm.cc/) (installed via `scoop install nssm` or [nssm.cc/download](https://nssm.cc/download)) to wrap `mihomo` and `sing-box` as Windows services with built-in crash restart and log rotation. Service registration and startup-type changes require Administrator privileges, while day-to-day start/stop and config reloads run without UAC via per-user service DACL delegation:

- **Install, uninstall, and per-user service DACL**: Because `nssm` has no static unit file, CoreSrvCtl exposes explicit install (`nssm install <name> <bin_path> <args...>`, configured as manual startup by default) and uninstall (`nssm remove <name> confirm`, stopping running services automatically first) actions. During installation, `service.ps1` updates `DACL_SECURITY_INFORMATION` via `QueryServiceObjectSecurity` / `SetServiceObjectSecurity` to grant the installing user's SID query and start/stop rights (`CCLCSWRPWPLOCRRC`, excluding `DC`/`SD`/`WD`/`WO`); re-running install on an existing service idempotently backfills this ACE in place.
- **Status queries and UAC-free start/stop (`.NET ServiceController`)**: Talks to Windows SCM directly via `System.ServiceProcess.ServiceController` — Win32 error `1060` maps to `missing`, `Running` maps to `active`, and `Stopped` / `Paused` / `*Pending` map to `inactive`. `start` / `stop` / `restart` / `reload` drive SCM directly as the current user instead of invoking the admin-only `nssm` CLI (keeping `sing-box` profile reloads and routine lifecycle actions UAC-free), falling back to UAC only on `ERROR_ACCESS_DENIED (5)`.
- **UAC error log forwarding and managed Job**: For install, uninstall, autostart changes, or `AccessDenied` fallback, `service.ps1` self-elevates via `Start-Process -Verb RunAs` with `-ManagedJob` (attaching the elevated child to the caller's Windows Job for timeout/cancel cleanup) and a temporary `-ErrorLog` path. Any error thrown inside the elevated process is written to that UTF-8 log (or synthesized with the exit code if external security software terminates the elevated shell before script entry), echoed back to the caller's `stderr` for ClashTui diagnostics, and cleaned up afterward.

### 2. Registry System Proxy (`coresrvctrl/windows/sysproxy.ps1`)

Updates `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings` (reading the proxy port from the core's mixed/HTTP inbound — default `7890` for Mihomo, `2080` for sing-box), then calls `InternetSetOption` and broadcasts `WM_SETTINGCHANGE` so applications pick up changes immediately:

| Action | Registry Update |
|---|---|
| Enable proxy | `ProxyEnable` (`REG_DWORD`) → `1`; `ProxyServer` → `127.0.0.1:<port>`; `ProxyOverride` → `<-loopback>` |
| Disable proxy | `ProxyEnable` → `0` |

## Windows Path, Process Spawning, and BOM Pitfalls

1. **`canonicalize()` Injects `\\?\` Prefix**: Rust's `std::fs::canonicalize()` returns `\\?\` verbatim UNC paths on Windows (e.g. `\\?\C:\Users\...`), which `explorer`, `cmd`, and many external tools reject. Strip verbatim prefixes before passing paths to external tools (e.g. via [dunce](https://lib.rs/crates/dunce); see [rust-lang/rust#42869](https://github.com/rust-lang/rust/issues/42869)).
2. **`CreateProcessW` Quote Double-Escaping**: Substituting `%s` into a quoted command string (e.g. `start "" "C:\..."`) and passing it as one argument to `Command::args` causes Rust to re-escape embedded quotes when building the `CreateProcessW` command line, breaking `cmd /c`. `scripts.json` avoids this by using `program` plus a discrete `args` array; passing a raw command string requires `CommandExt::raw_arg`.
3. **Opening Files and Directories**: Spawning `explorer "path"` from a child process returns exit code `1`. Open paths through `ShellExecute` semantics instead (`Invoke-Item -LiteralPath` in `open.ps1`, or `cmd /c start "" "path"`).
4. **UTF-8 BOM Handling**:
   - Windows PowerShell 5.1 requires a UTF-8 BOM on `.ps1` files containing non-ASCII characters, but scripts emitting protocol output on stdout (such as `status_core`) must force BOM-free UTF-8 (`New-Object System.Text.UTF8Encoding($false)`) so leading `\u{feff}` bytes do not break Rust status parsing.
   - `serde_yml` rejects BOM-prefixed YAML files, so generated configs omit BOM (`UTF8Encoding($false)`).
