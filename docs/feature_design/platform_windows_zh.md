# Windows 平台设计

## Support Windows

### Windows Core 文件结构

ClashTui Core 的文件结构设计 (System mode, e.g. `C:\Program Files\clashtui`):

```
.
├── bin
│   └── clashtui.exe
├── mihomo
│   ├── config                          # Core Config Dir
│   │   └── config.yaml                 # Core Config Path
│   └── mihomo.exe    # OR a link
└── sing-box
    ├── config                          # Core Config Dir
    │   └── config.json                 # Core Config Path
    └── sing-box.exe  # OR a link
```

User mode 的默认路径是 `%LOCALAPPDATA%\clashtui` (e.g. `C:\Users\<User>\AppData\Local\clashtui`)。

System mode 的默认路径是 `D:\ClashTui`

ClashTui 的配置文件结构同 Linux/macOS, 存放在 `%APPDATA%\clashtui` (e.g. `C:\Users\<User>\AppData\Roaming\clashtui`).

和 Linux/macOS 类似, Windows 也可使用 symlink 指向二进制路径 (`mklink` / `mklink /D`), 但需要 Administrator 权限。如果用户没有管理员权限, 可以直接放置 `.exe` 文件。

### 文件权限和服务权限

ClashTui core 的文件不要安装在 `C:/Program Files` 和  `C:/Program Files (x86)` 等, 以避免一些文件权限问题。

需要有自动提权的机制, 因为启动需要 TUN 的 Core Service 时, 需要管理员权限。

### Core services 管理 (nssm)

