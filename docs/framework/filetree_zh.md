# 文件树与分层职责

框架图集索引见 [README_ZH.md](README_ZH.md)。

## 分层与单向依赖

模块依赖严格自底向上，禁止反向引用：

`command` → `config` → `scripts` → `functions` → (`cli` | `tui` | `perms` | `darwin_dns`) → `main`

- **`command`**：纯跨平台同步进程执行与进程组/Job 原语；不感知配置、核心、脚本或 UI。
- **`config`**：双核对称配置模型、路径归一化（`CONFIG_ROOT` 相对解析、`\\?\` 剥离）与持久化；不执行外部命令、不读写交互终端、不引用 `tui`、不保存 API 运行态。
- **`scripts`**：`scripts.json` 正交契约校验（`mode` / `output` / `refresh_core`）、变量模板展开与动作协议，无全局静态状态；不直接请求 HTTP API 或读取全局 `CONFIG`。
- **`functions`**：纯同步无 UI 业务领域层（双核配置校验、`switch_core` 与按需重载状态机、外部 HTTP 2xx 下载与线程池并发、Profile/Template 渲染落盘、本地 Clash REST API 客户端），不依赖 `tokio`。
- **`cli` / `tui` / `perms` / `darwin_dns`**：同步命令行子命令、单通道事件驱动 TUI 运行时及平台权限/守护包装器，组装下层能力（`tokio` 严格收敛在 `tui/` 内）。
- **`main`**：启动编排（CLI 解析 → Config 初始化 → CLI 分派或权限自检 → `tui::run()` → 退出持久化）。

## `src/` 目录树

全仓统一采用 `foo.rs` + `foo/` 模块组织（不使用 `mod.rs`）：

```text
src/
├── main.rs                          # 启动编排：CLI 解析 → Config 初始化 → CLI 分派 / 权限自检 / tui::run()
├── command.rs                       # 同步进程执行引擎（CommandSpec / run / capture / inherit / signal_scope / format_error）
├── command/
│   ├── unix.rs                      # POSIX 进程组、tcsetpgrp 前台交接、信号与非阻塞管道
│   ├── windows.rs                   # Win32 Job Object、挂起创建恢复、UAC Job 注入与命名管道
│   ├── win_cmdline.rs               # Windows CreateProcessW 命令行转义与环境块构造
│   └── tests.rs                     # 进程执行、管道截断、超时取消与信号守卫单测
├── config.rs                        # 全局 Config（按 CoreType 对称访问路径/控制器/代理地址与 http_timeout）与目录初始化
├── config/
│   ├── core.rs                      # CoreType、ConfigFile、MihomoOverride 与双核控制器 URL 归一化
│   ├── database.rs                  # ProfileManager（私有数据封装、按 CoreType 隔离 CRUD、原子写盘）
│   ├── singbox.rs                   # sing-box inbounds 解析与本地代理端口提取
│   └── fs.rs                        # 配置目录定位、相对路径解析、Windows verbatim 剥离与 atomic_write
├── scripts.rs                       # 脚本协议入口：内置动作 ID 常量与协议类型重导出
├── scripts/
│   ├── config.rs                    # scripts.json 读取与静态校验（ExecMode / OutputMode / refresh_core，支持软链部署）
│   ├── variables.rs                 # ScriptEnv 与单次非递归变量展开（9 个内置变量 + 回调按需查端口）
│   └── action.rs                    # ActionRequest/Result、菜单过滤、CommandSpec 组装与 status_core 协议解析
├── perms.rs                         # Unix 启动核心目录组权限检测与批量 sudo 修复
├── darwin_dns.rs                    # macOS launchd sing-box TUN DNS 守护包装器
├── functions.rs                     # 无 UI 业务领域入口
├── functions/
│   ├── core_check.rs                # 双核合并后配置语法校验（mihomo -t / sing-box check）
│   ├── service.rs                   # 双核切换（switch_core）、按需重载状态机、代理端口探测与 CLI 脚本同步桥接
│   ├── http.rs                      # 同步外部订阅/资源 HTTP 2xx 下载、parallel_map 并发与域名提取
│   ├── file.rs                      # Profile / Template 领域入口
│   ├── file/
│   │   ├── net_resource.rs          # 双核远程资源提取（Yaml/Json/Binary 校验）与并行拉取
│   │   ├── profile.rs               # Profile CRUD、导入、更新、双核递归深合并渲染与原子落盘
│   │   ├── template.rs              # 模板占位符解析与双核统一展开入口
│   │   └── template/
│   │       ├── mihomo.rs            # Mihomo YAML 模板展开
│   │       └── singbox.rs           # sing-box JSON 模板展开与订阅节点解析
│   ├── restful.rs                   # 同步本地核心 Clash REST API 客户端（强制 HTTP 2xx）
│   └── restful/
│       ├── types.rs                 # ClashConfig（动态 mode 字符串）/ LogLevel / TunStack 等 API 数据模型
│       ├── core_detect.rs           # /version 核心类型识别与 ensure_core_matches 异核守卫
│       ├── proxies.rs               # 代理组/节点目录与测速（+ proxies/tests.rs）
│       └── utils.rs                 # 同步 HTTP 请求、2xx 状态校验与认证辅助封装
├── cli.rs                           # Clap 命令行参数定义与早期退出转发
├── cli/
│   ├── handler.rs                   # profile / service (start|stop|restart|reload|status) / mode 同步子命令分派
│   └── utils.rs                     # 版本号常量与 Shell 补全生成
├── test_support.rs                  # #[cfg(test)] 共享临时目录守卫、退出码构造与终端缓冲断言辅助
├── tui.rs                           # tui::run() 入口与 RAII TerminalSession（异常/panic 先恢复终端）
└── tui/
    ├── bus.rs                       # UiBus / UiTx / UiRx / UiMsg 唯一跨线程事件与通知总线
    ├── app.rs                       # 事件驱动按需重绘主循环、批量排空、按键优先路由与局部底栏通知
    ├── app/
    │   ├── actions.rs               # AppAction、全局快捷键动作与 Tab 切换目标
    │   ├── hub.rs                   # 7 个 Tab 容器；投递 Init/Shown/Hidden、广播及隐藏页核心状态同步
    │   └── tests.rs                 # Tab 标题、离线 0Hz 轮询、底栏通知与切核回归测试
    ├── commands.rs                  # 单任务槽后台调度器（抢占、pending_apply 合入、事件唤醒退出）
    ├── term.rs                      # 实例级终端租约协调器（Coordinator / TerminalClient / CancelToken）
    ├── input.rs                     # 唯一 crossterm 读键线程（支持 pause/resume 交接握手）
    ├── signals.rs                   # TUI 信号作用域与 Unix SIGTSTP/SIGCONT 挂起恢复
    ├── monitor.rs                   # CoreMonitor 后台探测、MonitorView 只读快照与离线真 0Hz 策略
    ├── event.rs                     # 生命周期与广播事件定义（CoreEvent / FileEvent / CoreStatus）
    ├── ops.rs                       # 跨页面共享业务操作与副作用事件广播
    ├── page.rs                      # Page trait（&mut self 渲染、poll_scope）、Host 运行时与 EventCx / ActionCx / RenderCx
    ├── page/
    │   └── split.rs                 # Split 双面板容器（双侧收事件，焦点侧收动作）
    ├── key.rs                       # key_map! 宏与键位编译入口
    ├── key/
    │   ├── config.rs                # keymap.yaml 配置结构与作用域反序列化
    │   ├── defaults.rs              # 单键/双键默认绑定构造器
    │   ├── matcher.rs               # 组合键状态机与前缀候选提示提取
    │   ├── notation.rs              # 按键记法解析与格式化
    │   ├── runtime.rs               # 编译后无冲突绑定查找表（Keymaps / Scope / Action）
    │   └── tests.rs                 # 全局与页面键位解析、冲突拦截与匹配测试
    ├── popup.rs                     # 模态弹窗栈容器（PopUp）与 Msg 协议
    ├── popup/
    │   ├── builder.rs               # oneshot 异步弹窗构造器（MsgBuilder）
    │   ├── wrapper.rs               # 类型擦除弹窗包装、Unicode 显示宽度计算与 dismiss_any 优先分发
    │   ├── confirm.rs               # 确认与错误提示弹窗
    │   ├── input.rs                 # 文本输入弹窗（CJK 游标与修饰键拦截）
    │   ├── select.rs                # 标准模态列表选择弹窗（SelectPopup）
    │   └── fzf.rs                   # 模糊搜索列表弹窗
    ├── widget.rs                    # 共享 UI 组件与辅助浮层入口
    ├── widget/
    │   ├── filter.rs                # 大小写不敏感 Filter 与可见项游标/索引映射辅助
    │   ├── footer.rs                # 统一框体底栏徽章与局部左下通知（render_notice）
    │   ├── help.rs                  # 快捷键帮助面板
    │   └── which.rs                 # 双键前缀候选提示栏（Which-key）
    ├── theme.rs                     # 主题配色加载
    ├── utils.rs                     # 通用格式化与 spinner 字符辅助（human_bytes / spinner_char）
    ├── tab.rs                       # TuiTab trait、tri! / newtype_tab! / enum_dispatch! 宏
    └── tab/
        ├── status.rs                # 核心运行状态与基础配置只读展示（带 sing-box inbound 缓存）
        ├── files.rs                 # File 分栏 Tab（组合 Profile 与 Template 面板）
        ├── files/
        │   ├── profile.rs           # Profile 列表管理、实例级流量缓存、校验（Check）与激活应用
        │   └── template.rs          # Template 列表管理与生成 Profile
        ├── proxies.rs               # Proxies Tab 入口
        ├── proxies/
        │   ├── content.rs           # 代理组状态、可见索引过滤与排序
        │   ├── handlers.rs          # 节点切换与单点/整组测速动作
        │   ├── render.rs            # 折叠/展开视图、底栏状态与延迟着色渲染
        │   └── tree.rs              # 代理组链路树展开构建
        ├── connections.rs           # 活动连接监控（TableState 持久化）、过滤排序与断开操作
        ├── logs.rs                  # WebSocket 实时日志流（隐藏/离线断流、UiMsg::LogsArrived 按需刷新、Drop 回收线程）
        ├── settings.rs              # 核心运行参数（SelectPopup 动态 mode_list / TUN / 缓存刷新通知）在线修改
        └── srvctl.rs                # 服务控制菜单（scripts.json 异常时仍允许离线 Switch Core）与双核状态展示
```

## 仓库配套目录

```text
contrib/
├── default_configs/                 # 默认 keymap.yaml、theme.yaml、双核 override（含 no_tun）与 provider 模板
├── scripts/
│   ├── unix.json / windows.json     # 各平台默认 scripts.json 模板
│   ├── lib/clashtui.sh              # Unix 公共 POSIX Shell 库（提权协议与退出码 77）
│   ├── coresrvctrl/                 # systemd / openrc / launchd / windows 服务控制脚本
│   ├── clipboard/                   # 跨平台剪贴板与 OSC52 脚本（copy.sh / copy.ps1）
│   └── files/                       # 默认文件编辑与目录打开脚本（open.sh / open.ps1）
├── templates/                       # Mihomo 与 sing-box 示例配置模板
└── themes/                          # 预设配色主题

installs/                            # Unix（install）与 Windows（install.ps1）安装/升级/卸载脚本
tests/                               # 双核模板渲染、Profile 处理与 API 数据回归测试夹具
docs/                                # 用户文档、功能设计与 framework/ 架构图集
```
