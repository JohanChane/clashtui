# 文件树与分层职责

框架图集索引见 [README_ZH.md](README_ZH.md)。

## 分层与单向依赖

模块依赖严格自底向上，禁止反向引用（`tui/` 内部同样严格保持 DAG 拓扑无环）：

(`stdio` | `command`) → `config` → (`scripts` | `http`) → `api` → (`core_check` | `profile`) → (`perms` | `service`) → (`cli` | `tui` | `darwin_dns`) → `main`

- **`stdio`**：无策略标准流写入宏（`out!` / `outln!` / `errln!`，返回 `io::Result` 替代会 panic 的标准打印宏）与 `BrokenPipe` 判定；零内部依赖。
- **`command`**：纯跨平台同步进程执行与进程组/Job 原语；不感知配置、核心、脚本或 UI。
- **`config`**：双核对称配置模型（`"mihomo"` / `"sing-box"`）、路径一次归一化（`CONFIG_ROOT` 相对解析、`\\?\` 剥离）与持久化（`clashtui.db`）；不执行外部命令、不读写交互终端、不引用 `tui`。
- **`scripts`**：`scripts.json` 必填契约校验（双核 `status_core`、`ExecMode` / `OutputMode` / `refresh_core`）、变量模板展开与动作协议，无全局静态状态。
- **`api` / `http` / `core_check` / `profile` / `perms` / `service`**：纯同步无 UI 业务领域层（外部 HTTP 2xx 下载与线程池并发、本地 Clash REST API 客户端、双核配置语法校验、Profile/Template 渲染与订阅流量解析、按需精准修复 Unix 核心目录组权限、`switch_core` 与按需重载状态机），不依赖 `tokio`。
- **`cli` / `tui` / `darwin_dns`**：同步命令行子命令、单线程事件驱动 TUI 运行时及 macOS DNS 守护包装器（单线程 `current_thread` `tokio` 严格收敛在 `tui/` 内）。
- **`main`**：启动编排（CLI 解析 → Config 初始化 → 日志初始化 → CLI 分派或 `tui::run()` 前置校验 `scripts.json` / `keymap.yaml` / `theme.yaml`）与统一 `ExitCode` / `BrokenPipe` 出口兜底。

## `src/` 目录树

全仓统一采用 `foo.rs` + `foo/` 模块组织（不使用 `mod.rs`）：

```text
src/
├── main.rs                          # 启动编排、单一 ExitCode 出口、零外部依赖 UTC 日志时间戳与 umask
├── stdio.rs                         # 非 panic 标准流写入宏（out! / outln! / errln!）与 BrokenPipe 判定
├── command.rs                       # 同步进程执行引擎（CommandSpec / run / capture / signal_scope / format_error）
├── command/
│   ├── unix.rs                      # POSIX 进程组、tcsetpgrp 前台交接、唤醒管道、信号与非阻塞管道
│   ├── windows.rs                   # Win32 Job Object、挂起创建恢复、UAC Job 注入与命名管道
│   ├── win_cmdline.rs               # Windows CreateProcessW 命令行转义与环境块构造
│   └── tests.rs                     # 进程执行、管道截断、超时取消与信号守卫单测
├── config.rs                        # 全局 Config（按 CoreType 对称访问路径/控制器/代理地址与 http_timeout）与目录初始化
├── config/
│   ├── core.rs                      # CoreType、ConfigFile、MihomoOverride、SingboxOverride 与控制器 URL 归一化
│   ├── database.rs                  # ProfileManager（按 CoreType 隔离 CRUD、kind 序列化与原子写盘）
│   ├── singbox.rs                   # sing-box 1.12+ inbounds / TUN DNS 解析与本地代理端口提取
│   └── fs.rs                        # XDG 配置目录定位、相对路径解析、Windows verbatim 剥离与 atomic_write
├── scripts.rs                       # 脚本协议入口：内置动作 ID 常量与协议类型重导出
├── scripts/
│   ├── config.rs                    # scripts.json 读取与静态校验（强制双核 status_core，支持软链部署）
│   ├── variables.rs                 # ScriptEnv 与单次非递归变量展开（9 个内置变量 + 回调按需查端口）
│   ├── action.rs                    # ActionRequest/Result、菜单过滤、forward_completed_output 与 status_core 协议解析
│   └── shell_tests.rs               # Unix contrib/scripts/**/*.sh 提权协议、具名参数与服务调度契约测试
├── perms.rs                         # Unix 写失败（PermissionDenied）时目标路径组权限检测与批量 sudo 修复
├── darwin_dns.rs                    # macOS launchd sing-box TUN DNS 守护包装器（clashtui singbox-darwin-run）
├── api.rs                           # 同步本地核心 Clash REST API 客户端（强制 HTTP 2xx）
├── api/
│   ├── types.rs                     # ClashConfig / LogLevel / TunStack 等 API 数据模型
│   ├── connection.rs                # 活动连接拉取与单条/全部连接断开
│   ├── core_detect.rs               # /version 核心类型识别与 ensure_core_matches 异核守卫
│   ├── proxies.rs                   # 代理组/节点目录与测速（+ proxies/tests.rs）
│   └── utils.rs                     # 同步 HTTP 请求、2xx 状态校验与 Bearer 认证封装
├── http.rs                          # 同步外部订阅/资源 HTTP 2xx 下载、parallel_map 并发与域名提取
├── core_check.rs                    # 双核合并后配置语法校验（mihomo -t / sing-box check）
├── profile.rs                       # Profile CRUD、导入更新与双核递归深合并渲染
├── profile/
│   ├── net_resource.rs              # 双核远程资源提取（Yaml/Json/Binary 校验）与并行拉取
│   ├── traffic.rs                   # subscription-userinfo 流量头解析、并发查询与字节单位格式化
│   ├── template.rs                  # 模板占位符解析与双核统一展开入口
│   └── template/
│       ├── mihomo.rs                # Mihomo YAML 模板展开
│       └── singbox.rs               # sing-box JSON 模板展开与订阅节点消歧
├── service.rs                       # 双核切换（switch_core）、按需重载状态机、代理端口探测与 CLI 脚本同步桥接
├── cli.rs                           # Clap 命令行参数定义与早期退出转发
├── cli/
│   ├── handler.rs                   # profile / service (start|stop|restart|reload|status) / mode 同步子命令分派
│   └── utils.rs                     # 版本号常量与 Shell 补全生成
├── test_support.rs                  # #[cfg(test)] 共享临时目录守卫、Fixture 读取、退出码与单线程 block_on 辅助
├── tui.rs                           # tui::run() 前置配置校验入口与测试辅助
└── tui/
    ├── theme.rs                     # 强类型 Theme 结构（deny_unknown_fields + OnceLock）与默认主题加载
    ├── input.rs                     # 独立 std::thread 读键线程（保留 Unix TtyGuard 与暂停排空握手）
    ├── key.rs                       # 泛型按键引擎入口（Key / KeySequence / DefaultBindings<A>）
    ├── key/
    │   ├── config.rs                # keymap.yaml 配置结构、file.{profile,template} 解析与覆盖合并
    │   ├── matcher.rs               # 单作用域组合键状态机与前缀候选查询
    │   ├── notation.rs              # 按键记法解析、格式化与可打印符号 Shift 归一化
    │   ├── runtime.rs               # 泛型无冲突绑定查找表（Keymaps<A> / Scope）
    │   └── tests.rs                 # 按键引擎记法、冲突检测与组合键匹配单测
    ├── event.rs                     # 底层零反向依赖事件与跨线程消息总线（UiBus / UiTx / UiRx / UiMsg）
    ├── popup.rs                     # 模态弹窗栈容器（PopUp）、MsgBuilder 与类型擦除包装
    ├── popup/
    │   ├── confirm.rs               # 确认与错误提示弹窗
    │   ├── input.rs                 # 文本输入弹窗（CJK 游标与修饰键拦截）
    │   ├── select.rs                # 标准模态列表选择弹窗（SelectPopup）
    │   └── fzf.rs                   # 内置模糊搜索列表弹窗
    ├── term.rs                      # TerminalSession、raw mode 进入/恢复、终端断连判定与 CancelToken
    ├── term/
    │   ├── sync.rs                  # SyncTerminal（?2026h/?2026l 原子刷屏与安全非 panic 析构）
    │   ├── handoff.rs               # Coordinator、TerminalClient 外部租约、ExternalModeGuard 与 Unix 前台挂起恢复
    │   └── tests.rs                 # 原子刷屏、终端交接租约、挂起门控与断连错误分类单测
    ├── signals.rs                   # OS 信号回调直投 UiTx::signal 与 Unix SIGTSTP/SIGCONT 同步挂起恢复
    ├── monitor.rs                   # CoreMonitor 后台探测、MonitorView 只读快照与离线真 0Hz 策略
    ├── commands.rs                  # 单任务槽后台调度器（状态轮询抢占与事件唤醒退出）
    ├── page.rs                      # Page trait、Host 运行时与 EventCx / ActionCx（spawn / spawn_task）
    ├── widget/
    │   ├── filter.rs                # FilteredList<K> 共享过滤/游标/Fzf 组件与大小写不敏感 Filter
    │   ├── footer.rs                # 统一框体底栏徽章与局部左下通知（render_notice）
    │   ├── help.rs                  # 快捷键帮助面板
    │   └── which.rs                 # 双键前缀候选提示栏（Which-key）
    ├── tab.rs                       # 直接持有各页面的 enum Tab 分发层
    ├── tab/
    │   ├── status.rs                # 核心运行状态与基础配置只读展示（带 sing-box inbound 缓存）
    │   ├── files.rs                 # File 双面板 Tab（组合 Profile 与 Template）
    │   ├── files/
    │   │   ├── profile.rs           # Profile 列表管理、流量弹窗、校验与一键全部更新（U）
    │   │   └── template.rs          # Template 列表管理与生成 Profile
    │   ├── proxies.rs               # Proxies Tab 入口与平铺动作定义
    │   ├── proxies/
    │   │   ├── content.rs           # 代理组状态、FilteredList 过滤与排序
    │   │   ├── handlers.rs          # 节点切换与单点/整组测速动作
    │   │   ├── render.rs            # 折叠/展开视图、底栏状态与延迟着色渲染
    │   │   └── tree.rs              # 代理组链路树展开构建
    │   ├── connections.rs           # 活动连接监控、FilteredList 过滤、正反序排序与断开操作
    │   ├── logs.rs                  # VecDeque 日志缓冲与按需懒启动 WebSocket 日志线程（经 UiMsg::Logs 投递）
    │   ├── settings.rs              # 运行中内核参数在线修改与内联错误展示
    │   └── srvctl.rs                # 服务控制菜单与双核状态展示
    ├── app.rs                       # 事件驱动空闲 0Hz 重绘主循环、tabs: [Tab; 7] 容器与底栏通知
    └── app/
        ├── actions.rs               # 顶层平铺 AppAction / Action 汇总枚举与 8 作用域 Keymaps 装配
        ├── keymap_tests.rs          # 全应用 8 作用域键位装配与 default_keymap.yaml 权威对账单测
        └── tests.rs                 # 纯内存注入探针监控唤醒、切核与终端事件批处理测试
