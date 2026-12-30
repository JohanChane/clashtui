# 脚本功能快速上手

Clashtui 把核心服务启停、复制到剪贴板、编辑配置文件和打开文件夹的操作，全部集中在配置目录下的 `scripts.json` 里管理。你可以直接改这个文件，换成自己顺手的软件或添加快捷操作。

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

在 Clashtui 中按 `<C-g> c` 会打开**当前核心的数据目录**（`CONFIG_ROOT/<core>`，即 `CONFIG_ROOT/mihomo` 或 `CONFIG_ROOT/sing-box`），`CONFIG_ROOT` 就在其上一级目录。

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
2. **重启 Clashtui**：图形终端界面（TUI）只在启动时读取并检查一次 `scripts.json`，重启后新配置才会生效。（命令行 `clashtui service` 及应用激活配置的 `clashtui profile select --name` / `clashtui profile update` 每次执行时都会重新读取。）

运行与校验规则：
- Clashtui 只读取 `scripts.json` 和脚本，绝不会在运行时自动生成或覆盖你的修改。
- `scripts.json`（含覆盖 `mihomo` 与 `sing-box` 的 `status_core` 动作）是启动 TUI、执行 `clashtui service`（`restart --soft` 除外）以及应用激活配置（`clashtui profile select --name`、命中当前激活配置的 `clashtui profile update`）的**必需配置文件**，缺失或格式错误时会直接报错退出；仅 `clashtui mode`、`clashtui profile list`、无参 `clashtui profile select`（查看当前配置名）及更新非激活配置时不读取 `scripts.json`。
- 界面同一时间只运行一个脚本动作。非交互命令在后台运行时界面不会卡住；如果后台正在自动查服务状态时你触发了操作，Clashtui 会自动取消状态查询，优先执行你的操作。

## 安装、重装与手动部署

### 使用安装脚本
安装脚本会根据你的系统自动挑选服务管理方式（Linux 选 `systemd` 或 `OpenRC`，macOS 选 `launchd`，Windows 选 `NSSM`），只安装对应脚本并生成 `scripts.json`：
- Linux / macOS 安装时加 `--is-user` 会配置为用户级服务（`user`），不加则为系统级服务（`system`）。
- 重新运行安装脚本或加 `--upgrade` 时，已有的 `scripts.json` 与 `config.yaml` 默认保留不覆盖，仅同步更新 `scripts/` 下的自带脚本（有改动时先备份为 `.bak.N`），你的其他自定义文件同样保留；如需将配置重置为安装默认值，传入 `--reset-config`（Windows 为 `-ResetConfig`）。

### 手动安装或补齐文件
如果你没有用安装脚本，而是手动复制二进制文件部署，请从源码仓库的 `contrib/scripts/` 目录按下面两步复制文件：

1. **复制脚本文件到 `CONFIG_ROOT/scripts/` 对应子目录**：
   - 公共库（Linux / macOS）：复制 `contrib/scripts/lib/clashtui.sh` 到 `CONFIG_ROOT/scripts/lib/`
   - 服务脚本：从 `contrib/scripts/coresrvctrl/` 复制当前系统对应的文件夹（如 `systemd/service.sh`，Windows 复制 `windows/service.ps1` 和 `windows/sysproxy.ps1`）
   - 剪贴板脚本：复制 `contrib/scripts/clipboard/copy.sh`（Unix）或 `copy.ps1`（Windows）到 `CONFIG_ROOT/scripts/clipboard/`
   - 文件打开脚本：复制 `contrib/scripts/files/open.sh`（Unix）或 `open.ps1`（Windows）到 `CONFIG_ROOT/scripts/files/`
   - Linux / macOS 下为可执行入口脚本设置权限：`chmod 755 CONFIG_ROOT/scripts/coresrvctrl/*/service.sh CONFIG_ROOT/scripts/clipboard/copy.sh CONFIG_ROOT/scripts/files/open.sh`
2. **生成 `CONFIG_ROOT/scripts.json`**：
   - **Windows**：直接将 `contrib/scripts/windows.json` 复制为 `CONFIG_ROOT/scripts.json`。
   - **Linux / macOS**：将 `contrib/scripts/unix.json` 复制为 `CONFIG_ROOT/scripts.json`，打开文件做两处文字替换：
     - 把所有的 `${backend}` 改成你的服务管理器名称（`systemd`、`openrc` 或 `launchd`）
     - 把所有的 `"${scope}"` 改成 `"system"`（系统级）或 `"user"`（用户级）
     - 注意：`${backend}` 与 `${scope}` 只是安装模板占位词，Clashtui 运行时不认识它们；文件里其余的 `${root}`、`${service_name}`、`${path}` 等请保持原样不要改动。
