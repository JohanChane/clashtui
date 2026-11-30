# 文件树与分层职责

框架图索引（Excalidraw）：
- [overview_zh.excalidraw](overview_zh.excalidraw) — 全局分层、启动分流与 TUI 核心骨架总览
- [action_zh.excalidraw](action_zh.excalidraw) — TUI 按键优先级消费路由、跨线程异步回流通道与统一重绘
- [event_zh.excalidraw](event_zh.excalidraw) — TUI 页面生命周期、定时 `Tick` 与广播事件闭环
- [script_zh.excalidraw](script_zh.excalidraw) — 命令与外部脚本三层封装（TUI / CLI / `scripts` / `command`）
- [terminal_zh.excalidraw](terminal_zh.excalidraw) — 交互命令切出 TUI 的终端交接与四线程协调时序

## 分层与单向依赖

模块依赖严格自底向上，禁止反向引用：

`command` → `config` → `scripts` → `functions` → (`cli` | `tui` | `perms` | `darwin_dns`) → `main`

- **`command`**：纯跨平台子进程与进程组/Job 执行原语；不感知配置、核心、脚本或 UI。
- **`config`**：双核对称配置模型、目录定位与持久化；不执行外部命令、不读写交互终端、不引用 `tui`、不保存 API 运行态。
- **`scripts`**：`scripts.json` 校验、变量模板展开与动作协议，无全局静态状态；不直接请求 HTTP API 或读取全局 `CONFIG`。
- **`functions`**：无 UI 业务领域层（双核配置校验、按需重载与 CLI 脚本桥接、外部 HTTP 下载、Profile/Template 渲染落盘、本地 Clash REST API 客户端）。
- **`cli` / `tui` / `perms` / `darwin_dns`**：命令行子命令、TUI 交互运行时及平台权限/守护包装器，组装下层能力。
- **`main`**：启动编排（CLI 解析 → Config 初始化 → CLI 分派或权限自检 → TUI 运行 → 退出持久化）。

## `src/` 目录树

全仓统一采用 `foo.rs` + `foo/` 模块组织（不使用 `mod.rs`）：

