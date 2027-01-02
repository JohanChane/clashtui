# macOS 平台设计

## 目录与 `launchd` 布局

System 模式默认安装于 `/usr/local/opt/clashtui`（若 `/usr/local/bin/clashtui` 未占用则建立软链接 `/usr/local/bin/clashtui -> /usr/local/opt/clashtui/bin/clashtui`），User 模式默认安装于 `~/.local/clashtui`（与 Linux 一致）：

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

launchd plist（独立存放）：
  User Mode:   ~/Library/LaunchAgents/clashtui_{mihomo,singbox}.plist
  System Mode: /Library/LaunchDaemons/clashtui_{mihomo,singbox}.plist
```

## `launchd` 服务与权限要点

服务动作由 `scripts/coresrvctrl/launchd/service.sh` 驱动（脚本架构见 [script_zh.md](script_zh.md)），macOS 专属约束如下：
- **启停与自启分离**：plist 配置 `RunAtLoad=true`、`KeepAlive=true` 与默认 `<key>Disabled</key><true/>`（安装后默认不开机自启）。手动启动/重启使用 `launchctl load -F <plist>`（即使服务处于 disabled 状态也能正常启动，且不改写开机自启开关），停止与卸载使用 `launchctl bootout <domain>/<name>`；开关开机/登录自启则独立使用 `launchctl enable` / `launchctl disable`（不立即启停服务）。状态通过 `launchctl print gui/$UID/<name>`（User）或 `launchctl print system/<name>`（System）只读查询，无需提权。
- **登出行为与 TUN 权限**：`LaunchAgents` 在用户登出时必然停止；`LaunchDaemons` 随系统启动且以 `root` 运行。macOS 没有 Linux `setcap` 机制，使用 TUN（`utun` 设备）必须采用 System 模式以 `root` 运行。
- **Unix 组权限差异**：复用与 Linux 相同的 SGID 组权限与按需检测修复机制（见 [layout_and_config_zh.md](layout_and_config_zh.md)），唯一差别在于用户组——Linux 使用专用组（`mihomo` / `sing-box`）需手动将用户加组；macOS System 模式 Core 目录归属 `root:admin`，而桌面用户默认已在 `admin` 组，无需额外加组即可读写配置。
- **不落盘核心日志**：plist 不配置 `StandardOutPath` / `StandardErrorPath`，由 `launchd` 默认将标准输出/错误重定向至 `/dev/null`，避免日志文件长期无限增长；查看实时核心日志请使用 ClashTui 的 Logs 页。

## `sing-box` TUN DNS 包装器（`singbox-darwin-run`）

### 问题场景：上游 `sing-box` CLI 在 macOS 不接管系统 DNS

- `sing-box` CLI 在 Linux（`resolvectl` + `ip rule dport 53`）与 Windows（Wintun 接口 DNS + WFP 端口 53 规则）会自动配置系统 DNS，`mihomo`（`metacubex/sing-tun v0.4.29+`）在 macOS 也已通过 `SCDynamicStoreAddTemporaryValue` 原生处理；唯独上游 `sing-box` CLI 在 macOS 故意跳过系统 DNS 设置（将该能力留给基于 Apple `NetworkExtension` 的 GUI 客户端 SFM）。
- macOS 路由表不支持按端口策略路由：当系统默认 DNS 为局域网网关（如 `192.168.x.1:53`）时，DNS 请求会命中更具体的局域网直连路由绕过 `utun`，拿到污染 IP；同时 `sing-box` 1.11+ 已移除 `sniff_override_destination`，不再用 TLS SNI 覆写目标污染 IP，导致不开系统代理时连接失败。

### 设计取舍：为何用 `launchd` 包装进程而非 `service.sh` + `networksetup`

- 开机自启由 `launchd` 直接拉起 plist，完全不经过 `service.sh` 一次性脚本。
- `networksetup` 直接覆写系统持久网络偏好设置：一旦进程崩溃或异常断电关机，极易残留失效 DNS 导致断网、覆盖用户自定义 DNS，且在 Wi-Fi / 有线网卡切换时会失效。

### 包装进程行为

System 模式的 `clashtui_singbox.plist` 通过隐藏子命令 `clashtui singbox-darwin-run` 拉起并监管 `sing-box`（`src/darwin_dns.rs`）：
- **按需激活**：仅当 `config.json` 启用 TUN `auto_route`（`dns_mode` 非 `disabled` 且 `dns.servers` 含至少一个非 `local` 上游）并检测到网卡 TUN 地址就绪后，调用 macOS `SystemConfiguration`（`SCDynamicStoreAddTemporaryValue`）注册绑定到当前进程 session 的临时补充解析器（`SupplementalMatchDomains = [""]`、`SupplementalMatchOrders = [1]`）。未开 TUN 时不做任何注册。
- **信号转发与自动清理**：向子进程 `sing-box` 转发 `SIGHUP` 与 `SIGTERM`，收到 `SIGHUP` 重载配置时同步更新或撤销临时 DNS；当包装进程退出、被强杀或系统关机时，macOS `configd` 会自动销毁该临时键，不触碰任何持久网络配置。

## Launchd Plist 示例

常规服务配置（以 System 模式 `/Library/LaunchDaemons/clashtui_mihomo.plist` 为例；User 模式仅路径改为 `~/Library/LaunchAgents/` 与 `~/.local/clashtui`）：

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

System 模式 `/Library/LaunchDaemons/clashtui_singbox.plist` 通过 `singbox-darwin-run` 包装启动（User 模式无 TUN 权限，直接运行 `sing-box` 无需该包装层）：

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
