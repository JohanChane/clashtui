# 安装脚本（Install & Upgrade）设计

## 独立安装树与二进制隔离

安装脚本（Linux / macOS 的 `installs/install` 与 Windows 的 `installs/install.ps1`）将 `clashtui`、`mihomo`、`sing-box` 统一部署到独立安装根目录 `<install_dir>` 下的固定子路径，不向系统包管理器目录写入文件：

| 平台 / 模式 | 安装根目录 `<install_dir>` | ClashTui 主程序 | Mihomo 核心 | sing-box 核心 | CLI 入口（软链接 / `PATH`） |
|---|---|---|---|---|---|
| Linux 系统模式（默认） | `/opt/clashtui` | `<install_dir>/bin/clashtui` | `<install_dir>/mihomo/mihomo` | `<install_dir>/sing-box/sing-box` | 软链接 `/usr/local/bin/clashtui`（仅当不存在时创建） |
| macOS 系统模式（默认） | `/usr/local/opt/clashtui` | `<install_dir>/bin/clashtui` | `<install_dir>/mihomo/mihomo` | `<install_dir>/sing-box/sing-box` | 软链接 `/usr/local/bin/clashtui`（仅当不存在时创建） |
| Linux / macOS 用户模式（`--is-user`） | `~/.local/clashtui` | `<install_dir>/bin/clashtui` | `<install_dir>/mihomo/mihomo` | `<install_dir>/sing-box/sing-box` | 软链接 `~/.local/bin/clashtui`（仅当不存在时创建，并提示用户自行将 `~/.local/bin` 加入 `PATH`） |
| Windows（默认或 `-InstallDir`） | `%LOCALAPPDATA%\ClashTui`（禁止位于 `Program Files` / `Program Files (x86)`） | `<install_dir>\bin\clashtui.exe` | `<install_dir>\mihomo\mihomo.exe` | `<install_dir>\sing-box\sing-box.exe` | 无软链接；提示用户并输出将 `<install_dir>\bin` 加入 `PATH` 的命令供自行执行 |

**设计决策：`<install_dir>` 内的二进制始终为独立实体文件（拷贝而非软链接）**

- **从 `PATH` 复用时执行拷贝**：即使系统中已通过 `apt`、`pacman`、`brew`、`scoop` 等安装了同名程序，脚本也会解引用后将其**复制**为 `<install_dir>` 下的实体文件（Windows 若装有 Scoop 则通过 `scoop which` 解析真实 `.exe`，避免复制 shim 壳程序）。
- **CLI 入口软链接与 `PATH` 提示（不改 shell 配置与注册表）**：
  - **Unix**：系统模式与用户模式分别在 `/usr/local/bin/clashtui`、`~/.local/bin/clashtui` 既无文件也无软链接（`! -e && ! -L`）时，创建指向 `<install_dir>/bin/clashtui` 的软链接（若已被已有文件或外部软链接占用则保留原状不覆盖）；用户模式下不自动改写 `.bashrc` / `.zshrc`，仅提示用户自行将 `~/.local/bin` 加入 `PATH`。
  - **Windows**：不创建软链接（避免要求管理员权限或开发者模式），也不自动修改注册表环境变量；`<install_dir>\bin` 仅含 `clashtui.exe`（不暴露核心二进制），安装后提示用户并给出将其加入 `PATH` 的命令，由用户自行运行。
- **与包管理器彻底解耦**：
  1. **升级边界清晰**：升级只需替换 `<install_dir>` 下的固定路径文件，无需处理、也绝不改动 `/usr/bin`、`/opt/homebrew/bin` 等包管理器路径，既避免顺着软链接写坏包管理器文件校验，也避免系统更新时被包管理器回盖（反之，用包管理器更新外部核心也不会自动改变 `<install_dir>` 内的副本）。
  2. **核心路径确定**：Unix 服务单元（`systemd` / `openrc` / `launchd`）与 `config.yaml` 的 `bin_path` 均写死 `<install_dir>` 下的绝对路径，核心运行与配置校验不受 `PATH` 顺序影响。仅当用户在终端直接输入 `clashtui` 且外部路径在 `PATH` 中排在 `/usr/local/bin` 或 `~/.local/bin` 之前（或已占用该软链接路径）时，终端入口才按用户 `PATH` 命中外部版本。

## 无状态目录与核心定位

配置目录（`$CLASHTUI_CONFIG_DIR`，Unix 默认 `${XDG_CONFIG_HOME:-$HOME/.config}/clashtui`，Windows 默认 `%APPDATA%\clashtui`）**不保存 `.install.json` 等安装位置收据**，避免维护主程序不读取的额外状态文件，防止用户手动移动目录或手动部署后状态失步。

- **普通安装（`install`）**：
  - 未显式传参时，交互模式按默认值提示用户选择安装位置、核心（`all` / `mihomo` / `sing-box`）、模板与 `rules-dat`；免询问模式（`--no-prompt` / `-NoPrompt`）直接使用默认值（Unix 为 `system` 模式，Windows 为 `%LOCALAPPDATA%\ClashTui` 或显式传入的 `-InstallDir`）。
