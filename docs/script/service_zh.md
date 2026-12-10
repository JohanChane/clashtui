# 核心服务与自定义菜单

相关阅读：[快速上手](overview_zh.md) · [编辑文件与剪贴板](files_clipboard_zh.md) · [配置字段与脚本参考](reference_zh.md)

按 `7` 进入 `CoreSrvCtl` 页面，里面列出的服务操作菜单就来自 `CONFIG_ROOT/scripts.json`。全局重启核心快捷键、切换配置时的自动重载、以及命令行 `clashtui service` 子命令也共用这份配置。

## 菜单是怎么生成的

`scripts.json` 的 `actions` 列表里，每条动作按以下规则决定是否出现在 `CoreSrvCtl` 菜单中：

- **写了 `label`（菜单名称）**：按文件里的先后顺序显示在菜单中。
- **没写 `label`（或设为 `null`）**：不在菜单里显示，但仍然能被快捷键、命令行或后台自动调用（例如默认配置隐藏了 `restart_core`、`reload_core`、`status_core`）。
- **保留动作除外**：`status_core`、`copy`、`edit_file`、`open_dir` 均属于内部保留动作，不允许填写 `label`，不会出现在菜单中。

## 内置服务动作说明

Clashtui 通过固定的 `id` 识别以下内置服务动作（如果你从 `scripts.json` 里删掉某一项，对应功能会提示不支持）：

| 动作 `id` | 用途与规则 |
| --- | --- |
| `start_core` | 启动核心服务。已在运行算成功；服务未安装则报错。 |
| `stop_core` | 停止核心服务。已停止或确认未安装都算成功。 |
| `restart_core` | 重启核心服务（供全局快捷键和命令行 `clashtui service restart` 调用）。服务已停止时会直接启动；未安装则报错。 |
| `reload_core` | 在线重载运行中的服务配置（切换或更新激活配置时对 `sing-box` 自动调用；Mihomo 直接走 API 重载）。服务未运行时跳过且算成功；未安装则报错。 |
| `status_core` | **必需**：后台查询服务运行状态，驱动首页状态判断与 `CoreSrvCtl` 底栏显示。必须同时覆盖 `mihomo` 与 `sing-box`（缺失时启动直接报错）；查询报错或超时显示 `unknown`，原因记录到 `CONFIG_ROOT/clashtui.log`。 |
| `enable_autostart_core` | 开启开机（或登录）自启。只改自启设置，**不会立即启动服务**；要求服务已安装，重复开启也算成功。 |
| `disable_autostart_core` | 关闭开机（或登录）自启。只改自启设置，**不会立即停止服务**；要求服务已安装，重复关闭也算成功。 |

Windows 默认配置还额外提供 4 个菜单项：
- `install_core` / `uninstall_core`：安装 / 卸载核心系统服务
- `enable_system_proxy` / `disable_system_proxy`：开启 / 关闭当前 Windows 用户的系统代理

## 在菜单里添加你自己的命令

你可以在 `scripts.json` 的 `actions` 数组里直接加新条目，无需修改程序本身。只要起一个不重复的 `id`（小写字母开头，仅含小写字母、数字、`_`、`-`）并填上 `label`，重启 Clashtui 后就会出现在菜单中。

### 示例：添加一个“查看核心服务日志”菜单项

```json
{
  "id": "view_core_journal",
  "label": "查看服务日志",
  "cmd": {
    "program": "journalctl",
    "args": ["-u", "${service_name}", "-n", "100", "--no-pager"],
    "mode": "interactive"
  }
}
```

### 只对指定核心显示（`cores`）

如果某个命令只适用于 Mihomo 或只适用于 sing-box，可以加上 `"cores"` 字段：
- 只对 Mihomo 生效：`"cores": ["mihomo"]`
- 只对 sing-box 生效：`"cores": ["sing-box"]`
- 不写 `"cores"`：两个核心共用。

如果你需要让同一个动作（如 `start_core`）在两个核心下跑不同的命令，可以写两条同 `id` 的配置，分别指定 `"cores": ["mihomo"]` 和 `"cores": ["sing-box"]`。注意两者的核心范围不能重叠——不能一条不写 `cores`（代表两核通用），另一条又写 `["sing-box"]` 去覆盖它。

## 执行画面与管理员权限（`sudo` / UAC）

