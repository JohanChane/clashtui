# Support macOS

## macOS Core File Structure (launchd)

ClashTui Core file structure (e.g. `/usr/local/opt/clashtui`):

```
.
├── bin
│   └── clashtui -> /usr/local/bin/clashtui
├── mihomo
│   ├── config                        # Core Config Dir
│   │   └── config.yaml               # Core Config Path
│   └── mihomo -> /usr/local/bin/mihomo
└── sing-box
    ├── config                        # Core Config Dir
    │   └── config.json               # Core Config Path
    └── sing-box -> /usr/local/bin/sing-box

launchd plist (stored separately):
  User Mode:   ~/Library/LaunchAgents/clashtui_mihomo.plist
               ~/Library/LaunchAgents/clashtui_singbox.plist
  System Mode: /Library/LaunchDaemons/clashtui_mihomo.plist
               /Library/LaunchDaemons/clashtui_singbox.plist
```

User mode default path is `~/.local/clashtui`, same as Linux.

## systemd vs launchd Comparison

| Operation     | Linux (systemd)                          | macOS (launchd)                                    |
|---------------|------------------------------------------|----------------------------------------------------|
| **User Mode** |                                          |                                                    |
| unit location | `~/.config/systemd/user/<name>.service`  | `~/Library/LaunchAgents/<name>.plist`              |
| start service | `systemctl --user start <name>`          | `launchctl load <plist>` (RunAtLoad starts immediately) |
| stop service  | `systemctl --user stop <name>`           | `launchctl unload <plist>`                         |
| check status  | `systemctl --user is-active <name>`      | `launchctl print gui/$UID/<name>`                  |
| auto-start    | `systemctl --user enable <name>`         | `launchctl load -w <plist>` (persists across reboots) |
| survive logout| `loginctl enable-linger` (supported)      | Not supported (stops on logout)                     |
| crash restart | `systemd service Restart=always`         | plist `KeepAlive=true`                             |
| **System Mode** |                                       |                                                    |
| unit location | `/usr/lib/systemd/system/<name>.service` | `/Library/LaunchDaemons/<name>.plist`              |
| start service | `sudo systemctl start <name>`            | `sudo launchctl load <plist>` (RunAtLoad starts immediately) |
| stop service  | `sudo systemctl stop <name>`             | `sudo launchctl unload <plist>`                    |
| check status  | `systemctl is-active <name>`             | `sudo launchctl print system/<name>`               |
| auto-start    | `sudo systemctl enable <name>`           | `sudo launchctl load -w <plist>` (persists across reboots) |
| run as        | Dedicated user (mihomo / sing-box)        | root (launchd system daemon)                       |
| TUN access    | Linux capabilities (setcap)              | sudo / root (no setcap on macOS)                    |

Key differences:
- **enable/disable concept**: systemd's `enable` only sets auto-start, `start` starts immediately. launchd's `load` starts the service now (RunAtLoad=true). `load -w` additionally persists auto-start across reboots by removing the disabled override. `unload` stops and removes from launchd. `unload -w` also marks as disabled for boot.
- **logout behavior**: launchd `LaunchAgents` stop on logout, no config can change this. `LaunchDaemons` (system mode) start at boot and survive login/logout cycles.
- **TUN permissions**: Linux uses `setcap` to grant capabilities, running TUN as non-root. macOS has no such mechanism; system mode runs as root for utun device access.

ClashTui service commands on macOS:

```sh
# Start now (system mode)
sudo launchctl load /Library/LaunchDaemons/clashtui_mihomo.plist
sudo launchctl load /Library/LaunchDaemons/clashtui_singbox.plist

# Start + auto-start on boot
sudo launchctl load -w /Library/LaunchDaemons/clashtui_mihomo.plist
sudo launchctl load -w /Library/LaunchDaemons/clashtui_singbox.plist

# Stop
sudo launchctl unload /Library/LaunchDaemons/clashtui_mihomo.plist
sudo launchctl unload /Library/LaunchDaemons/clashtui_singbox.plist

# Check status
sudo launchctl list | grep clashtui

# User mode (no sudo)
launchctl load ~/Library/LaunchAgents/clashtui_mihomo.plist
launchctl unload ~/Library/LaunchAgents/clashtui_mihomo.plist
launchctl load -w ~/Library/LaunchAgents/clashtui_mihomo.plist
```

> `load` starts the service immediately because `RunAtLoad=true` is set in the plist.
> `load -w` additionally persists auto-start across reboots.

## macOS File Permissions

macOS and Linux use a unified Unix group permission model for managing Core files:

| Item | Linux | macOS |
|---|---|---|
| Core dir owner | `mihomo:mihomo` / `sing-box:sing-box` | `root:admin` |
| Add user to group | `gpasswd -a $USER mihomo` | Not needed (macOS users are in `admin` group by default) |
| Dir SGID + group rwx | `chmod g+rwxs` | `chmod g+rwxs` (same) |
| Config file perms | `chown mihomo:mihomo` + `chmod g+r` | `chmod g+rw` |
| Startup permission check/repair | ✅ | ✅ (real impl in `macos.rs`, not stubs) |

Principle: On macOS system mode, Core services run as root (required for TUN), while regular users gain file read/write access through the `admin` group. At startup, ClashTui checks the Core directory's SGID bit, group consistency, and group writability. If inconsistent, it repairs via `sudo chmod g+s` / `sudo chown :<group>` / `sudo chmod g+w`.