```text
src/
├── main.rs                          # 启动编排：CLI 解析 → Config 初始化 → CLI 分派 / 权限自检 / TUI 运行
├── command.rs                       # 同步进程执行引擎（run / capture / inherit / signal_scope）
├── command/
│   ├── unix.rs                      # POSIX 进程组、tcsetpgrp 前台交接、信号与非阻塞管道
│   └── windows.rs                   # Win32 Job Object、挂起创建恢复、UAC Job 注入与命名管道
├── config.rs                        # 全局 Config（按 CoreType 对称访问路径/控制器/代理地址）与目录初始化
├── config/
│   ├── core.rs                      # CoreType、ConfigFile、MihomoOverride
│   ├── database.rs                  # ProfileManager（按 CoreType 分区隔离 CRUD；ProfileType 表征来源）
│   ├── singbox.rs                   # sing-box inbounds 解析与本地代理端口提取
│   └── fs.rs                        # 配置目录定位、atomic_write、load_save! 宏与文件名常量
├── scripts.rs                       # 脚本协议入口：内置动作 ID 常量与协议类型重导出
├── scripts/
│   ├── config.rs                    # scripts.json 读取与静态安全校验（防软链、作用域去重、语法检查）
│   ├── variables.rs                 # ScriptEnv 与单次非递归变量展开（9 个内置变量 + 回调按需查端口）
│   └── action.rs                    # ActionRequest/Result、菜单过滤、CommandSpec 组装与 status_core 协议解析
├── perms.rs                         # Unix 启动核心目录权限检测与交互式 sudo 修复
├── darwin_dns.rs                    # macOS launchd sing-box TUN DNS 守护包装器
├── functions.rs                     # 无 UI 业务领域入口
├── functions/
│   ├── core_check.rs                # 双核合并后配置语法校验（mihomo -t / sing-box check）
│   ├── service.rs                   # 双核按需重载状态机、代理端口探测与 CLI 脚本同步桥接
│   ├── http.rs                      # 外部订阅/资源 HTTP 下载、BasicAuth 与域名提取
│   ├── file.rs                      # Profile / Template 领域入口
│   ├── file/
│   │   ├── net_resource.rs          # 远程 provider 资源提取与并发拉取
│   │   ├── profile.rs               # Profile CRUD、导入、更新、双核统一配置渲染与原子落盘
│   │   ├── profile/
│   │   │   └── local.rs             # 本地 Profile 文件读写模型
│   │   ├── template.rs              # 模板占位符解析与展开入口
│   │   └── template/
│   │       ├── mihomo.rs            # Mihomo YAML 模板展开
│   │       └── singbox.rs           # sing-box JSON 模板展开
│   ├── restful.rs                   # 本地核心 Clash HTTP API 客户端（含 CORE_MISMATCH 守卫）
│   └── restful/
│       ├── types.rs                 # ClashConfig / Mode / LogLevel 等 API 数据模型
│       ├── core_detect.rs           # /version 核心类型识别
│       ├── proxies.rs               # 代理组/节点目录与并发测速（+ proxies/tests.rs）
│       └── utils.rs                 # HTTP 请求与认证辅助封装
├── cli.rs                           # Clap 命令行参数定义与早期退出转发
├── cli/
│   ├── handler.rs                   # profile / service / mode 子命令分派
│   ├── update.rs                    # GitHub Release 版本检查与二进制自更新
│   └── utils.rs                     # 版本号常量与 Shell 补全生成
├── tui.rs                           # TUI 初始化（键位、主题、raw mode）与恢复入口
└── tui/
    ├── app.rs                       # 50fps 主循环、按键优先路由、事件消费与命令完成归口
    ├── app/
    │   ├── actions.rs               # AppAction、全局快捷键动作与 Tab 切换目标
    │   ├── hub.rs                   # 7 个 Tab 容器与 CoreMonitor；投递 Init/Shown/Hidden 及广播
    │   └── tests.rs                 # 全局快捷键与 Tab 标题回归测试
    ├── commands.rs                  # 单任务槽后台调度器（持有 ScriptConfig）、抢占与输出展示归一化
    ├── term.rs                      # 终端独占租约协调器（Coordinator）、raw_mode 与 TerminalState
    ├── input.rs                     # 唯一 crossterm 读键线程（支持 pause/resume 交接握手）
    ├── signals.rs                   # TUI 信号作用域与 Unix SIGTSTP/SIGCONT 挂起恢复
    ├── monitor.rs                   # CoreMonitor 后台探测与双核服务/API 状态快照
    ├── event.rs                     # 生命周期与广播事件定义（CoreEvent / FileEvent / CoreStatus）
    ├── event/
    │   └── bus.rs                   # 全局无界事件通道（emit / Inbox）
    ├── ops.rs                       # 跨页面共享业务操作与副作用事件广播
    ├── page.rs                      # Page trait、Host 运行时（双任务集与固定延迟 Tick）与 Cx
    ├── page/
    │   └── split.rs                 # Split 双面板容器（双侧收事件，焦点侧收动作）
    ├── key.rs                       # key_map! 宏与键位编译入口
    ├── key/
    │   ├── config.rs                # keymap.yaml 配置结构与作用域反序列化
    │   ├── defaults.rs              # 单键/双键默认绑定构造器
    │   ├── matcher.rs               # 组合键状态机与前缀候选提示提取
    │   ├── notation.rs              # 按键记法解析与格式化
    │   ├── runtime.rs               # 编译后无冲突绑定查找表（Keymaps / Scope / Action）
    │   └── tests.rs                 # 键位解析、冲突拦截与匹配测试
    ├── popup.rs                     # 模态弹窗栈容器（PopUp）与 Msg 协议
    ├── popup/
    │   ├── builder.rs               # oneshot 异步弹窗构造器（MsgBuilder）
    │   ├── wrapper.rs               # 类型擦除弹窗实例包装与焦点切换
    │   ├── confirm.rs               # 确认与错误提示弹窗
    │   ├── input.rs                 # 文本输入弹窗
    │   └── fzf.rs                   # 模糊搜索列表弹窗
    ├── widget.rs                    # 辅助浮层组件入口
    ├── widget/
    │   ├── help.rs                  # 快捷键帮助面板
    │   └── which.rs                 # 双键前缀候选提示栏（Which-key）
    ├── theme.rs                     # 主题配色加载
    ├── utils.rs                     # 通用格式化工具（human_bytes）
    ├── tab.rs                       # TuiTab trait、tri! / newtype_tab! / enum_dispatch! 宏
    └── tab/
        ├── status.rs                # 核心运行状态与基础配置只读展示
        ├── files.rs                 # File 分栏 Tab（组合 Profile 与 Template 面板）
        ├── files/
        │   ├── profile.rs           # Profile 列表管理、校验（Check）与激活应用
        │   └── template.rs          # Template 列表管理与生成 Profile
        ├── proxies.rs               # Proxies Tab 入口
        ├── proxies/
        │   ├── content.rs           # 代理组状态、排序过滤与定时刷新
        │   ├── handlers.rs          # 节点切换与单点/整组测速动作
        │   ├── render.rs            # 折叠/展开视图与延迟着色渲染
        │   └── tree.rs              # 代理组链路树展开构建
        ├── connections.rs           # 活动连接监控、搜索排序与断开操作
        ├── logs.rs                  # WebSocket 实时日志流接收与环形缓冲展示
        ├── settings.rs              # 核心运行参数（端口、模式、TUN、日志级别）在线修改
        └── srvctl.rs                # 服务控制菜单（按当前核过滤 scripts.json）与核心切换
```

## 仓库配套目录

```text
contrib/
├── default_configs/                 # 默认 keymap.yaml、theme.yaml、双核 override 与 provider 模板
├── scripts/
│   ├── coresrvctrl/                 # systemd / openrc / launchd / windows 服务控制脚本与默认 scripts.json
│   ├── clipboard/                   # 跨平台剪贴板与 OSC52 脚本（copy.sh / copy.ps1）
│   └── files/                       # 默认文件编辑与目录打开脚本（open.sh / open.ps1）
├── templates/                       # Mihomo 与 sing-box 示例配置模板
└── themes/                          # 预设配色主题

installs/                            # Unix（install）与 Windows（install.ps1）安装部署脚本
tests/                               # 双核模板渲染、Profile 处理与 API 数据回归测试夹具
docs/                                # 用户文档、功能设计与 framework/ 架构图集
```
