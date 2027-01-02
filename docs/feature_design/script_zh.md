# 外部脚本（`scripts.json`）架构设计

## 设计动机与取舍

在 Rust 代码中直接维护跨平台外部交互（`systemd`/`openrc`/`launchd`/`nssm` 服务管理、Windows 注册表系统代理、`xdg-open`/`open`/Windows 文件打开与命令行转义、`wl-copy`/`xclip`/`pbcopy`/`osc52`/PowerShell 剪贴板）存在两个痛点：
1. **平台分支维护重**：各系统命令、权限模型、桌面环境与输出解析差异大，硬编码在 Rust 条件编译或编译期 feature 中难以维护和演进。
2. **用户环境难定制**：在无桌面 SSH 服务器、终端工具流（如 `nvim`、`yazi`）或自定义守护进程方案下，固定实现无法满足需求。

**设计决策**：将平台强相关逻辑统一下放到配置目录的 `scripts.json` 与外部脚本（Shell / PowerShell）。安装器在部署阶段按当前平台与 `scope` 写入默认脚本配置（`config.yaml` 的 `core_service` 仅保留 `service_name`）；Rust 侧退化为**平台中立的进程调度与动作协议层**，既减轻核心代码维护负担，又允许用户按自身平台自由改写脚本或扩展菜单。用户侧用法见[脚本指南](../script/overview_zh.md)，线程与通道模型见[框架文档](../framework/README_ZH.md)。

## 核心机制

- **固定协议 ID 与自定义动作共存**：内置协议 ID（`start_core`、`stop_core`、`restart_core`、`reload_core`、`status_core`、`copy`、`edit_file`、`open_dir`）供内部流程按契约调用（如 `status_core` 解析标准输出状态字）；凡声明 `label` 的动作（含用户自定义项）按当前 `core` 过滤后直接渲染进 `CoreSrvCtl` 菜单。每个动作还支持可选的 `refresh_core` 字段，默认仅核心生命周期动作在完成后刷新核心状态缓存。
- **`program` + 参数数组（不拼命令行字符串）**：动作定义为独立可执行文件与 `args` 数组，由 Rust 替换 `${root}`、`${service_name}`、`${path}` 等变量后逐项传参，从根源上规避 `%s` shell 字符串拼接引发的空格断裂与引号二次转义问题。
- **正交 `mode` / `output` 契约与单槽抢占**：
  - `mode: "background"`（默认）：后台运行并捕获输出（`stdin` 接 `null`，`copy` 例外接输入管道），用于状态查询、剪贴板、文件打开与 Windows 服务/系统代理，不阻塞界面。
  - `mode: "interactive"`：挂起 TUI 让出终端控制权（用于 `vim`、`yazi`、交互日志等），子进程退出后等待回车并恢复 TUI。
  - `mode: "auto"`（按需交互）：先以 `background` 模式后台运行；仅当子进程退出码为 `77`（需要交互认证）且标准输入为终端时，才借用终端以 `interactive` 模式重跑一次，且成功退出 `0` 时免等回车直接恢复 TUI（非零退出仍等待回车保留现场）。
  - `output` 默认为 `"error_only"`（成功静默、失败展示转义诊断），另支持 `"show"`（无论成功或失败均展示转义后的捕获输出，供用户阅读）、`"silent"` 与 `"raw_stdout"`（成功时将原始 `stdout` 不经转义直通宿主终端，目前用于 `copy` 转发 OSC 52 剪贴板控制序列）。
  - TUI 仅设单个任务槽：用户触发动作时自动取消在途的后台状态轮询，优先响应用户操作。
- **公共 Shell 库与环境变量注入**：执行所有脚本动作时无条件向子进程注入 `CLASHTUI_SCRIPT_DIR`（值与 `${root}` 一致）。Unix 提供同进程加载的 POSIX 库 `scripts/lib/clashtui.sh`（导出 `run_privileged`、`fail`、退出码 `77`、`require_installed`、`print_status`、`dispatch_service_op` 以及纯 POSIX 具名选项解析函数），无终端输入时执行 `LC_ALL=C sudo -n`，缺认证直接 `exit 77`，避免后台进程碰触 `/dev/tty` 挂起。
- **前置强校验与只读加载**：支持符号链接部署（如 dotfiles 管理工具）；在进入 TUI、执行 `clashtui service` 子命令，或通过 `clashtui profile select --name` / `clashtui profile update` 应用激活配置时强制校验 `scripts.json`（含双核 `status_core` 必填契约），缺失或格式错误立即给出清晰报错；运行时只读不写，绝不覆盖用户修改。

## 各平台默认脚本分工

| 平台 / 后端 | 服务控制脚本 | 系统代理 / 文件打开 / 剪贴板 |
|---|---|---|
| Linux（`systemd` / `openrc`） | `coresrvctrl/{systemd,openrc}/service.sh` + `lib/clashtui.sh`（`"mode": "auto"` + 默认 `"output": "error_only"`；写操作按需 `sudo`，状态查询不提权） | `files/open.sh`、`clipboard/copy.sh`（`"output": "raw_stdout"`） |
| macOS（`launchd`） | `coresrvctrl/launchd/service.sh` + `lib/clashtui.sh`（操作 `LaunchDaemons` / `LaunchAgents`，`"mode": "auto"` + 默认 `"output": "error_only"`） | `files/open.sh`、`clipboard/copy.sh`（`"output": "raw_stdout"`） |
| Windows（PowerShell + `nssm`） | `coresrvctrl/windows/service.ps1`（默认 `"mode": "background"` + `"output": "error_only"`，需提权时弹独立 UAC 窗口） | `coresrvctrl/windows/sysproxy.ps1`（`background` + `error_only`）、`files/open.ps1`（`Invoke-Item -LiteralPath`）、`clipboard/copy.ps1`（`"output": "raw_stdout"`） |

## 保留在 Rust 内的两处例外

以下两项因写入重试耦合或进程生命周期限制，未下放给 `scripts.json`：
1. **Unix 按需组权限检测与修复**（见 [layout_and_config_zh.md](layout_and_config_zh.md)）：直接在 Rust 写配置/缓存资源触发 `PermissionDenied` 的现场拦截，仅对受阻目标路径及至 `core.config_dir` 的祖先目录批量执行 `sudo` 修复（CLI 下确认、TUI 下通过 `TerminalClient` 临时交接终端）并原地重试写入。
2. **macOS `singbox-darwin-run` 服务包装器**（见 [platform_macos_zh.md](platform_macos_zh.md)）：需由 `launchd` 直接拉起并随守护进程生命周期持有 `SystemConfiguration` 临时 DNS 会话句柄，一次性外部脚本无法替代。
