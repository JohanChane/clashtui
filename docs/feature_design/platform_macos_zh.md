# Support macOS

## macOS Core 文件结构 (launchd)

ClashTui Core 的文件结构设计 (e.g. `/usr/local/opt/clashtui`):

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

launchd plist (独立存放):
  User Mode:   ~/Library/LaunchAgents/clashtui_mihomo.plist
               ~/Library/LaunchAgents/clashtui_singbox.plist
  System Mode: /Library/LaunchDaemons/clashtui_mihomo.plist
               /Library/LaunchDaemons/clashtui_singbox.plist
```

user mode 的 ClashTui Core 的默认路径是 `~/.local/clashtui`。和 Linux 一样。

## systemd vs launchd 对比

| 操作          | Linux (systemd)                          | macOS (launchd)                                    |
|---------------|------------------------------------------|----------------------------------------------------|
| **User Mode** |                                          |                                                    |
| unit 位置     | `~/.config/systemd/user/<name>.service`  | `~/Library/LaunchAgents/<name>.plist`              |
| 启动服务      | `systemctl --user start <name>`          | `launchctl load <plist>` (RunAtLoad 自动启动)       |
| 停止服务      | `systemctl --user stop <name>`           | `launchctl unload <plist>`                         |
| 查看状态      | `systemctl --user is-active <name>`      | `launchctl print gui/$UID/<name>`                  |
| 开机自启      | `systemctl --user enable <name>`         | `launchctl load -w <plist>` (跨重启持久化)          |
| 登出后存活    | `loginctl enable-linger` (支持)           | 不支持 (登出即停止)                                  |
| 崩溃重启      | `systemd service Restart=always`         | plist `KeepAlive=true`                             |
| **System Mode** |                                        |                                                    |
| unit 位置     | `/usr/lib/systemd/system/<name>.service` | `/Library/LaunchDaemons/<name>.plist`              |
| 启动服务      | `sudo systemctl start <name>`            | `sudo launchctl load <plist>` (RunAtLoad 自动启动)  |
| 停止服务      | `sudo systemctl stop <name>`             | `sudo launchctl unload <plist>`                    |
| 查看状态      | `systemctl is-active <name>`             | `sudo launchctl print system/<name>`               |
| 开机自启      | `sudo systemctl enable <name>`           | `sudo launchctl load -w <plist>` (跨重启持久化)     |
| 运行身份      | 专用用户 (mihomo / sing-box)              | root (launchd system daemon)                       |
| TUN 权限      | Linux capabilities (setcap)              | sudo / root 直接运行                                |

关键差异:
- **enable/disable 概念**: systemd 的 `enable` 只设开机自启，`start` 立即启动。launchd 的 `load` 启动服务 (因 plist 中 `RunAtLoad=true`)，`load -w` 同时持久化开机自启。`unload` 停止并从 launchd 移除。`unload -w` 同时标记为禁用。
- **登出行为**: launchd 的 `LaunchAgents` 在用户登出时全部停止，无法通过配置改变。`LaunchDaemons` (system mode) 在 boot 时启动，不受登入/登出影响。
- **TUN 权限**: Linux 用 `setcap` 给二进制加 capability，以非 root 用户运行 TUN。macOS 无此机制，system mode 以 root 运行即可使用 utun 设备。

所以 ClashTui services 在 macOS 下的命令如下:

```sh
# 立即启动 (system mode)
sudo launchctl load /Library/LaunchDaemons/clashtui_mihomo.plist
sudo launchctl load /Library/LaunchDaemons/clashtui_singbox.plist

# 启动 + 开机自启
sudo launchctl load -w /Library/LaunchDaemons/clashtui_mihomo.plist
sudo launchctl load -w /Library/LaunchDaemons/clashtui_singbox.plist

# 停止
sudo launchctl unload /Library/LaunchDaemons/clashtui_mihomo.plist
sudo launchctl unload /Library/LaunchDaemons/clashtui_singbox.plist

# 查看状态
sudo launchctl list | grep clashtui

