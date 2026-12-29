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
- **RESTful 面板功能** — 支持代理组/节点切换与延迟测试、活动连接实时监控与断开、核心日志实时查看、流量状态监控与运行模式切换
- **订阅与服务管理** — 支持 File、URL、Template 三类订阅导入更新与 `core_override_config` 配置覆盖；管理跨平台核心服务启停与自启，支持通过 `scripts.json` 自定义脚本动作
- **Template 模板** — 用模板 + 节点分组自动生成配置文件，支持变量展开 (对 sing-box 建议使用该功能, 能解决烦人的配置的版本问题)
- **命令行模式** — 支持 `profile`、`mode`、`service`（`start` / `stop` / `restart` / `reload` / `status`）等子命令，适合脚本和自动化
- **SSH 友好** — 纯终端运行无需桌面环境，适合通过 SSH 管理无 GUI 服务器/软路由（配合 `scripts.json` 支持 `nvim`、`yazi` 与 OSC 52 剪贴板）
- **自定义按键** — 每个标签页的快捷键都可以通过 `keymap.yaml` 自行定义
- **自定义主题** — 通过 `theme.yaml` 自行定义
- **which panel** — 方便用户操作
- **内置模糊搜索** — 在界面内直接模糊搜索节点、订阅、模板、连接与日志，无需安装外部工具

## 安装

### 依赖

Linux and macOS:
-   sudo

Windows:
-   nssm

### Shell 安装脚本（Linux/macOS）

脚本默认开启询问。默认选择：系统安装、两个核心、对应模板和 mihomo 规则数据。服务管理器默认使用 `--service-controller auto-detect` 自动检测：Linux 使用 systemd 或 OpenRC，macOS 使用 launchd。`--no-prompt`（或 `-y` / `--yes`）跳过询问，使用相同默认值。

```sh
# 在本地仓库中交互安装
git clone https://github.com/JohanChane/clashtui.git
cd clashtui
bash installs/install

# 指定 contrib 目录
bash installs/install --contrib-dir /path/to/contrib

# 免询问，安装到当前用户目录
bash <(curl -fsSL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install) --is-user --no-prompt
```

用 `--core mihomo` 或 `--core sing-box` 选择单个核心。`--templates no` 跳过模板，`--rules-dat no` 跳过 mihomo 规则数据。用户安装使用 `~/.local/clashtui`（若 `~/.local/bin/clashtui` 不存在则自动创建软链接），不开启 TUN。完整参数见 `bash installs/install --help`。

脚本资源、默认配置和模板按以下顺序选择：`--contrib-dir PATH`、安装脚本同级或上一级的 `contrib/`（仅默认 `latest` 且未指定 `--version <tag>` / `--prerelease` 时生效）、release 的 `contrib.tar.gz`。`PATH` 支持相对或绝对路径，目录内须包含 `scripts/`、`default_configs/` 和 `templates/`。显式指定的目录缺失或不完整时直接报错，不回退。此参数只选择资源目录，缺失的程序和已启用的规则数据仍可能需要下载。

脚本优先复用安装目录中的程序，再查找 `PATH`，只下载缺失的程序；传入 `--upgrade`（Windows 为 `-Upgrade`）可覆盖升级已安装的 ClashTui 与核心二进制，配合 `--no-core-upgrade`（Windows 为 `-NoCoreUpgrade`）可保留现有核心二进制、仅升级 ClashTui。未显式传 `--is-user` 或 `--core` / `-Core` 时，`--upgrade`、`--reset-config` 与 `--uninstall` 会自动识别已有的唯一 Unix 系统/用户安装位置（Windows 默认识别 `%LOCALAPPDATA%\ClashTui`，自定义目录需传 `-InstallDir`）及已安装的核心。下载的 `clashtui` 与 `contrib.tar.gz` 使用同一 release：`--version <tag>`（`-Version <tag>`）固定指定版本，`--prerelease`（`-Prerelease`）自动安装含预发布版在内的最新 release（与 `--version <tag>` 互斥）；未显式传 `--contrib-dir`（`-ContribDir`）时两者均下载同版本 `contrib.tar.gz`。缺失的核心始终下载各自的最新正式版。用 `--repo <owner/repo>` 指定 ClashTui 下载仓库。

