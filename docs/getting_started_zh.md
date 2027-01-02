# ClashTui 使用指南

ClashTui 是管理 **Mihomo**（Clash.Meta）与 **sing-box** 代理核心的终端界面（TUI）与命令行工具，支持切换节点、更新订阅、查看连接与日志以及控制核心服务。

## 安装与首次启动

使用 [README — 安装](../README_ZH.md#安装) 中的一键脚本安装 ClashTui、代理核心、内置脚本与模板；手动部署各组件见[手动安装](install_manually_zh.md)。

```sh
clashtui
```

默认核心为 `mihomo`；若需改用 `sing-box`，先按 `7` 进入 `CoreSrvCtl` 选择 `Switch Core`，退出后重新运行 `clashtui`（双核订阅列表相互独立）。

1. 按 `2` 进入 `File`，按 `i` 导入订阅并按 `Enter` 激活。
2. 按 `7` 进入 `CoreSrvCtl` 启动核心服务（Windows 需先在此菜单中通过 `nssm` 安装服务），按需将**其中一个**核心设为开机自启。
3. 按 `3` 进入 `Proxies` 测速并切换节点。

### 配置目录与启动条件

- **默认配置目录（`CONFIG_ROOT`）**：Linux / macOS 为 `${XDG_CONFIG_HOME:-~/.config}/clashtui`；Windows 为 `%APPDATA%\clashtui`。
- **自定义或便携目录**：传入 `--config-dir <DIR>`（或 `--config-dir=<DIR>`）、设置环境变量 `CLASHTUI_CONFIG_DIR`，或在 `clashtui` 可执行文件同级创建 `data/` 目录（便携模式）。
- **`scripts.json` 校验**：启动 TUI、执行 `clashtui service`，或通过 `clashtui profile select --name` / `clashtui profile update` 应用当前激活订阅时，`CONFIG_ROOT/scripts.json` 必须存在且同时为 `mihomo` 与 `sing-box` 定义 `status_core`（安装脚本会自动生成）。

## TUI 界面

### 标签页

| 按键 | 标签页 | 功能与常用操作 |
|------|--------|----------------|
| `1` | Status | 查看上/下行实时速率、内存占用、运行时长与基础配置 |
| `2` | File | `h`/`l` 切换 `Profile` / `Template` 面板；`i` 导入，`Enter` 激活（`Profile`）或生成（`Template`），`e` 编辑（`E` 编辑模板订阅源），`u`/`U` 更新选中/全部，`O` 开关代理更新，`n` 查看流量，`y s` 复制订阅链接，`y p` 复制路径 |
| `3` | Proxies | `Enter` 切换节点，`h`/`l` 折叠/展开分组，`t`/`a t` 测速单点/整组，`s d`/`s n` 排序，`f` 选组，`F` 模糊搜索 |
| `4` | Connections | `/` 过滤，`f` 模糊搜索，`p` 暂停/恢复，`d d`/`a c` 关闭单条/全部连接，`s ...` 排序 |
| `5` | Logs | 实时查看核心日志（`p` 暂停/恢复，`c` 清空缓冲并保留过滤词，`t d`/`i`/`w`/`e` 开关日志级别；暂停或离开本页期间产生的日志不会补发） |
| `6` | Settings | 修改运行中核心的模式、TUN 等实时参数 |
| `7` | CoreSrvCtl | 启动、停止、重启核心服务，开关自启，执行自定义脚本或 `Switch Core` |

### 全局快捷键

在任意页面按 `?` 可查看当前上下文的全部快捷键。

| 快捷键 | 功能 |
|--------|------|
| `1` ~ `7` | 切换到对应标签页（无论是否改绑，顶部标签栏始终显示固定序号 `1`~`7`） |
| `Tab` / `Shift-Tab` | 下一个 / 上一个标签页（首尾循环） |
| `q` 或 `Ctrl-c` | 退出（`Ctrl-c` 在有正在执行的命令或打开了弹窗/帮助/双键提示时优先将其取消关闭） |
| `Ctrl-z` | 挂起至后台 shell（Unix，输入 `fg` 恢复） |
| `?` | 打开快捷键帮助面板 |
| `Ctrl-g` 再按 `c` | 打开 ClashTui 核心目录（`CONFIG_ROOT/{mihomo,sing-box}`） |
| `Ctrl-g` 再按 `m` | 打开运行中核心的 `config_dir`（取自 `config.yaml`） |
| `Ctrl-g` 再按 `f` | 启动或重启当前核心服务 |
| `Ctrl-g` 再按 `t` | 关闭当前核心的所有连接 |

### 自定义按键（`keymap.yaml`）

在 `CONFIG_ROOT/keymap.yaml` 中只需编写要修改的按键（文件缺失、为空或 `{}` 时使用内置默认按键；完整参考见 [`default_keymap.yaml`](../contrib/default_configs/default_keymap.yaml)）。修改后需重启 `clashtui` 生效。

```yaml
app:
  - on: ["<C-g>", "r"]
    action: RestartCoreService
    desc: 重启核心
  - on: ["<C-g>", "f"]
    action: null
  - on: "<F1>"
    action: Help

logs:
  - on: "j"
    action: null
  - on: ["j", "j"]
    action: MoveDown
  - on: "x"
    action: Clear
    desc: 清空日志

file:
  profile:
    - on: "e"
      action: Edit
```

- **作用域**：支持 `app`（全局）、`connections`、`proxies`、`srvctl`、`settings`、`logs`，以及嵌套的 `file.profile` / `file.template`。也可将同样结构放在顶层 `mihomo:` 或 `sing-box:` 下（当前核心的页面配置会先替换公共同名页面配置，再与默认值合并）。仅支持此列表格式。
- **按键语法（`on`）**：单键字符串（`"j"`、`"G"`、`"?"`、`"<Enter>"`、`"<Up>"`、`"<F1>"`）或双键列表（`["g", "e"]`、`["<C-g>", "c"]`，不能写成 `"gg"`）。`C-`、`A-`、`S-`、`D-` 分别代表 Ctrl、Alt、Shift、Super。普通字符直接写，`<...>` 仅用于命名键或修饰组合（`<S>` 无效，不能单独绑定 Shift，`"G"` 等价于 `"<S-g>"`）。
- **动作（`action` 与 `desc`）**：使用平铺动作名（不支持 shell 命令或参数）。`action: null` 解绑指定按键序列；相同完整序列覆盖默认绑定，为同一动作新增按键不会自动移除原默认键。可选 `desc` 用于覆盖 `?` 帮助与 **Which?** 面板中的说明。
- **全局（`app`）可用动作**：`OpenClashtuiCoreDir`、`OpenCoreConfigDir`、`RestartCoreService`、`CloseAllConnections`、`Quit`、`Suspend`、`Help`、`TabNext`、`TabPrev`、`TabStatus`、`TabFile`、`TabProxies`、`TabConnections`、`TabLogs`、`TabSettings`、`TabCoreSrvCtl`。
- **双键、Which? 与帮助面板**：
  - 按下双键首键后，底部弹出 **Which?** 面板（全局与当前页共享首键如 `gp` 与 `gg` 时合并展示候选）。按 `Esc` 或无匹配键会取消并消费该次输入（`<Esc>` 不能作为第二键；等待第二键期间，`q`、`?`、`Tab` 均按双键分支处理）。输入框和确认弹窗优先接管按键。
  - `?` 帮助面板为独立模态层：内容超屏时用 `↑`/`↓` 或 `j`/`k`、`PageUp`/`PageDown`、`Home`/`End` 滚动，按 `Esc` 或任意其他键即关闭。终端较窄或较矮时自动切为单列并提示隐藏候选数。
- **冲突与按键匹配规则**：
  - 启动时拒绝同作用域内、以及 `app` 与任意页面之间的重复完整序列或“单键与双键前缀重叠”（如 `d` 与 `dd`），报错会指明双方作用域、按键和动作；不同页面间可复用按键，多键序列可共享前缀（如 `gg` 与 `ge`）。
  - 按终端实际输出的字符和修饰键匹配，不换算键盘布局：可打印非字母符号直接写结果字符（写 `"!"` 或 `"?"`，写 `<S-1>` 或 `<S-?>` 会报错；大写字母 `"G"` 等价于 `"<S-g>"`，`<S-Space>`、`<S-Tab>` 与 `<C-S-*>` 保持独立）。传统终端可能无法区分 `Ctrl-i` 与 `Tab`、`Ctrl-m` 与 `Enter`（Unix 终端支持时自动启用 Kitty 键盘协议消歧）。设计细节见[按键事件与冲突检测设计](feature_design/keymap_zh.md)。

### 自定义主题（`theme.yaml`）

可将 [`contrib/themes/`](../contrib/themes/) 中的任意预设（`default.yaml`、`ansi.yaml`、`classic.yaml`、`dracula.yaml`、`gruvbox_dark.yaml`、`catppuccin_latte.yaml`）复制为 `CONFIG_ROOT/theme.yaml`，也可只填写需要覆盖的平铺语义字段（`text`、`muted`、`accent`、`border`、`selection`、`ok`、`warn`、`error`、`info`，未填写项自动继承内置默认值）。修改后重启 `clashtui` 生效。

## 命令行模式

无需进入 TUI，适合脚本与 `cron` 定时任务（完整参数及 `--generate-shell-completion` 补全生成见 `clashtui --help`）：

```sh
# 订阅管理（Profile）
clashtui profile select                              # 查看当前激活订阅
clashtui profile list [--name-only] [--type file|url|template]
clashtui profile select --name "我的订阅"             # 切换激活订阅
clashtui profile update --name "我的订阅"             # 更新指定订阅
clashtui profile update --all [--with-proxy] [--type url]
clashtui profile update --all --without-proxyprovider # 将 proxy-providers 内联渲染（仅 Mihomo，不改数据库）

# 代理模式（支持 Mihomo 及自定义 sing-box clash_mode）
clashtui mode                                        # 查看当前模式
clashtui mode rule                                   # 切换模式（如 rule / global / direct）

# 核心服务
clashtui service status
clashtui service start
clashtui service stop
clashtui service restart                             # 硬重启（调用 scripts.json 的 restart_core）
clashtui service restart --soft                      # 软重启（调用 Mihomo POST /restart 接口）
clashtui service reload                              # 重载运行中服务的配置
```

## 升级与日常维护

### 升级程序

```sh
# Linux / macOS：升级 ClashTui 与已安装的核心（用户模式无需 sudo -v）
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --upgrade -y

# 仅升级 ClashTui，保留现有核心二进制
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --upgrade --no-core-upgrade -y

# 升级到含预发布版在内的最新 release
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --upgrade --prerelease -y
```

Windows 下若本次有新版 `clashtui` 需要覆盖，运行升级命令前请先退出 `clashtui`（本地 `clashtui -V` 已是目标版本时会自动跳过）：

```powershell
# Windows：升级 ClashTui 与已安装的核心（自定义目录加 -InstallDir 'D:\Tools\ClashTui'）
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -Upgrade -y"

# 仅升级 ClashTui，保留现有核心二进制
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -Upgrade -NoCoreUpgrade -y"

# 升级到含预发布版在内的最新 release
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -Upgrade -Prerelease -y"
```

- **自动识别**：未传 `--is-user` 或 `--core` / `-Core` 时，脚本自动沿用唯一的 Unix 系统/用户安装目录（两处同时存在时需传 `--is-user` 指定用户目录）或 Windows 默认的 `%LOCALAPPDATA%\ClashTui`（自定义目录需传 `-InstallDir`，若 `config.yaml` 指向其他目录则预检直接报错退出），并只升级其中已安装的核心。
- **版本对应**：`clashtui` 与 `contrib.tar.gz` 始终使用同一 release 标签（`--version <tag>` / `-Version <tag>` 可固定标签，与 `--prerelease` / `-Prerelease` 互斥）；升级的核心始终获取各自上游最新正式版。
- **运行中服务**：Linux / macOS 升级核心后执行 `clashtui service restart` 加载新二进制。Windows 下运行中的核心服务（`clashtui_mihomo` / `clashtui_singbox`）在下载阶段保持在线，并在核心二进制或 `rules-dat` 更新落盘时自动重启。

### 配置保留与重置

重装或升级会同步更新内置脚本 `scripts/*`（及 Unix 服务单元），默认保留现有的 `config.yaml`、`scripts.json`、运行中的核心配置、`core_override_config.*`、`template_proxy_providers.yaml` 及 `templates/*`。

传入 `--reset-config`（Windows 为 `-ResetConfig`；单独运行可保留现有二进制仅恢复默认配置，也可与 `--upgrade` / `-Upgrade` 组合使用）可将 `config.yaml`、`scripts.json`、核心配置与 `core_override_config.*` 重置为安装默认值：

```sh
# Linux / macOS（用户模式无需 sudo -v）
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) --reset-config -y
```

```powershell
# Windows（自定义目录加 -InstallDir 'D:\Tools\ClashTui'）
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -ResetConfig -y"
```

被覆盖的内置脚本和被重置的配置文件若内容有变，会先备份为 `<文件名>.bak.N`（内容相同不重复备份）。`profiles/`、`templates/`、`template_proxy_providers.yaml`、`clashtui.db`、`keymap.yaml` 与 `theme.yaml` 不会被覆盖。

### 卸载

卸载会停止并移除所选核心服务与二进制程序，同时保留配置、备份、日志及 Unix 系统账号（Windows 下若已注册核心服务，请以管理员身份运行 PowerShell）：

```sh
# Linux / macOS（用户模式无需 sudo -v；系统与用户目录同时安装过时，加 --is-user 指定卸载用户目录）
sudo -v && bash <(curl -fsSL https://github.com/JohanChane/clashtui/releases/latest/download/install) -u -y
```

```powershell
# Windows（自定义目录加 -InstallDir）
iex "& {$(irm https://github.com/JohanChane/clashtui/releases/latest/download/install.ps1)} -u -y"
```

### 本地仓库与进阶参数

在克隆的本地仓库中可直接运行 `bash installs/install [OPTIONS]` 或 `.\installs\install.ps1 [OPTIONS]`（完整说明见 `--help` / `-Help`）：

- **本地 `contrib` 与二进制指定**：默认从对应 release 标签下载 `contrib.tar.gz` 与 `clashtui`；显式传入 `--contrib-dir <PATH>` / `-ContribDir <PATH>`（须含 `scripts/`、`default_configs/`、`templates/`）可使用本地 `contrib` 目录，传入 `--clashtui-bin <PATH>` / `-ClashtuiBin <PATH>` 可直接安装本地编译的 `clashtui` 可执行文件。
- **服务管理器与仓库指定**：Unix 可用 `--service-controller auto-detect|systemd|openrc|launchd` 指定服务后端（OpenRC 用户服务写入 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`，无需 `sudo`）；`--repo <owner/repo>` / `-Repo <owner/repo>` 可更换 ClashTui 下载仓库。

## 订阅（Profile）类型

订阅原始文件存放在 `CONFIG_ROOT/<core>/profiles/` 下，不受 override 修改；仅在切换或更新激活订阅、写出 `<install_dir>/<core>/config/config.*` 时才会深合并 `core_override_config.*`。

1. **File**：直接引用本地 YAML（Mihomo）或 JSON（sing-box）配置文件。
2. **URL**：关联远程订阅链接，更新时同步拉取其引用的 `proxy-providers` 资源。
3. **Template**：用模板定义 DNS、路由和入站骨架（`mihomo/templates/` 内置 `generic_tpl.yaml`、`generic_tpl_with_filter.yaml`、`generic_tpl_with_all.yaml`、`generic_tpl_with_ruleset.yaml`；`sing-box/templates/` 内置 1.12+ `v1.12-tun_common_tpl.json`、`v1.12-tun_bypass_tpl.json`），结合 `template_proxy_providers.yaml` 中的订阅地址，将 `${PPG.分组名}` 等占位符自动展开为完整配置。

## 配置文件参考

### 配置目录结构（`CONFIG_ROOT`）

```text
~/.config/clashtui/                 # Windows 为 %APPDATA%\clashtui
├── clashtui.db                     # 当前核心类型、订阅列表与选中状态
├── clashtui.log                    # 运行日志
├── config.yaml                     # 核心路径、服务名与请求超时
├── scripts.json                    # 必需：服务、剪贴板、编辑器与目录打开命令
├── scripts/                        # 内置平台辅助脚本
├── keymap.yaml                     # 自定义快捷键（可选）
├── theme.yaml                      # 自定义主题配色（可选）
├── mihomo/
│   ├── core_override_config.yaml
│   ├── profiles/
│   ├── templates/
│   └── template_proxy_providers.yaml
└── sing-box/
    ├── core_override_config.json
    ├── profiles/
    ├── templates/
    ├── proxy-providers/            # 模板订阅节点缓存（按需自动生成）
    └── template_proxy_providers.yaml
```

### `config.yaml`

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
    config_dir: /opt/clashtui/sing-box/config
    bin_path: /opt/clashtui/sing-box/sing-box
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

### `core_override_config.yaml` 与 `core_override_config.json`

双核心均对激活配置做递归深合并：**对象 / Mapping** 递归合并（override 同名字段覆盖，原订阅独有字段保留），**数组 / Sequence** 整体替换，**标量**直接覆盖。

- **Mihomo（`mihomo/core_override_config.yaml`）**：常用于固定 `mixed-port: 7890`、`allow-lan: false`、`mode: Rule`、`log-level: info`。
- **sing-box（`sing-box/core_override_config.json`）**：常用于固定 `experimental.clash_api`、`inbounds`、`log`。由于 `sing-box` 无全局 `allow-lan` 开关（`Settings` 页不显示 `Allow LAN`），开放局域网接入需将对应 `inbound` 的 `"listen"` 改为 `"0.0.0.0"`（或 `"::"`），再到 `File`（`2`）对当前订阅按 `Enter` 重新应用。

### 终端编辑器与目录浏览器（`scripts.json`）

`File` 页编辑操作（`e` / `E`）与打开目录快捷键（`<C-g> c` / `<C-g> m`）调用 `CONFIG_ROOT/scripts.json` 中的 `edit_file` 与 `open_dir`（默认打开系统桌面关联程序）。在 SSH 或终端工作流下改用 `nvim` 与 `yazi`（须在 `PATH` 中或填绝对路径），需将 `"mode"` 设为 `"interactive"` 并重启 `clashtui`：

```json
{
  "id": "edit_file",
  "cmd": { "program": "nvim", "args": ["${path}"], "mode": "interactive" }
},
{
  "id": "open_dir",
  "cmd": { "program": "yazi", "args": ["${path}"], "mode": "interactive" }
}
```

完整动作协议与桌面软件配置见[编辑文件与打开目录](script/files_clipboard_zh.md#编辑文件与打开目录)、[核心服务与自定义菜单](script/service_zh.md)及[配置字段参考](script/reference_zh.md)。

## 权限与日志

- **Unix 组权限**：Linux / macOS 系统安装通过系统用户组授权核心 `config_dir` 读写；当写入 `config_path` 或缓存资源遇到 `PermissionDenied` 时，ClashTui 按需提示修复目标路径组权限（若组身份尚未生效则直接提示重新登录）。
- **日志排障**：日志写入 `CONFIG_ROOT/clashtui.log`，可通过 `clashtui -v`（info）或 `clashtui -vv`（debug）提高输出级别。

## 常见问题

- **系统模式下核心启动后无法下载规则或 GeoIP 文件？**
  系统模式默认开启 TUN，可能在规则尚未就绪时拦截核心自身的下载请求。临时切到直连模式（`clashtui mode direct`），待下载完成后再切回规则模式（`clashtui mode rule`）。
- **启动后界面没有数据？**
  确认对应核心服务已启动（按 `7` 进入 `CoreSrvCtl` 启动）。
- **弹窗提示 "core mismatch"？**
  后台运行的核心与 `clashtui.db` 记录的 `core_type` 不一致。按 `7` 进入 `CoreSrvCtl` 选择 `Switch Core`（会自动停掉当前核心并退出），重新运行 `clashtui` 即可。
