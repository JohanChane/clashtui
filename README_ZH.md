# ClashTui

<p>
  <a href="https://github.com/JohanChane/clashtui/releases"><img src="https://img.shields.io/github/v/release/JohanChane/clashtui" alt="Release"></a>
  <a href="https://github.com/JohanChane/clashtui/releases"><img src="https://img.shields.io/github/v/release/JohanChane/clashtui?include_prereleases&label=pre-release" alt="Pre-release"></a>
  <a href="https://github.com/JohanChane/clashtui/blob/main/LICENSE"><img src="https://img.shields.io/github/license/JohanChane/clashtui" alt="License"></a>
  <a href="https://github.com/JohanChane/clashtui/actions/workflows/ci.yml"><img src="https://github.com/JohanChane/clashtui/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/JohanChane/clashtui/actions/workflows/release.yml"><img src="https://github.com/JohanChane/clashtui/actions/workflows/release.yml/badge.svg" alt="Release CI"></a>
</p>

https://github.com/user-attachments/assets/37a3467d-1d84-47a6-be61-2bb7b437ab5c

Language: [English](./README.md) | [中文](./README_ZH.md)

ClashTui 是一个终端用户界面（TUI）代理管理工具，支持 **Mihomo**（Clash.Meta）和 **sing-box** 两种代理核心。你可以在终端里完成切换节点、更新订阅、管理连接和控制服务启停等操作。

## 特性

- **双核心支持** — 支持 Mihomo 和 sing-box 核心
- **多系统平台**：
  - Linux
  - macOS
  - Windows
- **实时控制面板** — 支持代理组/节点切换与延迟测试、活动连接实时监控与断开、核心日志实时查看、流量状态监控与运行模式切换
- **订阅与服务管理** — 支持 File、URL、Template 三类订阅导入更新与 `core_override_config` 配置覆盖；管理跨平台核心服务启停与自启，支持通过 `scripts.json` 自定义脚本动作
- **Template 模板** — 用模板 + 节点分组自动生成配置文件，支持变量展开（推荐 sing-box 使用，避免跨版本配置兼容问题）
- **命令行模式** — 支持 `profile`、`mode`、`service`（`start` / `stop` / `restart` / `reload` / `status`）等子命令，适合脚本和自动化
- **SSH 友好** — 纯终端运行无需桌面环境，适合通过 SSH 管理无 GUI 服务器/软路由（配合 `scripts.json` 支持 `nvim`、`yazi` 与 OSC 52 剪贴板）
- **自定义按键** — 每个标签页的快捷键都可以通过 `keymap.yaml` 自行定义
- **自定义主题** — 通过 `theme.yaml` 自行定义
- **组合键提示（`Which?`）** — 按下组合键首键时在底部弹出候选按键提示
- **内置模糊搜索** — 在界面内直接模糊搜索节点、订阅、模板、连接与日志，无需安装外部工具

## 安装

安装脚本直接从 GitHub Releases 下载最新版的 `clashtui`、`contrib.tar.gz`（内置脚本、默认配置与模板）、`mihomo`、`sing-box` 及 Mihomo GeoIP/GeoSite 规则数据。若 GitHub 下载失败，可先在当前终端开启代理再执行。

### 前置依赖