- **升级（`--upgrade` / `-Upgrade`）、重置配置（`--reset-config` / `-ResetConfig`）与卸载（`--uninstall` / `-Uninstall`）**：
  - **Unix 安装位置探测**：未传 `--is-user` 时直接检查系统目录与 `~/.local/clashtui` 两个固定路径。仅一处存在已装二进制（`bin/clashtui`、`mihomo/mihomo` 或 `sing-box/sing-box`）时自动沿用；两处同时存在时，交互模式询问 `system/user`，`--no-prompt` 默认选 `system` 并打印告警提示用 `--is-user` 指定用户目录。
  - **Windows 安装位置定位**：未传 `-InstallDir` 时检查默认目录 `%LOCALAPPDATA%\ClashTui`——若已存在安装且 `config.yaml` 包含该安装目录路径（或对已有默认目录安装传入 `-ResetConfig`）则免询问直接沿用；否则若检测到 `$CLASHTUI_CONFIG_DIR\config.yaml` 未引用默认安装目录，预检阶段（Preflight）直接报错退出并提示显式传入 `-InstallDir <PATH>`（交互模式下可在目录提示中输入该自定义目录）。
  - **已装核心自动收窄（双端一致）**：未显式传 `--core` / `-Core` 时，检查目标 `<install_dir>` 下已有的核心二进制。若仅安装了单个核心（如只有 `sing-box`），自动只处理该核心；若两个核心均已安装，升级与重置配置免询问按 `all` 处理（交互式卸载仍保留 `all/mihomo/sing-box` 提问以便仅卸载单个核心）；若均未安装则按 `all` 处理。

## 二进制与 `contrib` 资源获取策略

### 1. 二进制获取：`install` 复用 vs `upgrade` 覆盖

- **普通安装（按需复用，缺失才下载）**：按以下三级顺序准备二进制：
  1. `<install_dir>` 目标路径已存在可执行文件：原样保留（`Keep binary`），不下载、不覆盖；
  2. 系统 `PATH` 中存在同名可执行文件：拷贝至 `<install_dir>` 目标路径；
  3. 从 GitHub Releases 下载至临时目录后安装：`clashtui` 从 `--repo`（默认 `JohanChane/clashtui`，仅 `amd64` / `arm64`）下载；`mihomo` 与 `sing-box` 分别从 `MetaCubeX/mihomo`、`SagerNet/sing-box` 下载最新正式版（`latest`）。在 `musl` Linux 系统上，脚本自动为 `clashtui` 与 `sing-box` 选用 `-musl` 归档包（`mihomo` 官方二进制本身为静态链接）。
  - **本地二进制或指定版本例外**：显式传入 `--clashtui-bin <PATH>` / `-ClashtuiBin <PATH>` 时，安装与升级模式均直接校验并复制该本地可执行文件，跳过从 GitHub 下载 `clashtui`。未传该参数但显式传入非 `latest` 的 `--version <TAG>`（`-Version <TAG>`）或 `--prerelease`（`-Prerelease`）时，`clashtui` 跳过 `PATH` 复用并按目标版本比对（仅在本地非 `dirty` 的 `clashtui -V` 已与 `<TAG>` 一致时直接保留），核心二进制仍走三级复用逻辑。
- **升级（`--upgrade` / `-Upgrade`）**：
  - 跳过 `PATH` 复用，在下载前统一比对三个二进制的版本（未传 `--clashtui-bin` / `-ClashtuiBin` 时检查不含 `dirty` 的 `clashtui -V`，核心分别检查 `mihomo -v` 与 `sing-box version`）：若本地版本已与对应 GitHub Release 标签一致，双端均直接保留并跳过该归档包的下载与解压。
  - 附加 `--no-core-upgrade` / `-NoCoreUpgrade`（仅限与升级参数配合）时，仅升级 `clashtui`，核心二进制退回普通安装的保留/复用逻辑。

### 2. `contrib` 资源选择顺序（双端一致）

脚本资源（`scripts/`、`default_configs/`、`templates/`）按以下顺序确定：
1. 显式传入 `--contrib-dir <PATH>` / `-ContribDir <PATH>`：校验并使用该目录，缺失或不完整直接报错，不回退远程下载。
2. 默认（未传 `--contrib-dir` / `-ContribDir` 时）：一律从 ClashTui 同一 Release 标签下载 `contrib.tar.gz` 并解压（即使在本地克隆仓库中直接运行脚本也不会隐式混用工作区 `../contrib`，保证 `clashtui` 二进制与 `contrib` 版本严格一致；Windows 优先调用 `%SystemRoot%\System32\tar.exe`，避开 Git/MSYS2 GNU `tar` 将盘符误判为远程主机的兼容问题）。

## 两阶段落盘、原子替换与配置保留

### 1. 两阶段准备与进程锁预检

