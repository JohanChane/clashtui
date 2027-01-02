# 文件结构与配置设计

## 功能分类

7 个主标签页按核心交互方式分为两类：
- **Core API 主导**：`Status`、`Proxies`、`Connections`、`Logs`、`Settings` 标签页。
- **文件与服务主导**（部分操作仍会调用 API）：`File` 标签页（`Profile` 面板、`Template` 面板）、`CoreSrvCtl` 标签页。

## 目录结构

ClashTui 配置目录（如 `~/.config/clashtui`）：

```
.
├── clashtui.db                     # 持久化状态数据
├── clashtui.log                    # 运行日志
├── config.yaml                     # ClashTui 主配置
├── keymap.yaml                     # 可选：自定义快捷键配置
├── theme.yaml                      # 可选：自定义主题配色
├── scripts.json                    # 必需：外部脚本动作配置（见 script_zh.md）
├── scripts                         # 平台服务、剪贴板与文件打开脚本目录
│   ├── lib/clashtui.sh             # Unix 公共 POSIX Shell 库
│   ├── coresrvctrl/                # 平台服务控制脚本（systemd / openrc / launchd / windows）
│   ├── clipboard/                  # 剪贴板脚本（copy.sh / copy.ps1）
│   └── files/                      # 文件/目录打开脚本（open.sh / open.ps1）
├── mihomo
│   ├── core_override_config.yaml   # 生成目标配置时，与 Profile 递归深合并覆盖
│   ├── profiles                    # Profile 原始 YAML 文件
│   ├── template_proxy_providers.yaml # 生成 Template Profile 所需的 pvd_name-url 映射
│   └── templates                   # 模板目录
└── sing-box
    ├── proxy-providers             # proxy-providers 缓存根目录
    ├── core_override_config.json
    ├── profiles                    # Profile 原始 JSON 文件
    ├── template_proxy_providers.yaml
    └── templates
```

外部脚本机制详见 [script_zh.md](script_zh.md)。Core 安装目录（如 `/opt/clashtui`，可选创建软链接 `/usr/local/bin/clashtui -> /opt/clashtui/bin/clashtui`；systemd unit 独立存放于 `/usr/lib/systemd/system/` 或 `~/.config/systemd/user/`）：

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
```

## `clashtui.db` 与 `config.yaml` 双内核隔离

设计原则：Mihomo 与 sing-box 互不共用配置与状态，在 `clashtui.db` 和 `config.yaml` 中各自独立成段（Profile 条目明细见 [profile_and_merge_zh.md](profile_and_merge_zh.md)）。

`clashtui.db` 顶层结构：

```yaml
core_type: mihomo
mihomo:
  cur_profile:
  profiles:
sing-box:
  cur_profile:
  profiles:
```

`config.yaml` 结构：

```yaml
mihomo:
  core:
    config_dir: /opt/clashtui/mihomo/config
    bin_path: /opt/clashtui/mihomo/mihomo
    config_path: /opt/clashtui/mihomo/config/config.yaml
  core_service:
    service_name: clashtui_mihomo
sing-box:
  core:
    bin_path: /opt/clashtui/sing-box/sing-box
    config_dir: /opt/clashtui/sing-box/config
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

## Core 文件权限管理（Linux / macOS）

ClashTui 在 Linux 与 macOS 上统一采用 Unix 组权限管理 Core 配置目录（`src/perms.rs`）：普通用户属于对应 Core 目录所属用户组即可读写文件，`atomic_write` 在已设置 SGID（`g+s`）的目录下自动保持组读写位（`0664`）。

按需精准修复（启动期不递归扫盘）：
1. 仅在写入 `core.config_dir` 下的 `config_path` 或缓存资源文件触发 `PermissionDenied` 时，沿已知目标文件及其通向 `core.config_dir` 的祖先目录检查组归属、组读写执行位与目录 `g+s`（忽略 `0600` 的 `cache.db` 等无关运行态文件）。
2. 若当前进程尚未加入 `core.config_dir` 所属组，直接返回重登录提示而不反复请求 `sudo`；否则按类别批量执行 `sudo` 修复（`chmod g+s` / `chown :<group>` / `chmod g+rwX`，CLI 下先列出路径并确认，TUI 下通过 `TerminalClient` 临时交接终端），修复成功后自动重试写入。