- **Linux / macOS**：`curl`、`tar`、`gzip`，以及 `sudo`（仅系统模式需要，`--is-user` 无需 root）。
- **Windows**：PowerShell 5.1+（需 Windows 10 1803+ 内置 `tar.exe`）与 [`nssm`](https://nssm.cc/)（供 `CoreSrvCtl` 注册 Windows 核心服务，如 `scoop install nssm`）。

### Linux 与 macOS

1. **\[可选\] 先用包管理器安装二进制** — 首次安装时，若 `PATH` 中已有这些程序，脚本会直接拷贝复用、跳过从 GitHub 下载对应二进制，加快安装速度：

```sh
sudo pacman -S mihomo sing-box clashtui   # Arch Linux
brew install mihomo sing-box              # macOS (Homebrew)
```

2. **运行安装脚本**：

```sh
# 交互式安装
bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install)

# 免询问默认系统安装（开启 TUN）
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) -y

# 免询问用户安装（~/.local/clashtui，无需 root，不开启 TUN）
bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --is-user -y
```

- **系统模式**（默认）：Linux 安装到 `/opt/clashtui`，macOS 安装到 `/usr/local/opt/clashtui`，按需创建 `/usr/local/bin/clashtui` 软链接，并生成 `systemd`、`openrc` 或 `launchd` 服务定义。Linux 安装后请重新登录（或运行 `su - "$USER"`）使核心组权限生效。
- **用户模式**（`--is-user`）：安装到 `~/.local/clashtui`，按需创建 `~/.local/bin/clashtui` 软链接（若 `~/.local/bin` 不在 `PATH` 中，按提示自行添加），不开启 TUN。
- **常用参数**：`--core mihomo|sing-box|all`（默认 `all`）、`--prerelease`（含预发布版在内的最新 release）、`--version <tag>`、`--templates no`、`--rules-dat no`。

### Windows（PowerShell）

1. **\[可选\] 先用 Scoop 安装二进制** — 首次安装时，若 `PATH` 中已有这些程序，脚本会直接拷贝复用、跳过从 GitHub 下载对应二进制，加快安装速度：

```powershell
scoop install mihomo sing-box clashtui
```

2. **运行安装脚本**：

```powershell
# 交互式安装
irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1 | iex

# 免询问默认安装（%LOCALAPPDATA%\ClashTui）
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -y"

# 安装到自定义目录（不能位于 Program Files 下）
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -InstallDir 'D:\Tools\ClashTui' -y"
```

- **常用参数**：`-Core mihomo|sing-box|all`（默认 `all`）、`-Prerelease`、`-Version <tag>`、`-Templates no`、`-RulesDat no`。
- 安装完成后，复制运行脚本末尾输出的 PowerShell 命令，将 `<InstallDir>\bin` 加入用户 `PATH`。

### 首次启动

安装脚本不会自动启动服务或开启自启。运行 `clashtui` 进入界面，在 `File`（`2`）中导入并选中订阅，再到 `CoreSrvCtl`（`7`）启动一个核心服务（Windows 需先在菜单中通过 `nssm` 安装服务），按需将**其中一个**核心设为开机自启。

升级、重置配置、卸载与本地资源安装等日常维护操作见[使用指南 — 升级与日常维护](docs/getting_started_zh.md#升级与日常维护)；不使用脚本的部署方式见[手动安装](docs/install_manually_zh.md)。

## FAQ

- **写入核心配置报权限错误（Linux 系统模式）**：首次安装后请重新登录（或执行 `su - "$USER"`），使 `mihomo` / `sing-box` 用户组权限生效。
- **界面无数据或提示 `connection refused`**：先在 `CoreSrvCtl`（`7`）确认当前核心服务已启动，再检查核心的 Clash API 控制地址（默认 `127.0.0.1:9090`）是否已在监听。

## 文档

| 文档 | 说明 |
|------|------|
| [使用指南](docs/getting_started_zh.md) | 详细使用教程：界面操作、命令行、订阅管理、配置说明、常见问题 |
| [脚本与自定义操作](docs/script/overview_zh.md) | `scripts.json` 用法：服务控制、自定义菜单、编辑器/目录打开与剪贴板 |
| [手动安装](docs/install_manually_zh.md) | system/user 模式手动安装步骤 |
| [功能设计](docs/feature_design/README_ZH.md) | 功能设计文档：配置结构、订阅管理、Template 展开、sing-box 合并算法 |
| [框架](docs/framework/README_ZH.md) | 文件树职责与 Excalidraw 框架图集 |
| [开发约定](docs/development_conventions.md) | 分支命名、提交规范、CHANGELOG 约定 |

## 参与开发

欢迎提交 Issue 和 Pull Request。参与开发前请先阅读[开发约定](docs/development_conventions.md)。

快速了解代码与设计：
1. [功能设计](docs/feature_design/README_ZH.md) — 了解功能设计
2. [框架](docs/framework/README_ZH.md) — 了解文件树职责与框架图
