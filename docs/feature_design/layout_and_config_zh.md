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
├── scripts.json                    # 外部脚本动作配置（见 script_zh.md）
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

外部脚本机制详见 [script_zh.md](script_zh.md)。Core 安装目录（如 `/opt/clashtui`）：

```
.
├── bin
│   └── clashtui -> /home/johan/.local/bin/clashtui
├── mihomo
│   ├── clashtui_mihomo.service       # Mihomo systemd unit
│   ├── config                        # Core Config Dir
│   │   └── config.yaml               # Core Config Path
│   └── mihomo -> /usr/bin/mihomo
└── sing-box
    ├── clashtui_singbox.service
    ├── config                        # Core Config Dir
    │   └── config.json               # Core Config Path
    └── sing-box -> /usr/bin/sing-box
```

## `clashtui.db` 与 `config.yaml` 双内核隔离

设计原则：Mihomo 与 sing-box 互不共用配置与状态，在 `clashtui.db` 和 `config.yaml` 中各自独立成段（Profile 条目明细见 [profile_and_merge_zh.md](profile_and_merge_zh.md)）。

`clashtui.db` 顶层结构：

```yaml
core_type: mihomo
mihomo:
  cur_profile:
  profiles:
singbox:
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
singbox:
  core:
    bin_path: /opt/clashtui/sing-box/sing-box
    config_dir: /opt/clashtui/sing-box/config
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

## Core 文件权限管理（Linux / macOS）

ClashTui 在 Linux 与 macOS 上统一采用 Unix 组权限管理 Core 配置目录（`src/perms.rs`），普通用户只需属于对应 Core 目录所属用户组即可读写文件。

启动期检测与修复流程：
1. 读取各 Core 配置目录（如 `/opt/clashtui/mihomo/config`）的所属组，递归检查目录下所有文件的组归属、组写权限，并确认目录已设置 SGID（Group sticky bit，`g+s`）。
2. 若当前用户已具备写权限且归属一致则直接跳过；否则在进入 TUI 前于 CLI 模式列出待修复项，经用户确认后按类别批量调用 `sudo` 执行修复（`chmod g+s` / `chown :<group>` / `chmod g+w`），减少逐文件提权开销并让用户清楚具体的修改范围。