重装或升级会同步更新自带脚本（及 Unix 服务定义），默认保留已有的 `config.yaml`、`scripts.json`、核心配置与 override、`template_proxy_providers.yaml` 及模板。传入 `--reset-config`（Windows 为 `-ResetConfig`）可将 `config.yaml`、`scripts.json`、核心配置与 override 重置为安装默认值；被覆盖的脚本或重置的配置会先保存为 `<文件名>.bak.N`（内容相同不重复备份）。安装后不会自动启动服务或开启自启动。

免询问模式使用 `sudo -n`，权限不足会立即失败。系统安装前先运行 `sudo -v`，或以 root 身份运行。OpenRC 用户服务写入 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`，无需 sudo。

免询问卸载：`bash installs/install --uninstall --no-prompt`（系统与用户目录同时安装过时需显式加 `--is-user`）；Windows 使用 `-Uninstall -NoPrompt`（已注册核心服务时需以管理员身份运行 PowerShell）。卸载会保留配置、备份、日志和系统账号。

### 想开启 tun 并有 root 权限

#### Linux

1. \[可选\] 从仓库中安装 mihomo 和 clashtui:

```sh
sudo pacman -S mihomo sing-box clashtui  # ArchLinux
```

这一步的目的是保证当前环境中包含 mihomo, sing-box 和 clashtui，这样安装脚本会跳过安装它们的步骤。你也可以手动下载这两个工具，然后运行 which mihomo sing-box clashtui 来检查是否已正确配置。

2. 运行安装脚本

```sh
bash <(curl -fsSL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install) --core all
```

提示：由于安装脚本使用的资源是从 GitHub 上下载的，所以如果总是下载失败，可以先开启代理再运行脚本。

3. \[可选\] 将 `clashtui_mihomo.service/clashtui_singbox.service` 设置为开机启动

```sh
sudo systemctl enable clashtui_mihomo.service
# OR
sudo systemctl enable clashtui_singbox.service
```

#### macOS

1. \[可选\] 从仓库中安装 mihomo 和 clashtui:

```sh
brew install mihomo sing-box # 目前 clashtui 还没有上传, 请手动安装 clashtui
```

2. 运行安装脚本

和 Linux 一样

3. \[可选\] 将 `clashtui_mihomo` / `clashtui_singbox` 设置为开机启动

```sh
sudo launchctl enable system/clashtui_mihomo
# 或
sudo launchctl enable system/clashtui_singbox
```

#### Windows

1. \[可选\] 从仓库中安装 mihomo 和 clashtui:

```powershell
scoop install mihomo sing-box clashtui
# 验证
Get-Command mihomo sing-box clashtui
```

2. 运行安装脚本

```powershell
# 默认安装到 %LOCALAPPDATA%\ClashTui
irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1 | iex

# 升级已有二进制程序
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Upgrade -NoPrompt"

# 安装最新版本（含预发布版）
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Prerelease -NoPrompt"

# 安装到自定义目录
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Core all -InstallDir 'D:\MyTools\ClashTui'"

# 只安装 mihomo core
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Core mihomo"

# 卸载核心服务与二进制（保留配置、备份与日志）
iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Uninstall -Core all"
```

3. 启动 clashtui 安装 clashtui_mihomo/clashtui_singbox 服务

安装脚本不注册 Windows Service。启动 clashtui 后，使用 CoreSrvCtl 安装并启动 core 服务。
将其中一个服务设置为开机启动即可 (不要两个同时开机启动)

### 没有 root 权限 (不开启 tun)

#### Linux

```sh
bash <(curl -fsSL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install) --core all --is-user
```

开机启动:

```sh
systemctl --user enable clashtui_mihomo.service
# 或
systemctl --user enable clashtui_singbox.service
```

#### macOS

```sh
bash <(curl -fsSL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install) --core all --is-user
```

开机启动:

```sh
launchctl enable gui/$(id -u)/clashtui_mihomo
# 或
launchctl enable gui/$(id -u)/clashtui_singbox
```

## FAQ

- 文件权限之类的问题: 因为 clashtui 需要用到组权限, 所以请重新登录使组权限生效。
- connection refused 的问题: 比如: mihomo, 请使用 `netstat -utapln | grep 9090` 检查 clash api 端口有没有打开。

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

快速了解项目, 加入开发:
1. [功能设计](docs/feature_design/README_ZH.md) — 了解功能设计
2. [框架](docs/framework/README_ZH.md) — 了解文件树职责与框架图