因为一个普通的二进制文件是无法做成一个 Windows service 的, 所以 clashtui 使用一个轻量的方案：[nssm](https://nssm.cc/) (Non-Sucking Service Manager) 来管理 Windows 服务。

**依赖**: 用户需安装 nssm（通过 `scoop install nssm` 或 [nssm.cc/download](https://nssm.cc/download)）。

#### systemd vs launchd vs nssm 对比

| 操作            | Linux (systemd)                          | macOS (launchd)                               | Windows (nssm CLI)                                     |
|-----------------|------------------------------------------|-----------------------------------------------|--------------------------------------------------------|
| **System Mode** |                                          |                                               |                                                        |
| 安装服务        | `sudo systemctl link <unit>`             | `sudo launchctl bootstrap system <plist>`      | `nssm install <name> <exe> <args...>` (需 Administrator)|
| 卸载服务        | `sudo systemctl disable <name>`          | `sudo launchctl bootout system/<name>`         | `nssm remove <name> confirm` (需 Administrator)         |
| 启动服务        | `sudo systemctl start <name>`            | `sudo launchctl bootstrap system <plist>`      | `nssm start <name>` (需 Administrator)                  |
| 停止服务        | `sudo systemctl stop <name>`             | `sudo launchctl bootout system/<name>`         | `nssm stop <name>` (需 Administrator)                   |
| 重启服务        | `sudo systemctl restart <name>`          | 先 bootout 再 bootstrap                         | `nssm restart <name>`                                  |
| 查看状态        | `systemctl is-active <name>`             | `sudo launchctl print system/<name>`           | `nssm status <name>` → 解析 SERVICE_RUNNING/STOPPED     |
| TUN 权限        | `setcap` (Linux capabilities)            | root 运行 (无 setcap)                           | Administrator 运行即可 (LocalSystem 默认)                |

关键差异:
- **nssm 包装器**: nssm 将 mihomo/sing-box 包装为合法 Windows 服务，正确响应 SCM 事件。
- **CLI 调用**: clashtui 通过 `std::process::Command` 调用 `nssm.exe`，与调用 `systemctl` 的方式一致。
- **崩溃重启**: nssm 内置崩溃重启支持，无需额外配置。

ClashTui 会用的 nssm 命令 (下面的需要的信息从 ClashTui config 中取得即可):

```powershell
nssm install <servicename> <app> [<args> ...]
nssm {remove | stop | restart | status} [<servicename>]
```

clashtui 调用 nssm CLI (与 systemctl 类似):

```powershell
# mihomo
nssm install clashtui_mihomo "C:\Program Files\clashtui\mihomo\mihomo.exe" -d "C:\Program Files\clashtui\mihomo\config"

# sing-box
nssm install clashtui_singbox "C:\Program Files\clashtui\sing-box\sing-box.exe" -D "C:\Program Files\clashtui\sing-box\config" -c "C:\Program Files\clashtui\sing-box\config\config.json" run
```

#### CoreSrvCtl 新增操作

由于 nssm 不像 Linux/macOS 那样有 Service 文件, 它只是命令。为了用户方便操作, ClashTui CoreSrvCtl tab 在 Windows 上额外提供以下操作:

**1. Install Srv (安装服务)**

- 调用 nssm CLI: `nssm install <name> <bin_path> <launch_args...>`
- 安装后服务状态变为 `installed`
- nssm 内置崩溃重启和日志管理

**2. Uninstall Srv (卸载服务)**

- 调用 nssm CLI: `nssm remove <name> confirm`
- nssm 自动停止运行中的服务再卸载
- 卸载后服务状态变为 `uninstalled`

**3. Toggle System Proxy (切换系统代理)**

参考 clashtui v0.2.3 的实现, 通过修改 Windows 注册表实现系统代理的开关:

| 接口                  | 操作                                                                |
|-----------------------|--------------------------------------------------------------------|
| 检查系统代理状态       | 读取 `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings\ProxyEnable` (REG_DWORD): `0` = disabled, `1` = enabled |
| Enable system proxy   | `ProxyEnable` → `1`; `ProxyServer` → `127.0.0.1:<port>`; `ProxyOverride` → `<-loopback>`; 广播 `WM_SETTINGCHANGE` |
| Disable system proxy  | `ProxyEnable` → `0`; 广播 `WM_SETTINGCHANGE`                        |

代理端口从 core 的 mixed 端口获取 (通常是 `7890`, 实际上还是要通过配置取得实际的 external controler), 通过 REST API `GET /configs` 读取 mixed inbound 的 `listen_port`。

实现方式: 通过 `winreg` crate 直接操作注册表, 或调用 `reg.exe` 命令行 (推荐 `winreg` crate 以获得更好的错误处理)。修改注册表后需调用 `SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, ...)` 通知系统刷新代理设置。

#### CoreSrvCtl 操作列表 (Windows)

CoreSrvCtl tab 的操作列表:

| 操作             | 说明                                           |
|------------------|------------------------------------------------|
| Stop Service     | 停止当前 core 的 service                       |
| Start Service    | 启动当前 core 的 service                       |
| Install Srv      | 通过 nssm 安装当前 core 为 Windows Service      |
| Uninstall Srv    | 通过 nssm 卸载当前 core 的 Windows Service       |
| Toggle SysProxy  | 切换系统代理 (enable/disable)                   |

#### 服务状态

| 状态           | 含义                                |
|----------------|-------------------------------------|
| `active`       | 服务正在运行                         |
| `inactive`     | 服务已安装但未运行                    |
| `installed`    | Windows Service 已注册 (但未启动)        |
| `uninstalled`  | 未找到 Windows Service (需要 Install)    |
| `?`            | 无法确定状态 (如权限不足)         |

状态检测优先级:
1. 调用 `nssm status <service_name>` 获取状态字符串
2. `SERVICE_RUNNING` → `"active"`, `SERVICE_STOPPED` / `SERVICE_PAUSED` → `"inactive"`
3. nssm 返回错误 (服务不存在) → `"uninstalled"`

### Install Script

为了降低 Windows 用户的部署门槛, 提供一个 PowerShell 安装脚本 (`installs/install.ps1`) 完成以下操作:

#### 使用方式

```powershell
# 默认安装到 D:\ClashTui
.\installs\install.ps1

# 安装到自定义目录 (Core Directory)
.\installs\install.ps1 -InstallDir "D:\MyTools\ClashTui"  # 检查一下 InstallDir, 路径不允许有空格。同时检查这个目录 ClashTui 是否有权限 (e.g. `C:/Program Files`)
```

**因为 ClashTui 已经支持 install core service 了, 所以 install.ps1 不需要安装 Core service。**

### Windows 文件路径的格式

统一使用 `D:/Foo/Bar` 的格式, 而不使用 `D:\\Foo\\Bar` 的形式 (觉得不好看, 和不方便处理)。


## Windows cmd 字符串的生成的问题分析与解决方案 (三个主要的问题)

### 1. `canonicalize()` 注入 `\\?\` 前缀

`init()` 中对 `DATA_DIR` 调用了 `canonicalize()`，Windows 上会给路径加上 `\\?\` 前缀（verbatim path）。所有派生路径（`core_data_dir`、profile path 等）全部继承此前缀。explorer / cmd 不认 `\\?\` 格式。

**日志证据：**
```
core_data_dir=\\?\C:\Users\johan\AppData\Roaming\clashtui\mihomo
```

**解决：** `canonicalize()` 后使用 [dunce](https://lib.rs/crates/dunce) 取得 app 支持的 path。

References:
-   [std::fs::canonicalize returns UNC paths on Windows, and a lot of software doesn't support UNC paths](https://github.com/rust-lang/rust/issues/42869)

### 2. Rust `Command::args` 对含引号参数的二次转义

模板经 `%s` 替换后拼出一个含引号的完整命令字符串（如 `start "" "C:\..."`），作为单个参数传给 `Command::args`。Rust 在构造 `CreateProcessW` 命令行时会对含引号的参数再次转义，导致 `cmd /c` 解析出的实际命令错误。

**正确的参数传递方式**（arg 分开传）：
```rust
spawn("cmd", vec!["/c", "start", "", path])
```

**有问题的做法**（arg 内嵌引号）：
```rust
spawn("cmd", vec!["/c", "start \"\" \"C:\\path\""])
```

**解决方法：** 使用 `raw_arg` 绕过 Rust 的二次转义，将命令字符串原样传给 `CreateProcessW`：
```rust
use std::os::windows::process::CommandExt;
let safe_path = path.replace('\\', "/");
let replaced = template.replace("%s", &safe_path);
Command::new("cmd")
    .raw_arg("/c")
    .raw_arg(replaced)   // 原样，不二次转义
    .spawn()?;
```

**之前为什么没触发：** HEAD 版本里空字符串 fallback 用的是 arg 分开传的方式，没问题。但 `Default for Extra` 返回的非空模板走的是拼接路径，同样存在这个 bug——只是用户要么被 bug#1 挡住了，要么配了自定义命令绕过了。

### 3. `explorer.exe` 退出码 1

从子进程以 `explorer "path"` 形式调用 explorer.exe 返回退出码 1（失败）。Windows 上正确做法是用 `cmd /c start "" "path"`（走 ShellExecute）。

### Windows 路径问题的解决方案

因为只是 `%s` 替换为 path, 我觉得只需解决 path 在命令字符串中不出错即可。而且这种问题一般只会出现在 Windows, Unix Like 基本不会有这样的问题。所以 Windows path 只需要解决以下问题即可:
-   Windows path, 在命令行字符串中时, 使用 `C:/Users/Foo` 的格式, 不要使用 `C:\\Users\\Foo`, 防止转义的问题。
-   对于 canonicalize 的 UNC paths 问题, 只要将 path 传给 cmd 命令时, 才将 UNC paths 转换为 cmd 命令支持的 path (很多 app 不支持 UNC paths)
-   不要以 `explorer "path"` 运行命令, 要以 `cmd /c start "" "path"` 的方式运行命令
-   为防止 Command::args 对引号参数的二次转义, 使用 raw_arg

## serde_yaml 与 Windows BOM

```
❯ ./clashtui
Failed to load Config
Failed to parse \\?\C:\Users\johan\AppData\Roaming\clashtui\config.yaml
```

是因为 serde_yaml 处理有 BOM 的文件时会出错。

临时的解决方案是: install.ps1 生成非 BOM 的文件, 更好的做法是在 clashtui rust 代码中处理。
