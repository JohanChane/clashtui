# 脚本功能快速上手

ClashTui 把核心服务启停、复制到剪贴板、编辑配置文件和打开文件夹的操作，全部集中在配置目录下的 `scripts.json` 里管理。你可以直接改这个文件，换成自己顺手的软件或添加快捷操作。

## 阅读导航

- **想管理核心服务，或在菜单里加自己的命令**：见 [核心服务与自定义菜单](service_zh.md)
- **想改用 `nvim`、VS Code 编辑配置，用 `yazi` 打开目录，或调整复制/SSH 剪贴板**：见 [编辑文件、打开目录与剪贴板](files_clipboard_zh.md)
- **想查完整配置项、自动替换变量，或自己写脚本**：见 [配置字段与自定义脚本参考](reference_zh.md)

## 什么时候需要改 `scripts.json`

通过官方安装脚本（`install` 或 `install.ps1`）安装后，`scripts.json` 和配套脚本已经配置好，**开箱即用，无需手动修改**。

只有遇到下面这些需求时，才需要打开 `scripts.json` 调整：
- 在无图形界面的 SSH 服务器上，把编辑配置改成 `nvim` / `vim`，把打开目录改成 `yazi`
- 把默认编辑器换成指定的桌面软件（如 VS Code）
- 调整剪贴板工具（例如固定使用 `osc52` 或 `wl-copy`）
- 在 `CoreSrvCtl`（按 `7`）菜单里加入你自己的快捷命令

## 文件在哪里

配置根目录（以下称 `CONFIG_ROOT`）默认位置如下：
- **Linux / macOS**：默认在 `~/.config/clashtui`（也可通过 `--config-dir`、环境变量 `CLASHTUI_CONFIG_DIR` 或程序同级的便携目录 `data/` 指定）
- **Windows**：默认在 `%APPDATA%\clashtui`

在 ClashTui 中按 `<C-g> c` 会打开**当前核心的数据目录**（`CONFIG_ROOT/<core>`，即 `CONFIG_ROOT/mihomo` 或 `CONFIG_ROOT/sing-box`），`CONFIG_ROOT` 就在其上一级目录。

脚本相关的文件结构如下：

```text
CONFIG_ROOT/
├── config.yaml                 # 主配置（只存服务名和核心路径，不存脚本设置）
├── scripts.json                # 动作配置文件（你主要改这个文件）
└── scripts/                    # 自带脚本所在文件夹
    ├── lib/                    # 公共 Shell 库（Linux / macOS）
    │   └── clashtui.sh
    ├── coresrvctrl/            # 核心服务控制脚本（按系统安装其中一种）
    │   ├── systemd/service.sh
    │   ├── openrc/service.sh
    │   ├── launchd/service.sh
    │   └── windows/
    │       ├── service.ps1
    │       └── sysproxy.ps1
    ├── clipboard/              # 剪贴板脚本
    │   ├── copy.sh             # Linux / macOS
    │   └── copy.ps1            # Windows
    └── files/                  # 默认打开文件/文件夹脚本
        ├── open.sh             # Linux / macOS
        └── open.ps1            # Windows
```

## 修改后如何生效

1. 编辑并保存 `CONFIG_ROOT/scripts.json`。
2. **重启 ClashTui**：TUI 只在启动时读取并校验一次 `scripts.json`。命令行 `clashtui service` 及应用激活配置的 `clashtui profile select --name` / `clashtui profile update` 每次执行时都会重新读取。

运行与校验规则：
- ClashTui 只读取 `scripts.json` 和脚本，不会在运行时生成或覆盖你的修改。
- 启动 TUI、执行 `clashtui service`（`restart --soft` 除外）以及应用激活配置（`clashtui profile select --name`、命中激活配置的 `clashtui profile update`）时，`scripts.json` **必须存在**且同时为 `mihomo` 与 `sing-box` 定义 `status_core`，缺失或格式错误会直接报错退出。`clashtui mode`、`clashtui profile list`、无参 `clashtui profile select` 与更新非激活配置时不读取 `scripts.json`。
- 界面同一时间只运行一个脚本动作。非交互命令在后台执行、不阻塞界面；用户触发操作时会自动取消在途的后台状态轮询。

## 安装与手动补齐

- **安装脚本与升级**：`install` / `install.ps1` 会自动识别系统服务管理器（`systemd`、`openrc`、`launchd` 或 `nssm`），安装对应脚本并生成 `scripts.json`（Unix 加 `--is-user` 为 `"user"` 级，默认为 `"system"` 级）。升级时只同步更新 `scripts/*` 自带脚本（有改动先备份为 `.bak.N`），默认保留已有的 `scripts.json`，传 `--reset-config` / `-ResetConfig` 才会重置；详见[配置保留与重置](../getting_started_zh.md#配置保留与重置)。
- **手动部署**：从仓库 `contrib/scripts/` 将当前平台所需脚本复制到 `CONFIG_ROOT/scripts/`（Unix 复制 `lib/clashtui.sh`、`coresrvctrl/<backend>/service.sh`、`clipboard/copy.sh`、`files/open.sh` 并为入口 `.sh` 设 `chmod 755`；Windows 复制 `coresrvctrl/windows/{service,sysproxy}.ps1`、`clipboard/copy.ps1`、`files/open.ps1`）。随后 Windows 直接将 `contrib/scripts/windows.json` 复制为 `CONFIG_ROOT/scripts.json`；Unix 复制 `contrib/scripts/unix.json` 后将安装期占位符 `${backend}`（`systemd` / `openrc` / `launchd`）和 `"${scope}"`（`"system"` / `"user"`）替换为实际值，其余运行期变量（`${root}`、`${service_name}`、`${path}` 等）保持原样；完整命令见[手动安装](../install_manually_zh.md#3-初始化-configclashtui-与核心默认配置)。
