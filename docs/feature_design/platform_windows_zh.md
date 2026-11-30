# Windows 平台设计

## 目录结构与路径约定

Core 目录结构（System 模式默认 `D:\ClashTui`，User 模式默认 `%LOCALAPPDATA%\clashtui`）：

```
.
├── bin
│   └── clashtui.exe
├── mihomo
│   ├── config                          # Core Config Dir
│   │   └── config.yaml                 # Core Config Path
│   └── mihomo.exe                      # 或软链接
└── sing-box
    ├── config                          # Core Config Dir
    │   └── config.json                 # Core Config Path
    └── sing-box.exe                    # 或软链接
```

- **配置目录**：结构同 Linux/macOS，位于 `%APPDATA%\clashtui`（如 `C:\Users\<User>\AppData\Roaming\clashtui`）。
- **二进制放置**：有 Administrator 权限时可用 `mklink` / `mklink /D` 创建软链接，无管理员权限时直接放置 `.exe`。
- **路径与权限要求**：避免将 Core 安装在 `C:/Program Files` 或 `C:/Program Files (x86)` 以规避目录写权限问题；启动启用 TUN 的 Core 服务需要管理员权限，因此需具备自动提权机制。配置文件中的路径统一采用正斜杠格式（如 `D:/Foo/Bar`），便于处理且避免反斜杠转义问题。

## Core 服务管理（`nssm`）

