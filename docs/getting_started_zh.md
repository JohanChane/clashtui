# Clashtui 使用指南

Clashtui 是一个终端工具，用于管理 Mihomo（Clash.Meta）和 sing-box 代理核心。你可以在一个简洁的界面里切换节点、更新订阅、查看连接状态和控制服务启停。

## 获取与安装

从 [GitHub Releases](https://github.com/JohanChane/clashtui/releases) 下载对应平台的二进制文件（如 `clashtui-linux-amd64`），解压后放到 `PATH` 目录即可：

```sh
chmod +x clashtui
sudo mv clashtui /usr/local/bin/
```

## 启动

```sh
clashtui
```

第一次运行会在 `~/.config/clashtui`（Windows 为 `%APPDATA%\clashtui`）下初始化配置目录。启动 TUI、执行 `clashtui service`，或通过 `clashtui profile select --name` / `clashtui profile update` 应用激活配置时，均需存在合法的 `scripts.json`（且为 `mihomo` 与 `sing-box` 均配置 `status_core`；官方安装脚本会自动生成，手动部署可从 `contrib/scripts/` 复制）。

### 指定配置目录

可以用 `--config-dir` 参数（支持 `--config-dir /my/config/path` 与 `--config-dir=/my/config/path`）或 `CLASHTUI_CONFIG_DIR` 环境变量指定其他目录：

```sh
clashtui --config-dir /my/config/path
```

如果可执行文件同目录下存在 `data/` 子目录，会自动使用它（便携模式，适合放 U 盘）。

## TUI 界面

进入 TUI 后，顶部会显示一排标签页，底部有提示栏。

### 标签页

| 按键 | 标签页 | 做什么 |
|------|--------|--------|
| `1` | Status | 查看核心状态：上行/下行速率、内存、运行时间 |
| `2` | Files | 管理订阅（Profile）和模板 |
| `3` | Proxies | 切换代理节点、查看延迟、管理代理组 |
| `4` | Connections | 查看当前所有连接，可关闭单个或全部连接 |
| `5` | Logs | 实时查看核心日志 |
| `6` | Settings | 修改当前运行内核的运行时设置 |
| `7` | CoreSrvCtl | 控制核心服务：启动、停止、重启、自启设置 |

### 快捷键

**全局（所有页面生效）：**

| 快捷键 | 功能 |
|--------|------|
| `1` ~ `7` | 跳到对应标签页 |
| `Tab` / `Shift-Tab` | 下一个 / 上一个标签页 |
| `q` 或 `Ctrl-c` | 退出 |
| `?` | 显示快捷键帮助 |
| `Ctrl-g` 再按 `c` | 打开 ClashTui 核心目录（`~/.config/clashtui/{mihomo,sing-box}`） |
| `Ctrl-g` 再按 `m` | 打开核心配置目录（`config.yaml` 中的 `config_dir`） |
| `Ctrl-g` 再按 `f` | 启动/重启核心服务 |
| `Ctrl-g` 再按 `t` | 关闭所有连接 |

> 其他页面内的快捷键在各标签页中按 `?` 查看。

日志页的 `p` 用于暂停或恢复记录。暂停或切换到其他标签页时会自动断开空闲 WebSocket，恢复捕获后不会补发暂停期间的日志；按 `c` 清空缓冲时会保留当前生效的过滤词。

### 自定义按键

在配置目录的 `keymap.yaml` 中使用 `on / action / desc` 列表格式。Linux 默认路径为 `~/.config/clashtui/keymap.yaml`。只需写需要修改的绑定，未配置的页面和按键继续使用内置默认值。

```yaml
logs:
  - on: "x"
    action: Clear
    desc: 清空日志
  - on: ["g", "e"]
    action: GoBottom
    desc: 跳到末尾
  - on: "<C-j>"
    action: MoveDown

file:
  profile:
    - on: "e"
      action: Edit
      desc: 编辑配置
```

- `on`：单键字符串，或包含两个键的列表。修饰键组合算一个键，例如 `["<C-g>", "c"]`；双键不能写成 `"gg"`。
- 按键记法：`"j"`、`"G"`、`"<Enter>"`、`"<Up>"`、`"<F1>"`；`C-`、`A-`、`S-`、`D-` 分别表示 Ctrl、Alt、Shift、Super。ASCII 大写字母表示 Shift，`"<S-g>"` 与 `"G"` 相同。
- 普通字符直接写；尖括号用于命名键或修饰键组合。`<S>` 无效，大写 S 写 `S` 或 `<S-s>`；单独按 Shift 不能绑定。
- `action`：当前页面的动作。使用平铺名称，例如文件页面的 `Edit`、代理页面的 `SortByDelay`；`action: null` 表示解绑。`desc` 可选，用于 `?` 帮助面板；省略时使用动作的默认说明。
- 相同完整按键序列会替换默认绑定；给同一动作增加新键不会自动删除原键。

按键限制：

- 按终端实际报告的字符和修饰键匹配，保留数字、标点、空格、非 ASCII 字母上的 Shift。`<S-1>`、`1`、`!` 是三个不同绑定，互不覆盖；程序不换算键盘布局。
- 直接绑定生成的字符，Help 使用 `?`。Windows 原生输入后端报告仅带 Shift 的非空白、非控制字符时，先在全局与当前页面的有效按键映射中精确匹配绑定或组合键前缀；未定义时，才以相同字符去掉 Shift 重试。例如 `Char('?') + Shift` 可匹配 `?`，`Char('/') + Shift` 可匹配 `/`，不会猜成 `?`。显式 Shift 绑定仍独立且优先。Ctrl/Alt/Super 组合、空白和命名键不使用此回退。
- 显式 `action: null` 也会阻止对应按键或组合键的回退。禁用的组合键若没有同首键的有效绑定，会在首键处阻止回退，不弹出 Which 面板。解绑后仍可将该键改为有效组合键或交给其他作用域使用，有效精确绑定优先。等待第二键时只查找已选分支，先精确匹配，再尝试字符回退；未匹配则取消组合键。
- macOS/Linux 保持精确匹配，并向支持 Kitty 协议的终端请求键盘消歧。`<S-Space>` 与 `<Space>` 可分别配置，但终端必须报告区别才能分别触发；传统终端也可能无法区分 Ctrl+i 与 Tab、Ctrl+m 与 Enter 等组合。

用 `action: null` 取消某个默认绑定。例如将默认单键 `j` 改为双键 `jj`：

```yaml
logs:
  - on: "j"
    action: null
  - on: ["j", "j"]
    action: MoveDown
```

支持 `app`、`connections`、`proxies`、`srvctl`、`settings`、`logs`、`file.profile`、`file.template`。其中 `file.profile` 和 `file.template` 使用上例的 YAML 嵌套结构。`app` 用于全局快捷键，默认的数字切页、Tab、`q`、`?` 和 `<C-g>` 双键均可修改；同时检查同一 scope 内的冲突，以及每个页面与 `app` 的冲突；不同页面之间可以复用按键。

重复绑定以及单键与双键的前缀冲突（如 `d` 和 `dd`）会阻止启动并显示错误。全局与页面的完整序列相同（如双方都绑定 `gg`），或者一方的单键是另一方的双键前缀，也会报错；错误会指出双方作用域、按键和动作。请修改其中一个绑定，或用 `action: null` 解绑。校验在默认值与用户覆盖合并后进行。`gg` 和 `ge` 仅共享前缀，可以共存。修改配置后需要重启，不支持热加载。

按下双键的第一个键后，底部立即显示 **Which?** 面板，列出可接着按的键和对应说明（优先使用自定义 `desc`）。候选按键排序显示；文件页面使用当前获得焦点的 profile 或 template 配置。按第二键执行后面板关闭；按 Esc 或无匹配键取消，该次输入不会触发其他快捷键。因此普通 `<Esc>` 不能作为双键的第二键。等待第二键时，`q`、`?`、Tab 等也按当前双键处理；取消后再按才执行其单键功能。终端较窄时使用单列，空间不足时显示未展示的候选数量。

默认全局 `<C-g>` 快捷键在所有页面生效。先按 Ctrl+g，which panel 显示下列第二键：

| 第二键 | 动作 |
|---|---|
| `c` | 打开 ClashTui 核心目录（`~/.config/clashtui/{mihomo,sing-box}`） |
| `m` | 打开核心配置目录（`config.yaml` 中的 `config_dir`） |
| `f` | 启动/重启当前核心服务 |
| `t` | 关闭当前核心的所有连接 |

编辑文件和打开目录分别使用 `scripts.json` 的 `edit_file`、`open_dir`，默认调用系统关联程序；配置 `nvim`、`yazi` 等终端工具见[自定义文件编辑器与目录浏览器（`scripts.json`）](#自定义文件编辑器与目录浏览器scriptsjson)，完整说明见[编辑文件与打开目录](script/files_clipboard_zh.md#编辑文件与打开目录)。全局与页面双键可以共享首键：例如 `app` 的 `gp` 与页面的 `gg` 同时有效，Which 面板合并显示双方候选，第二键决定执行哪个动作。应用会为每个页面和文件面板预先合成有效绑定表；执行、Which 和帮助都使用这份表。标签栏始终显示位置序号（1、2、3……），修改或取消切页快捷键不会改变序号。冲突配置在启动时拒绝，不会静默覆盖。等待第二键期间，不会再启动新的双键；Esc 或无匹配键取消双方候选，并消费该次输入。输入框和确认弹窗仍优先处理输入。

帮助面板中可启动全局双键，此时只使用全局候选。帮助内容超出屏幕时，使用 ↑/↓ 或 `j`/`k` 滚动，PageUp/PageDown 翻页，Home/End 跳到首尾；Esc 或其他非滚动按键关闭面板。窄终端使用单列显示。

通过 `app` 自定义全局绑定，合并和解绑规则与页面相同。例如把重启键从 `<C-g> f` 改为 `<C-g> r`，并增加 F1 帮助键：

```yaml
app:
  - on: ["<C-g>", "r"]
    action: RestartCoreService
    desc: 重启核心
  - on: ["<C-g>", "f"]
    action: null
  - on: "<F1>"
    action: Help
```

可用动作：`OpenClashtuiCoreDir`、`OpenCoreConfigDir`、`RestartCoreService`、`CloseAllConnections`、`Quit`、`Help`、`TabNext`、`TabPrev`，以及按页面命名的 `TabStatus`、`TabFile`、`TabProxies`、`TabConnections`、`TabLogs`、`TabSettings`、`TabCoreSrvCtl`。全部使用平铺名称；不支持 shell 命令和动作参数。帮助面板和 which panel 会显示修改后的绑定及说明。

`TabNext` 切换到下一个页面（默认 `<Tab>`）；`TabPrev` 切换到上一个页面（默认 `<S-Tab>`）。两者均在首尾循环，可在 `app` 中修改或解绑。

可以在顶层 `mihomo:` 或 `sing-box:` 下放置同样的页面配置。当前核心的页面配置会替换对应的公共页面配置，然后与内置默认值合并。

仅支持上述列表格式。旧的结构化 Key 映射、`common/submap`、`files/profile` 顶层路径以及嵌套动作（如 `action: { Action: Edit }`）不再支持；请改为 `file.profile` 嵌套页面和 `action: Edit` 这样的平铺动作名。

完整参考见 [`default_keymap.yaml`](../contrib/default_configs/default_keymap.yaml)。文件不存在、为空或内容为 `{}` 时，使用默认按键。

File → Profile 面板中，按 `u`（`Update`）更新当前选中 Profile，按 `U`（`UpdateAll`）一键更新全部 Profile，用 `y s`（`CopySubscription`）复制选中 Profile 的订阅 URL，用 `y p`（`CopyPath`）复制选中 Profile/Template 的路径。脚本配置见[复制到剪贴板](script/files_clipboard_zh.md#复制到剪贴板)。

## 命令行模式

不进入 TUI 也可以用命令操作，适合写脚本或自动化。

### 管理订阅（Profile）

```sh
# 查看当前使用的订阅
clashtui profile select

# 列出所有订阅
clashtui profile list

# 只显示名称
clashtui profile list --name-only

# 按类型筛选：file / url / template
clashtui profile list --type url

# 切换到指定订阅
clashtui profile select --name 我的订阅

# 更新当前订阅
clashtui profile update --name 我的订阅

# 更新全部订阅（包含当前使用的）
clashtui profile update --all

# 更新时走代理
clashtui profile update --all --with-proxy
```

通过上面的命令, 可以结合 [cron](https://wiki.archlinuxcn.org/wiki/Cron) 定时更新 profiles。

### 切换模式

```sh
# 查看当前模式
clashtui mode

# 设置为规则模式
clashtui mode rule

# 设置为全局
clashtui mode global

# 设置为直连
clashtui mode direct
```

### 控制服务

```sh
# 启动服务
clashtui service start

# 停止服务
clashtui service stop

# 硬重启（通过 scripts.json 的 restart_core）
clashtui service restart

# 软重启（通过 API 重载当前配置，不重启进程）
clashtui service restart --soft

# 重载运行中的服务配置
clashtui service reload

# 查看当前核心服务状态
clashtui service status
```

### 升级二进制程序

升级 ClashTui 与代理核心二进制文件请使用官方安装脚本的升级模式。升级默认保留现有配置并自动识别已安装的核心（Unix 单处安装与 Windows 默认目录会自动定位，Windows 自定义安装目录需传 `-InstallDir`；仅升级 ClashTui 可加 `--no-core-upgrade` / `-NoCoreUpgrade`；需将配置重置为默认值并备份 `.bak.N` 可加 `--reset-config` / `-ResetConfig`）：

```sh
# Linux / macOS
bash installs/install --upgrade --yes
```

```powershell
# Windows (PowerShell)
.\installs\install.ps1 -Upgrade -NoPrompt
```

## 订阅（Profile）类型

Clashtui 支持三种订阅方式：

### 1. File 订阅

直接选择一个本地的 YAML（Mihomo）或 JSON（sing-box）配置文件作为订阅。文件不会丢失，Clashtui 只在其基础上做覆盖。

### 2. URL 订阅

输入一个代理订阅链接，Clashtui 会自动下载并追踪更新。更新时会同步下载 proxy-provider 中的资源。

### 3. Template 订阅

最灵活的方式。你写一个模板文件，里面定义好 DNS、路由规则、inbounds 等骨架，然后用 `template_proxy_providers.yaml` 管理各组代理节点。

**Template 工作原理：**

- 模板放在 `mihomo/templates/`（内置：`generic_tpl.yaml`、`generic_tpl_with_filter.yaml`）或 `sing-box/templates/`（内置 1.14+：`tun_common_tpl.json`、`tun_bypass_tpl.json`）目录
- 节点分组定义在 `template_proxy_providers.yaml` 中
- 模板中用 `${PPG.分组名}` 等变量引用节点
- Clashtui 自动将变量展开为具体的代理，生成最终配置文件

一个简单例子——在 Files 标签页中添加一个 Template 类型的 Profile，选择对应的模板文件和 proxy-provider 分组，Clashtui 会自动合成最终可用的配置。

## 配置文件说明

### config.yaml

Clashtui 的主配置，定义核心路径和服务名称：

```yaml
mihomo:
  core:
    config_dir: /opt/clashtui/mihomo/config     # 核心配置目录
    bin_path: /opt/clashtui/mihomo/mihomo       # 核心程序路径
    config_path: /opt/clashtui/mihomo/config/config.yaml  # 最终配置文件路径
  core_service:
    service_name: clashtui_mihomo                # systemd 服务名
sing-box:
  core:
    bin_path: /opt/clashtui/sing-box/sing-box
    config_dir: /opt/clashtui/sing-box/config
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

### core_override_config.yaml

切换 Mihomo 订阅时，该文件会与订阅配置进行**递归深合并**（Mapping 递归合并、Sequence 整体替换、标量直接覆盖）。

```yaml
mixed-port: 7890
allow-lan: false
mode: Rule
log-level: info
```

例如，无论你的订阅里写了什么端口，最终 `mixed-port` 都会是 `7890`。

> 这是 Mihomo 专属的配置。对 sing-box，请编辑 `sing-box/core_override_config.json`。

### core_override_config.json（sing-box）

sing-box 使用深度合并。你只需写要覆盖的部分，其他字段保留订阅的原样。

```json
{
  "experimental": {
    "clash_api": {
      "external_controller": "127.0.0.1:9090",
      "secret": ""
    }
  },
  "inbounds": [
    {
      "type": "mixed",
      "tag": "mixed-in",
      "listen": "127.0.0.1",
      "listen_port": 7890
    }
  ],
  "log": { "level": "info" }
}
```

覆盖规则：
- 对象：递归合并（你的字段覆盖订阅的，订阅独有的保留）
- 数组：整体替换（你写了哪些，最终就是哪些）
- 数字/字符串：直接覆盖

> `sing-box` 没有全局 `allow-lan` 开关（`Settings` 页因此不显示 `Allow LAN`）。如需允许局域网设备接入代理，将对应 `inbound` 的 `"listen": "127.0.0.1"` 改为 `"0.0.0.0"`（或 `"::"`），再到 `File` 页按 `Enter` 重新应用当前 Profile 即可。

### 自定义文件编辑器与目录浏览器（`scripts.json`）

文件页的编辑操作（`e` / `E`）和全局打开目录快捷键（`<C-g> c` / `<C-g> m`）对应 `CONFIG_ROOT/scripts.json` 中的 `edit_file` 和 `open_dir` 动作（默认路径：Linux/macOS 为 `~/.config/clashtui/scripts.json`，Windows 为 `%APPDATA%\clashtui\scripts.json`），默认调用系统关联的桌面程序。

如果想改用 `nvim` 编辑文件、用 `yazi` 打开目录（在无桌面环境的 SSH 终端下同样可用），保留 `"root"` 及其他动作不变，将 `actions` 数组中的 `edit_file` 和 `open_dir` 替换为：

```json
{
  "id": "edit_file",
  "cmd": {
    "program": "nvim",
    "args": [
      "${path}"
    ],
    "mode": "interactive"
  }
},
{
  "id": "open_dir",
  "cmd": {
    "program": "yazi",
    "args": [
      "${path}"
    ],
    "mode": "interactive"
  }
}
```

- 必须设置 `"mode": "interactive"`，Clashtui 才会把当前终端交接给 `nvim` / `yazi`，退出后自动回到 TUI。
- 确保 `nvim` 和 `yazi` 在 `PATH` 中，或在 `"program"` 中填写绝对路径。
- `scripts.json` 仅在启动时读取一次，修改后需重启 Clashtui 生效。

关于桌面软件配置、路径传递规则与完整字段说明，见[编辑文件与打开目录](script/files_clipboard_zh.md#编辑文件与打开目录)和[配置字段参考](script/reference_zh.md)。

### 配置目录完整结构

```
~/.config/clashtui/
├── clashtui.db                     # 数据库：保存订阅列表、当前选择等
├── clashtui.log                    # 日志文件
├── config.yaml                     # 主配置
├── scripts.json                    # 必需：服务、剪贴板、编辑器与目录打开命令
├── scripts/                        # 附带脚本目录
├── keymap.yaml                     # 自定义按键（可选）
├── theme.yaml                      # 自定义主题（可选）
├── mihomo/
│   ├── core_override_config.yaml   # 覆盖配置
│   ├── profiles/                   # 下载或展开后的订阅文件
│   ├── templates/                  # 模板文件
│   └── template_proxy_providers.yaml  # 模板的节点分组
└── sing-box/
    ├── core_override_config.json
    ├── profiles/
    ├── templates/
    ├── proxy-providers/            # 模板订阅节点缓存目录（按需自动创建）
    └── template_proxy_providers.yaml
```

## 核心管理

### 核心服务动作

CoreSrvCtl（按 `7`）从 `CONFIG_ROOT/scripts.json` 列出当前核心的启停、重启、自启及自定义动作，并提供 `Switch Core` 用于停止当前核心并切换 `clashtui.db` 中的 `core_type`，见[核心服务与自定义菜单](script/service_zh.md)。切换核心后重启 Clashtui 即可使用新核心。

Clashtui 会自动检测当前运行的核心类型是否与设置匹配。如果不匹配，会弹窗提示并阻止显示错误数据。

### 文件权限（Linux）

Clashtui 使用系统组权限管理核心目录的访问。启动时会自动检查 `config_dir` 下的文件权限，如需修复会提示你确认。

## 日志

日志写在 `<配置目录>/clashtui.log`。需要排查问题时，可以调高日志级别：

```sh
clashtui -v     # 显示更多信息
clashtui -vv    # 显示调试信息
```

## 常见问题

**非 is-user 模式下核心启动后无法下载规则文件？**
非 `is-user` 安装默认会开启 TUN，可能导致核心无法下载启动时需要的文件（如 rule-set、geoip 等）。临时解决方法是：先将模式切换为 Direct（`clashtui mode direct`），等核心下载完需要的文件后，再切回原来的模式（`clashtui mode rule`）。

**启动后界面上没有数据？**
请确保 Mihomo 或 sing-box 核心已启动。到 CoreSrvCtl 标签页（按 `7`）可以启动服务。

**提示 "core mismatch"？**
说明正在运行的核心和 Clashtui 设置的不一致。到 CoreSrvCtl 标签页切换到要用的核心。Clashtui 会退出，再启动一次即可。

**怎么添加订阅？**
进入 Files 标签页（按 `2`），按 `?` 查看快捷键，默认按 `i` 导入新 Profile，输入名称与订阅 URL 或本地文件路径即可。Clashtui 会自动下载和更新。

**怎么创建 sing-box 模板订阅？**
1. 在 `sing-box/templates/` 下放一个 JSON 模板文件
2. 在 `template_proxy_providers.yaml` 里写好你的节点分组和 URL
3. 在 Files 标签页创建 Template 类型的 Profile，选择刚写的模板

**配置目录里的 profiles 目录是做什么的？**
存放的是你订阅的原始内容。这些文件不会被 override 配置影响——覆盖只在切换订阅、写入核心配置目录时才生效。