## Launchd Plist Files

### 1. User Mode — clashtui_mihomo.plist

Path: `~/Library/LaunchAgents/clashtui_mihomo.plist`

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>clashtui_mihomo</string>
    <key>ProgramArguments</key>
    <array>
        <string>~/.local/clashtui/mihomo/mihomo</string>
        <string>-d</string>
        <string>~/.local/clashtui/mihomo/config</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>~/Library/Logs/clashtui_mihomo.log</string>
    <key>StandardErrorPath</key>
    <string>~/Library/Logs/clashtui_mihomo.log</string>
    <key>WorkingDirectory</key>
    <string>~/.local/clashtui/mihomo/config</string>
</dict>
</plist>
```

### 2. User Mode — clashtui_singbox.plist

Path: `~/Library/LaunchAgents/clashtui_singbox.plist`

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>clashtui_singbox</string>
    <key>ProgramArguments</key>
    <array>
        <string>~/.local/clashtui/sing-box/sing-box</string>
        <string>-D</string>
        <string>~/.local/clashtui/sing-box/config</string>
        <string>-c</string>
        <string>~/.local/clashtui/sing-box/config/config.json</string>
        <string>run</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>~/Library/Logs/clashtui_singbox.log</string>
    <key>StandardErrorPath</key>
    <string>~/Library/Logs/clashtui_singbox.log</string>
    <key>WorkingDirectory</key>
    <string>~/.local/clashtui/sing-box/config</string>
</dict>
</plist>
```

### 3. System Mode — clashtui_mihomo.plist

Path: `/Library/LaunchDaemons/clashtui_mihomo.plist`

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>clashtui_mihomo</string>
    <key>ProgramArguments</key>
    <array>
        <string>/usr/local/opt/clashtui/mihomo/mihomo</string>
        <string>-d</string>
        <string>/usr/local/opt/clashtui/mihomo/config</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>/usr/local/var/log/clashtui_mihomo.log</string>
    <key>StandardErrorPath</key>
    <string>/usr/local/var/log/clashtui_mihomo.log</string>
    <key>WorkingDirectory</key>
    <string>/usr/local/opt/clashtui/mihomo/config</string>
</dict>
</plist>
```

### 4. System Mode — clashtui_singbox.plist

Path: `/Library/LaunchDaemons/clashtui_singbox.plist`

**Why the `clashtui singbox-darwin-run` wrapper exists**:
- **macOS + `sing-box` CLI is the only gap**: Upstream `sing-box` CLI configures system DNS automatically on Linux (`resolvectl` + `ip rule dport 53`) and Windows (Wintun interface DNS + WFP port-53 blocking), and `mihomo` (`metacubex/sing-tun v0.4.29+`) handles macOS natively via `SCDynamicStoreAddTemporaryValue`. Upstream `sing-box` CLI intentionally skips macOS system DNS setup (reserving it for the `NetworkExtension`-based SFM app). Because macOS routing has no port-based policy routing, DNS queries to a LAN router (e.g. `192.168.x.1:53`) bypass `utun` over the more specific LAN route and can return poisoned IPs; since `sing-box` 1.11+ removed `sniff_override_destination`, TLS SNI no longer overrides a poisoned IP, breaking connections unless system proxy is enabled.
- **Why a `launchd` wrapper instead of `service.sh` + `networksetup`**: Boot autostart runs the plist directly and bypasses `service.sh`. `networksetup` writes persistent preferences that can strand broken DNS after a crash or unclean shutdown, overwrite custom user DNS, and break when switching network interfaces.
- **Behavior**: `clashtui singbox-darwin-run` activates only when `config.json` enables TUN `auto_route` (`dns_mode` is not `disabled` and `dns.servers` has at least one non-`local` upstream) and the TUN address is present on an interface. It registers a session-scoped supplemental resolver via macOS `SystemConfiguration` (`SCDynamicStoreAddTemporaryValue` with `SupplementalMatchDomains = [""]` and `SupplementalMatchOrders = [1]`), forwards `SIGHUP` and `SIGTERM` to `sing-box`, and reconciles DNS state on `SIGHUP`. When TUN is off, it registers nothing; when the wrapper exits, is killed, or the host shuts down, `configd` removes the entry automatically without touching persistent network preferences.

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>clashtui_singbox</string>
    <key>ProgramArguments</key>
    <array>
        <string>/usr/local/opt/clashtui/bin/clashtui</string>
        <string>singbox-darwin-run</string>
        <string>--config</string>
        <string>/usr/local/opt/clashtui/sing-box/config/config.json</string>
        <string>--</string>
        <string>/usr/local/opt/clashtui/sing-box/sing-box</string>
        <string>-D</string>
        <string>/usr/local/opt/clashtui/sing-box/config</string>
        <string>-c</string>
        <string>/usr/local/opt/clashtui/sing-box/config/config.json</string>
        <string>run</string>
    </array>
    <key>Disabled</key>
    <true/>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>/usr/local/var/log/clashtui_singbox.log</string>
    <key>StandardErrorPath</key>
    <string>/usr/local/var/log/clashtui_singbox.log</string>
    <key>WorkingDirectory</key>
    <string>/usr/local/opt/clashtui/sing-box/config</string>
</dict>
</plist>
```