脚本先在暂存目录中完成全部外部依赖准备（Unix 使用系统临时目录 `$work`，Windows 使用 `<install_dir>\.staging` 并以 `.staging.lock` 互斥并在退出时清理；包括解压并校验 `contrib`、下载并直接流式提取二进制、按需下载 Mihomo `geoip.metadb` / `GeoSite.dat`、渲染 `config.yaml`），全部成功后才开始写入 `<install_dir>` 与配置目录，避免网络或校验失败留下半成品目录。

Windows 下运行中的 `.exe`（及核心内存映射的 `geoip.metadb` 等数据文件）持有文件锁无法原地覆写，而下载阶段又往往依赖运行中的核心服务提供代理网络访问，因此 `install.ps1` 将锁检查与服务重启分阶段处理：
- **预检阶段（Preflight）**：若本次需要替换 `clashtui.exe` 且文件被占用则立即报错提示先退出 `clashtui.exe`（若本地非 `dirty` 的 `clashtui -V` 已与目标版本一致则无需覆盖，不拦截）；对于核心二进制与 Mihomo `rules-dat`，仅在对应 Windows 服务（`clashtui_mihomo` / `clashtui_singbox`）未安装或已停止（`Stopped`）时检查文件锁以拦截外部手动启动的独立进程。运行中的核心服务在第一阶段下载期间保持运行（传入 `-NoPrompt` 时预检会校验当前用户是否具备该服务的启停权限，避免第二阶段弹出交互式 UAC）。
- **落盘阶段（Phase 2）**：全部资源准备就绪后，若所选核心的二进制或 `rules-dat` 实际发生变更且对应服务正在运行，`install.ps1` 委托 `service.ps1` 停止该服务、等待进程与数据文件句柄释放、原子写入更新后的二进制与 `rules-dat`，随后在 `finally` 中通过 `service.ps1` 重新启动该服务（原本未运行的服务保持停止状态）。

### 2. 同目录临时文件原子替换

写文件统一采用“写入同目录临时文件（Unix 为 `.tmp.XXXXXX`，Windows 为 `.<name>.tmp`）→ 设置权限 → `mv -f` / `Move-Item -Force` 原子重命名”的方式（内容相同时直接跳过）：
- 在 Linux / macOS 上，不能直接 `cp` 原地覆写正在运行的二进制，否则内核会返回 `Text file busy`（`ETXTBSY`）。通过同目录 `mv -f` 替换目录项指向的新 inode，即使核心或 `clashtui` 正在运行也能安全完成二进制替换（核心更新后需重启对应服务以加载新二进制）。

### 3. 重装与升级的文件覆盖边界

重装或升级默认**只更新程序与内置脚本，不覆盖用户已有配置**；仅当显式传入 `--reset-config` / `-ResetConfig` 时才将配置文件重置为安装默认值：

| 文件类别 | 普通安装 / 重装（`install`） | 升级（`--upgrade` / `-Upgrade`） | 附加 `--reset-config` / `-ResetConfig` | `.bak.N` 备份 |
|---|---|---|---|---|
| `<install_dir>` 二进制 | 已有则保留（`clashtui` 指定版本/预发布版除外） | 更新至目标版本（版本/内容一致或 `--no-core-upgrade` 的核心保留） | 随是否为升级模式决定 | 不备份 |
| 内置脚本（`$CONFIG_DIR/scripts/*`） | 同步覆盖更新 | 同步覆盖更新 | 同步覆盖更新 | 内容变化时备份 |
| Unix 服务单元 | 同步覆盖更新 | 同步覆盖更新 | 同步覆盖更新 | 不备份 |
| Mihomo `rules-dat`（启用时） | 已有则保留，缺失才下载 | 重新下载并覆盖更新 | 随是否为升级模式决定 | 不备份 |
| `config.yaml`、`scripts.json`、`<install_dir>/<core>/config/config.*`、`$CONFIG_DIR/<core>/core_override_config.*` | 不存在时写入默认值；**已存在则保留** | **已存在则保留** | **覆盖重置为默认值** | 仅重置且内容变化时备份 |
| `template_proxy_providers.yaml`、`templates/*` | 仅补齐缺失文件，已有文件保留 | 仅补齐缺失文件，已有文件保留 | 保留（不重置） | 不涉及覆盖 |
| `profiles/*`、`clashtui.db`、`keymap.yaml`、`theme.yaml` | 保留 | 保留 | 保留（不重置） | 不涉及覆盖 |

- **路径不一致提示**：未传 `--reset-config` 而保留已有 `config.yaml` 时，若检测到 `config.yaml` 中不包含当前 `<install_dir>` 路径（例如用户更换了安装目录），脚本会打印告警提示传入 `--reset-config` / `-ResetConfig` 重写路径。
- **服务启停边界**：Unix 安装/升级仅写入服务单元（systemd 执行 `daemon-reload`）并配置系统账号与核心配置目录组权限（用户模式使用 `core_override_config_no_tun.*`），Windows 不在安装脚本中注册 `nssm` 服务；双端均不会开启服务自启或自动启动原本未运行的服务（Windows 仅在替换运行中核心的二进制或 `rules-dat` 时自动重启该服务）。