# User mode (无需 sudo)
launchctl load ~/Library/LaunchAgents/clashtui_mihomo.plist
launchctl unload ~/Library/LaunchAgents/clashtui_mihomo.plist
launchctl load -w ~/Library/LaunchAgents/clashtui_mihomo.plist
```

> `load` 因 plist 中 `RunAtLoad=true`，加载即立即启动服务。
> `load -w` 额外持久化开机自启，重启后自动运行。

## macOS 文件权限

macOS 与 Linux 统一使用 Unix 组权限管理 Core 文件:

| 项 | Linux | macOS |
|---|---|---|
| Core 目录所有者 | `mihomo:mihomo` / `sing-box:sing-box` | `root:admin` |
| 添加用户到组 | `gpasswd -a $USER mihomo` | 不需要 (macOS 用户默认在 `admin` 组) |
| 目录 SGID + group rwx | `chmod g+rwxs` | `chmod g+rwxs` (相同) |
| 配置文件权限 | `chown mihomo:mihomo` + `chmod g+r` | `chmod g+rw` |
| 启动时权限检测修复 | ✅ | ✅ (从 `macos.rs` 桩函数改为真实实现) |

原理: macOS system mode 下 Core 服务以 root 运行 (TUN 需要), 普通用户通过 `admin` 组获取文件读写权限。启动时 ClashTui 检测 Core 目录的 SGID、group 一致性、group 可写性, 不一致则通过 `sudo chmod g+s` / `sudo chown :<group>` / `sudo chmod g+w` 修复。

## 1. User Mode — clashtui_mihomo.plist

路径: `~/Library/LaunchAgents/clashtui_mihomo.plist`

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

## 2. User Mode — clashtui_singbox.plist

路径: `~/Library/LaunchAgents/clashtui_singbox.plist`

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

## 3. System Mode — clashtui_mihomo.plist

路径: `/Library/LaunchDaemons/clashtui_mihomo.plist`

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

## 4. System Mode — clashtui_singbox.plist

路径: `/Library/LaunchDaemons/clashtui_singbox.plist`

**为什么需要 `clashtui singbox-darwin-run` 包装层**：
- **仅 macOS + `sing-box` CLI 存在系统 DNS 缺口**：`sing-box` CLI 在 Linux 通过 `resolvectl` 与 `ip rule dport 53`、在 Windows 通过 Wintun 接口 DNS 与 WFP 规则自动接管 DNS；`mihomo`（`metacubex/sing-tun v0.4.29+`）在 macOS 也已通过 `SCDynamicStoreAddTemporaryValue` 原生处理。上游 `sing-box` CLI 在 macOS 故意不修改系统 DNS（将此能力留给使用 Apple `NetworkExtension` 的 GUI 客户端 SFM），而 macOS 路由表不支持按端口策略路由，发往局域网网关（如 `192.168.x.1:53`）的 DNS 请求会按局域网直连路由绕过 `utun` 拿到污染 IP；同时 `sing-box` 1.11+ 已移除 `sniff_override_destination`，不会用 SNI 覆写污染 IP，导致不开系统代理时连接失败。
- **为什么放在 `launchd` 包装进程而不是 `service.sh` + `networksetup`**：开机自启由 `launchd` 直接拉起 plist，不经过 `service.sh`；且 `networksetup` 写入持久网络配置，进程崩溃或异常关机时容易残留断网、覆盖用户自定义 DNS，切换网卡后也会失效。
- **实现行为**：`clashtui singbox-darwin-run` 仅在 `config.json` 启用 TUN `auto_route`（`dns_mode` 非 `disabled` 且存在非 `local` 上游 `dns.servers`）并检测到 TUN 地址就绪后，通过 macOS `SystemConfiguration`（`SCDynamicStoreAddTemporaryValue`）注册绑定到进程 session 的临时补充解析器（`SupplementalMatchDomains = [""]`、`SupplementalMatchOrders = [1]`），同时向 `sing-box` 转发 `SIGHUP`/`SIGTERM` 并在 `SIGHUP` 时同步更新或撤销 DNS。不开 TUN 时不注册；进程退出、被强杀或关机时由 `configd` 自动移除，不修改任何持久网络设置。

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
