# 文件结构与配置设计

## 功能分类

- **Core API 相关**：Status、Proxies、Connections、Settings 标签页。
- **非 API 主导**（部分操作仍会调用 API）：Files 标签页（Profile 面板、Template 面板）、CoreSrvCtl 标签页。

## 目录结构

ClashTui 配置目录（如 `~/.config/clashtui`）：

```
.
├── clashtui.db                     # 持久化数据
├── clashtui.log                    # 运行日志
├── config.yaml                     # ClashTui 配置
├── mihomo
│   ├── core_override_config.yaml   # 生成目标配置时，顶层 key 覆盖 Profile 同名顶层 key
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

Core 安装目录（如 `/opt/clashtui`）：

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

## 服务脚本

安装器按平台与 scope 生成 `scripts.json`：Linux 用 systemd 或 OpenRC，macOS 用 launchd，Windows 用 PowerShell/NSSM。后端与 scope 均在安装阶段确定，不再使用编译期服务控制器；Rust 通过通用进程执行层运行动作。详见[脚本指南](../script/overview_zh.md)。

## `clashtui.db` 与 `config.yaml` 设计

设计原则：Mihomo 与 sing-box 互不共用配置与状态，在 `clashtui.db` 和 `config.yaml` 中各自独立成段。

`clashtui.db` 格式：

```yaml
core_type: mihomo
mihomo:
  cur_profile:
  profiles:
sing-box:
  cur_profile:
  profiles:
```

`config.yaml` 格式：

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

## Core 文件权限管理

ClashTui 通过 Linux 组权限管理 Core 文件，将用户加入对应 Core 目录所属组即可读写。

启动时的权限检测与修复：
1. 读取 Core 目录（如 `/opt/clashtui/mihomo`）的所属组，递归检查目录下所有文件的所属组是否一致，并确认目录已设置 Group sticky bit。
2. 若全部满足则跳过；否则切到 CLI 模式提示用户输入密码（让用户清楚所做修改），统一修复权限后重启 ClashTui。