```

## 仓库配套目录

```text
contrib/
├── default_configs/                 # default_keymap.yaml、双核 override（含 no_tun）与 provider 模板
├── scripts/
│   ├── unix.json / windows.json     # 各平台默认 scripts.json 模板
│   ├── lib/clashtui.sh              # Unix 公共 POSIX Shell 库（提权协议、具名参数解析与服务调度）
│   ├── coresrvctrl/                 # systemd / openrc / launchd / windows 服务控制脚本
│   ├── clipboard/                   # 跨平台剪贴板与 OSC52 脚本（copy.sh / copy.ps1）
│   └── files/                       # 默认文件编辑与目录打开脚本（open.sh / open.ps1）
├── templates/                       # Mihomo（generic_tpl*.yaml）与 sing-box 1.12+（v1.12-tun_*_tpl.json）配置模板
└── themes/                          # 可选语义主题库（default、ansi、classic、dracula、gruvbox_dark、catppuccin_latte）

installs/                            # Unix（install）与 Windows（install.ps1）安装/升级/卸载脚本
tests/                               # 安装器（installer.rs + installer/）、终端挂断与管道关闭（pty_hangup.rs）集成测试及模板/Profile/API 夹具
docs/                                # 用户文档、功能设计与 framework/ 架构图集
```
