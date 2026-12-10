# macOS Platform Design

## Directory and `launchd` Layout

System mode defaults to `/usr/local/opt/clashtui` (with `/usr/local/bin/clashtui -> /usr/local/opt/clashtui/bin/clashtui` when `/usr/local/bin/clashtui` is free); User mode defaults to `~/.local/clashtui` (matching Linux):

```
.
├── bin
│   └── clashtui
├── mihomo
│   ├── config                        # Core Config Dir
│   │   └── config.yaml               # Core Config Path
│   └── mihomo
└── sing-box
    ├── config                        # Core Config Dir
    │   └── config.json               # Core Config Path
    └── sing-box

launchd plists (stored separately):
  User Mode:   ~/Library/LaunchAgents/clashtui_{mihomo,singbox}.plist
  System Mode: /Library/LaunchDaemons/clashtui_{mihomo,singbox}.plist
```

## `launchd` Service and Permission Notes

Service operations run via `scripts/coresrvctrl/launchd/service.sh` (see [script_en.md](script_en.md)); macOS-specific constraints are:
- **Separated start/stop and autostart**: Plists set `RunAtLoad=true`, `KeepAlive=true`, and `<key>Disabled</key><true/>` so newly installed services do not autostart until enabled. Manual start/restart uses `launchctl load -F <plist>` (forcing load even while disabled without mutating the autostart override), stop/uninstall uses `launchctl bootout <domain>/<name>`, and boot/login autostart uses `launchctl enable` / `launchctl disable` without starting or stopping the service immediately. Status queries use `launchctl print gui/$UID/<name>` (User) or `launchctl print system/<name>` (System) without elevation.
- **Logout behavior and TUN privileges**: `LaunchAgents` stop on user logout; `LaunchDaemons` start at boot and run as `root`. Because macOS has no `setcap` equivalent, TUN (`utun`) requires System mode running as `root`.
- **Unix group difference from Linux**: macOS shares the SGID group permission check and repair flow with Linux (see [layout_and_config_en.md](layout_and_config_en.md)). Unlike Linux's dedicated service groups (`mihomo` / `sing-box`), macOS System mode Core directories are owned by `root:admin`, and desktop users belong to `admin` by default, so no manual group membership step is needed.
- **No core log files**: Plists omit `StandardOutPath` and `StandardErrorPath`, so `launchd` implicitly redirects stdout/stderr to `/dev/null` and prevents unbounded log file growth on disk; view live core logs in ClashTui's Logs tab.

## `sing-box` TUN DNS Wrapper (`singbox-darwin-run`)

### Problem: Upstream `sing-box` CLI Skips System DNS on macOS

- Upstream `sing-box` CLI configures system DNS automatically on Linux (`resolvectl` + `ip rule dport 53`) and Windows (Wintun interface DNS + WFP port-53 rules), and `mihomo` (`metacubex/sing-tun v0.4.29+`) handles macOS natively via `SCDynamicStoreAddTemporaryValue`. On macOS, however, upstream `sing-box` CLI intentionally omits system DNS setup (reserving it for the `NetworkExtension`-based SFM GUI client).
- macOS lacks port-based policy routing: when the default DNS server is a LAN router (e.g. `192.168.x.1:53`), DNS queries take the more specific LAN route, bypass `utun`, and receive poisoned IPs. Because `sing-box` 1.11+ removed `sniff_override_destination`, TLS SNI no longer overrides poisoned destination IPs, breaking connections whenever system proxy is disabled.

### Trade-off: `launchd` Process Wrapper vs. `service.sh` + `networksetup`

- Boot auto-start launches the plist directly via `launchd`, bypassing `service.sh`.
- `networksetup` mutates persistent system preferences: crashes or unclean shutdowns leave broken DNS behind, overwrite custom user DNS, and fail across Wi-Fi/Ethernet switches.

### Wrapper Behavior

In System mode, `clashtui_singbox.plist` launches `sing-box` under the hidden subcommand `clashtui singbox-darwin-run` (`src/darwin_dns.rs`):
- **Conditional activation**: Activates only when `config.json` enables TUN `auto_route` (`dns_mode` is not `disabled` and `dns.servers` contains at least one non-`local` upstream) and the TUN interface address is up. It registers a session-scoped supplemental resolver via `SystemConfiguration` (`SCDynamicStoreAddTemporaryValue` with `SupplementalMatchDomains = [""]` and `SupplementalMatchOrders = [1]`), doing nothing when TUN is off.
- **Signal forwarding and automatic cleanup**: Forwards `SIGHUP` and `SIGTERM` to `sing-box` and reconciles DNS state on `SIGHUP`. When the wrapper exits, is killed, or the host shuts down, `configd` removes the temporary store key automatically without touching persistent network settings.

## Launchd Plist Examples

Standard service plist (System mode `/Library/LaunchDaemons/clashtui_mihomo.plist`; User mode substitutes `~/Library/LaunchAgents/` and `~/.local/clashtui`):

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
    <key>Disabled</key>
    <true/>
    <key>WorkingDirectory</key>
    <string>/usr/local/opt/clashtui/mihomo/config</string>
</dict>
</plist>
```

System mode `/Library/LaunchDaemons/clashtui_singbox.plist` wraps `sing-box` with `singbox-darwin-run` (User mode has no TUN privileges and runs `sing-box` directly):

```xml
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
```