普通可执行文件无法直接响应 Windows SCM 事件，因此使用轻量服务包装器 [nssm](https://nssm.cc/)（通过 `scoop install nssm` 或 [nssm.cc/download](https://nssm.cc/download) 安装）将 `mihomo` / `sing-box` 注册为 Windows 服务，自带崩溃重启与日志管理。ClashTui 通过 `std::process::Command` 调用 `nssm.exe`。

### `systemd` / `launchd` / `nssm` 对比（System 模式）

| 操作 | Linux (`systemd`) | macOS (`launchd`) | Windows (`nssm` CLI) |
|---|---|---|---|
| 安装服务 | `sudo systemctl link <unit>` | `sudo launchctl bootstrap system <plist>` | `nssm install <name> <exe> <args...>`（需 Administrator） |
| 卸载服务 | `sudo systemctl disable <name>` | `sudo launchctl bootout system/<name>` | `nssm remove <name> confirm`（需 Administrator） |
| 启动服务 | `sudo systemctl start <name>` | `sudo launchctl bootstrap system <plist>` | `nssm start <name>`（需 Administrator） |
| 停止服务 | `sudo systemctl stop <name>` | `sudo launchctl bootout system/<name>` | `nssm stop <name>`（需 Administrator） |
| 重启服务 | `sudo systemctl restart <name>` | 先 `bootout` 再 `bootstrap` | `nssm restart <name>` |
| 查看状态 | `systemctl is-active <name>` | `sudo launchctl print system/<name>` | `nssm status <name>` → 解析 `SERVICE_RUNNING` / `STOPPED` |
| TUN 权限 | `setcap`（Linux capabilities） | `root` 运行 | Administrator 运行（默认 `LocalSystem`） |

`nssm` 调用示例（参数从 ClashTui 配置读取）：

```powershell
# 通用格式
nssm install <servicename> <app> [<args> ...]
nssm {remove | stop | restart | status} [<servicename>]

# mihomo / sing-box 注册示例
nssm install clashtui_mihomo "C:\Program Files\clashtui\mihomo\mihomo.exe" -d "C:\Program Files\clashtui\mihomo\config"
nssm install clashtui_singbox "C:\Program Files\clashtui\sing-box\sing-box.exe" -D "C:\Program Files\clashtui\sing-box\config" -c "C:\Program Files\clashtui\sing-box\config\config.json" run
```

### CoreSrvCtl 操作与状态

`nssm` 没有静态服务描述文件，CoreSrvCtl 在 Windows 上提供以下操作：

| 操作 | 行为 |
|---|---|
| `Start Service` / `Stop Service` | 启动 / 停止当前 Core 服务 |
| `Install Srv` | 执行 `nssm install <name> <bin_path> <launch_args...>`，完成后状态变为 `installed` |
| `Uninstall Srv` | 执行 `nssm remove <name> confirm`（自动先停止运行中的服务），完成后状态变为 `uninstalled` |
| `Toggle SysProxy` | 读写注册表切换系统代理（见下表） |

系统代理注册表项（`HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`，代理端口通过 `GET /configs` 读取 mixed inbound 的 `listen_port`，通常为 `7890`；推荐用 `winreg` crate 或 `reg.exe`，修改后调用 `SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, ...)` 刷新系统设置）：

| 动作 | 注册表操作 |
|---|---|
| 查询状态 | 读取 `ProxyEnable`（`REG_DWORD`）：`0` = 禁用，`1` = 启用 |
| 启用代理 | `ProxyEnable` → `1`；`ProxyServer` → `127.0.0.1:<port>`；`ProxyOverride` → `<-loopback>`；广播 `WM_SETTINGCHANGE` |
| 禁用代理 | `ProxyEnable` → `0`；广播 `WM_SETTINGCHANGE` |

服务状态与 `nssm status <service_name>` 映射：

| 状态 | 判定来源 / 含义 |
|---|---|
| `active` | `SERVICE_RUNNING`（服务运行中） |
| `inactive` | `SERVICE_STOPPED` / `SERVICE_PAUSED`（已安装但未运行） |
| `installed` | Windows Service 已注册但尚未启动 |
| `uninstalled` | `nssm` 返回服务不存在错误（需执行 Install） |
| `?` | 无法确认状态（如权限不足） |

## 安装脚本（`installs/install.ps1`）

```powershell
# 默认安装到 D:\ClashTui
.\installs\install.ps1

# 指定安装目录（路径不可含空格，且需检查 ClashTui 具备写权限）
.\installs\install.ps1 -InstallDir "D:\MyTools\ClashTui"
```

ClashTui 内置 Core 服务安装操作，因此 `install.ps1` 不负责注册服务。

## Windows 命令字符串与路径三类问题

模板命令只做 `%s` 路径替换，Windows 下需处理三个问题：

### 1. `canonicalize()` 注入 `\\?\` 前缀

`init()` 对 `DATA_DIR` 调用 `canonicalize()` 时，Windows 会返回 `\\?\` verbatim UNC 路径（如 `\\?\C:\Users\johan\AppData\Roaming\clashtui\mihomo`），所有派生路径都会继承该前缀，而 `explorer`、`cmd` 等程序无法识别。

**方案**：传给外部命令前通过 [dunce](https://lib.rs/crates/dunce) 转为常规路径（参见 [rust-lang/rust#42869](https://github.com/rust-lang/rust/issues/42869)）。

### 2. `Command::args` 对内嵌引号二次转义

模板替换 `%s` 后生成带引号的整段命令（如 `start "" "C:\..."`）。若将该字符串传给 `Command::args`，Rust 构造 `CreateProcessW` 命令行时会二次转义内部引号，导致 `cmd /c` 解析错误（此前空串 fallback 采用独立参数 `vec!["/c", "start", "", path]` 未触发，但 `Default for Extra` 的非空模板走拼接分支同样受影响）。

**方案**：将路径反斜杠统一替换为 `/`，并用 `CommandExt::raw_arg` 原样传给 `CreateProcessW`：

```rust
use std::os::windows::process::CommandExt;
let safe_path = path.replace('\\', "/");
let replaced = template.replace("%s", &safe_path);
Command::new("cmd")
    .raw_arg("/c")
    .raw_arg(replaced)   // 原样传递，不二次转义
    .spawn()?;
```

### 3. 子进程调用 `explorer "path"` 返回退出码 1

直接执行 `explorer "path"` 会返回退出码 `1`。Windows 下统一改用 `cmd /c start "" "path"`（走 `ShellExecute`）。

## `serde_yaml` 与 UTF-8 BOM

`serde_yaml` 解析带 BOM 的 YAML 文件会报错（如 `Failed to parse ...\config.yaml`）。临时方案是在 `install.ps1` 中生成无 BOM 文件，长期方案是在 ClashTui Rust 侧读取时直接剥离 BOM。
