# macOS 平台设计

## Core 目录与 plist 布局

System 模式默认目录（如 `/usr/local/opt/clashtui`；User 模式默认 `~/.local/clashtui`，与 Linux 相同）：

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

launchd plist（独立存放）：
  User Mode:   ~/Library/LaunchAgents/clashtui_mihomo.plist
               ~/Library/LaunchAgents/clashtui_singbox.plist
  System Mode: /Library/LaunchDaemons/clashtui_mihomo.plist
               /Library/LaunchDaemons/clashtui_singbox.plist
```

## `systemd` 与 `launchd` 对比

| 操作 | Linux (`systemd`) | macOS (`launchd`) |
|---|---|---|
| **User Mode** | | |
| unit 位置 | `~/.config/systemd/user/<name>.service` | `~/Library/LaunchAgents/<name>.plist` |
| 启动服务 | `systemctl --user start <name>` | `launchctl load <plist>`（`RunAtLoad=true` 立即启动） |
| 停止服务 | `systemctl --user stop <name>` | `launchctl unload <plist>` |
| 查看状态 | `systemctl --user is-active <name>` | `launchctl print gui/$UID/<name>` |
| 开机自启 | `systemctl --user enable <name>` | `launchctl load -w <plist>`（跨重启持久化） |
| 登出后存活 | `loginctl enable-linger` | 不支持（登出即停止） |
| 崩溃重启 | `Restart=always` | `KeepAlive=true` |
| **System Mode** | | |
| unit 位置 | `/usr/lib/systemd/system/<name>.service` | `/Library/LaunchDaemons/<name>.plist` |
| 启动服务 | `sudo systemctl start <name>` | `sudo launchctl load <plist>`（`RunAtLoad=true` 立即启动） |
| 停止服务 | `sudo systemctl stop <name>` | `sudo launchctl unload <plist>` |
| 查看状态 | `systemctl is-active <name>` | `sudo launchctl print system/<name>`（或 `sudo launchctl list \| grep clashtui`） |
| 开机自启 | `sudo systemctl enable <name>` | `sudo launchctl load -w <plist>`（跨重启持久化） |
| 运行身份 | 专用用户（`mihomo` / `sing-box`） | `root`（system daemon） |
| TUN 权限 | Linux capabilities（`setcap`） | `sudo` / `root` 直接运行 |

关键差异：
- **启停与自启耦合**：`systemd` 的 `enable` 与 `start` 分离；`launchd` 因 plist 设 `RunAtLoad=true`，`load` 即启动，`load -w` 同时持久化自启，`unload` 停止并移除，`unload -w` 同时标记禁用。
- **登出行为**：`LaunchAgents` 在用户登出时全部停止且不可更改；`LaunchDaemons` 随系统启动，不受登录态影响。
- **TUN 权限**：macOS 无 `setcap` 机制，System 模式以 `root` 运行即可操作 `utun` 设备。

## 文件权限设计

macOS 与 Linux 共用 Unix 组权限模型：

| 项 | Linux | macOS |
|---|---|---|
| Core 目录所有者 | `mihomo:mihomo` / `sing-box:sing-box` | `root:admin` |
| 将用户加入组 | `gpasswd -a $USER mihomo` | 无需（macOS 用户默认属于 `admin` 组） |
| 目录 SGID + 组权限 | `chmod g+rwxs` | `chmod g+rwxs` |
| 配置文件权限 | `chown mihomo:mihomo` + `chmod g+r` | `chmod g+rw` |
| 启动时检测与修复 | 支持 | 支持（`macos.rs` 真实实现） |

System 模式下 Core 以 `root` 运行，普通用户通过 `admin` 组读写配置。启动时 ClashTui 检查 Core 目录的 SGID、组一致性与组写权限，不一致则通过 `sudo chmod g+s`、`sudo chown :<group>`、`sudo chmod g+w` 修复。

## Launchd Plist 配置

### 1. User Mode — `clashtui_mihomo.plist`

路径：`~/Library/LaunchAgents/clashtui_mihomo.plist`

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

### 2. User Mode — `clashtui_singbox.plist`

路径：`~/Library/LaunchAgents/clashtui_singbox.plist`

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

### 3. System Mode — `clashtui_mihomo.plist`

路径：`/Library/LaunchDaemons/clashtui_mihomo.plist`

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

### 4. System Mode — `clashtui_singbox.plist`

路径：`/Library/LaunchDaemons/clashtui_singbox.plist`

`clashtui singbox-darwin-run` 包装层的设计原因与行为：
- **弥补 macOS + `sing-box` CLI 的系统 DNS 缺口**：`sing-box` CLI 在 Linux（`resolvectl` + `ip rule dport 53`）和 Windows（Wintun 接口 DNS + WFP 端口 53 规则）会自动接管系统 DNS，`mihomo`（`metacubex/sing-tun v0.4.29+`）在 macOS 也已通过 `SCDynamicStoreAddTemporaryValue` 原生处理；但上游 `sing-box` CLI 在 macOS 故意不改系统 DNS（留给基于 `NetworkExtension` 的 GUI 客户端 SFM）。macOS 路由表不支持按端口策略路由，发往局域网网关（如 `192.168.x.1:53`）的 DNS 请求会走局域网直连路由绕过 `utun` 拿到污染 IP；同时 `sing-box` 1.11+ 已移除 `sniff_override_destination`，不会再用 SNI 覆写污染 IP，导致不开系统代理时连接失败。
- **不用 `service.sh` + `networksetup` 的原因**：开机自启由 `launchd` 直接拉起 plist，不经过 `service.sh`；且 `networksetup` 写入持久网络配置，崩溃或异常关机易残留断网、覆盖用户自定义 DNS，切换网卡后也会失效。
- **运行行为**：仅当 `config.json` 启用 TUN `auto_route`（`dns_mode` 非 `disabled` 且 `dns.servers` 存在非 `local` 上游）并检测到网卡 TUN 地址就绪后，通过 `SystemConfiguration`（`SCDynamicStoreAddTemporaryValue`）注册绑定进程 session 的临时补充解析器（`SupplementalMatchDomains = [""]`、`SupplementalMatchOrders = [1]`），同时向 `sing-box` 转发 `SIGHUP`/`SIGTERM`，并在 `SIGHUP` 时同步更新或撤销 DNS。未开 TUN 时不注册；进程退出、被强杀或关机时由 `configd` 自动移除，不修改持久网络配置。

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