### 终端切换与按键
- **Linux / macOS 默认服务动作（`"mode": "auto"` + 默认 `"output": "error_only"`）**：优先留在 TUI 内后台执行。处于 `user` 模式、目标状态已满足、命中免密规则或在 `sudo` 凭据缓存有效期内时，会直接静默完成，不切出界面也不展示输出。仅在真正需要输入密码或 Touch ID 等交互认证时，才会暂时切出界面、先打印 `<core>: <id>` 提示来源再交给 `sudo`；认证并执行成功后自动回到 TUI，**无需多按一次回车**；若执行失败，则保留输出并等待按一次回车（Enter）再返回。
- **Windows 默认服务与系统代理动作（默认 `"mode": "background"` + `"output": "error_only"`）**：直接在后台运行，不切出 TUI；需要提权时由系统弹出独立的 UAC 窗口，失败时在界面中展示报错诊断。
- **显式交互动作（`"mode": "interactive"`，如日志查看器、`nvim`）**：每次都会暂时让出终端屏幕，命令结束后按一次回车键（Enter）返回 Clashtui（命令行模式下不额外等待回车）。
- 命令运行过程中，按 **`Ctrl-C`** 可随时中断当前命令。

### Linux / macOS 的 `sudo` 权限规则
- **按需提权**：默认脚本只在系统级服务（`system`）执行写操作（启动、停止、改自启等）时调用 `sudo`。用户级服务（`user`）从不使用 `sudo`；如果已经用 `root` 身份运行也不会重复调用 `sudo`。
- **查状态不输密码**：`systemd`、`OpenRC`、`launchd` 下的状态检测（`status_core`）都不使用 `sudo`，不会在后台莫名弹出密码提示。
- **密码缓存**：是否需要重复输密码完全由系统 `sudo` 决定。在同一个终端会话有效期内通常免输；如果你的系统开启了按进程隔离的 `sudo` 策略（`tty_tickets` / `ppid`），每次运行新脚本可能都需要输一次密码。Clashtui 不会保存密码、不会后台续期，也不会修改 `sudoers`。如果你在 `sudoers` 配置了免密码规则，请确保规则匹配脚本里实际执行的命令。

### Windows 的 UAC 权限规则
- 安装核心服务时（一次 UAC 确认）会自动为当前用户授予该服务的启停权限，此后日常启动、停止、重启与切换配置重载（`reload_core`）均无需再弹 UAC（旧版已安装服务若尚未写入该权限，首次启停会自动回退 UAC，重新执行一次“Install Core Service”即可原地补齐）。
- 安装、卸载服务和开关开机自启仍需弹出系统 UAC 确认框；点击取消或拒绝则本次操作按失败处理。
- 开启和关闭系统代理只修改当前登录用户的设置，不需要管理员权限，也不会弹出 UAC。

## 各系统默认脚本的细节差异

- **Linux (systemd)**：开启/关闭自启只改开机设置（不带 `--now`）；用户级服务（`user`）不会自动为你开启 `loginctl enable-linger`。服务运行中触发 `reload_core` 时执行 `systemctl reload`（发送 `SIGHUP`）。
- **Linux (OpenRC)**：用户级模式（`user`）的所有操作都会带上 `--user`，要求系统 OpenRC 版本支持用户服务且存在环境变量 `XDG_RUNTIME_DIR`；自启设置只修改 `default` 运行级别。运行中重载执行 `rc-service <服务名> reload`。
- **macOS (launchd)**：手动启动和重启使用 `launchctl load -F`（即使关闭了自启也能正常手动启动，且不改动原有的自启开关），停止与卸载使用 `launchctl bootout`，登录或开机自启使用 `launchctl enable` / `disable`。服务状态以当前用户权限读取域和 `plist`，无权限读取时会记为状态查询错误。运行中重载发送 `launchctl kill SIGHUP`。
- **Windows (NSSM)**：通过 NSSM 注册并托管核心服务，通过系统服务管理器（SCM / `.NET ServiceController`）查询状态并执行启停与重载（由于 Windows 没有 `SIGHUP` 信号，`reload_core` 在服务运行时通过 SCM 重启服务）。新安装的服务默认设为“手动启动”，开关自启会在“自动启动”与“手动启动”之间切换。自带的 `.ps1` 脚本文件以 UTF-8 BOM 保存，但输出的状态文本不带 BOM；若系统组策略（Group Policy）禁止运行 PowerShell 脚本，默认参数里的 `-ExecutionPolicy Bypass` 无法绕过组策略限制。
- **Windows 系统代理**：修改当前用户的系统代理注册表项（`HKCU`）并通知系统刷新；开启代理时会自动查询并填入当前核心的本地代理端口（`${proxy_port}`），关闭代理时不需要核心在线也能正常关闭。
