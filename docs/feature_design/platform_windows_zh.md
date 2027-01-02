# Windows 平台设计

## 目录布局与路径约定

Core 目录结构（默认安装路径 `%LOCALAPPDATA%\ClashTui`）：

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
- **安装位置与权限**：`installs/install.ps1` 无条件拒绝 `Program Files` 与 `Program Files (x86)`（含管理员模式），并支持 `-InstallDir` 包含空格的路径（在 `config.yaml` 与 `nssm` 参数中自动安全转义）；手动部署同样应选择当前用户可写目录以免提权写入核心配置。安装脚本不直接注册服务（由 `CoreSrvCtl` 菜单按需安装）；手动部署下使用 `mklink` / `mklink /D` 创建软链接需管理员权限，否则直接放置 `.exe`。Windows 采用 NTFS ACL，Unix 组权限检查为空操作。
- **路径斜杠约定**：配置文件中的路径统一使用正斜杠（`D:/Foo/Bar`），便于阅读且避免反斜杠转义。

## 服务包装（`nssm`）与系统代理脚本

Windows 平台动作由 `scripts.json` 驱动 PowerShell 脚本完成（整体脚本架构见 [script_zh.md](script_zh.md)）：

### 1. Core 服务管理（`coresrvctrl/windows/service.ps1` + `nssm`）

普通控制台二进制无法直接响应 Windows SCM 事件，因此采用轻量服务包装器 [nssm](https://nssm.cc/)（通过 `scoop install nssm` 或 [nssm.cc/download](https://nssm.cc/download) 安装）将 `mihomo` / `sing-box` 注册为 Windows 服务，自带崩溃重启与日志管理。服务注册与自启配置需要管理员权限，日常启停与配置重载则通过服务 DACL 最小授权免 UAC 执行：

- **服务注册、卸载与按用户 DACL 授权**：无静态 unit 文件，CoreSrvCtl 额外提供安装（`nssm install <name> <bin_path> <args...>`，默认设为手动启动）与卸载（`nssm remove <name> confirm`，自动先停止运行中的服务）。安装时通过 `QueryServiceObjectSecurity` / `SetServiceObjectSecurity`（仅更新 `DACL_SECURITY_INFORMATION`）为发起安装的当前用户 SID 授予查询与启停权限（`CCLCSWRPWPLOCRRC`，不含 `DC`/`SD`/`WD`/`WO`）；对尚未写入该权限的存量服务再次执行安装可原地幂等补齐。
- **状态查询与免提权启停（`.NET ServiceController`）**：通过 `System.ServiceProcess.ServiceController` 直接与 Windows SCM 交互——查询状态区分 `Win32Exception(1060)` 为 `missing`（未安装）、`Running` 为 `active`、`Stopped` / `Paused` / `*Pending` 为 `inactive`；`start` / `stop` / `restart` / `reload` 直接由当前用户驱动 SCM 启停后台 `nssm` 服务宿主（无需调用要求管理员令牌的 `nssm` 客户端，使 `sing-box` 切换配置重载及日常启停免弹 UAC），仅在捕获 `ERROR_ACCESS_DENIED (5)` 时按需回退 UAC。
- **UAC 提权错误回传与受管 Job**：安装、卸载、开关自启及回退提权时，脚本通过 `Start-Process -Verb RunAs` 提权自调用，并传入 `-ManagedJob`（将提权子进程纳入调用方 Windows Job 以便超时/取消时统一回收）与临时 `-ErrorLog` 文件路径；提权进程异常退出时将完整报错写入该日志（若在进入脚本前即被外部安全软件终止则输出退出码诊断提示），外层非提权进程读回并写往 `stderr` 供 ClashTui 弹窗诊断后自动清理临时文件。

### 2. 注册表切换系统代理（`coresrvctrl/windows/sysproxy.ps1`）

读写注册表路径 `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`（代理端口取自内核 mixed/HTTP 入站，默认 Mihomo 为 `7890`、sing-box 为 `2080`），修改后调用 `InternetSetOption` 并广播 `WM_SETTINGCHANGE` 通知系统立即刷新：

| 动作 | 注册表变更 |
|---|---|
| 启用代理 | `ProxyEnable`（`REG_DWORD`）→ `1`；`ProxyServer` → `127.0.0.1:<port>`；`ProxyOverride` → `<-loopback>` |
| 禁用代理 | `ProxyEnable` → `0` |

## Windows 路径、进程调用与编码踩坑备忘

1. **`canonicalize()` 注入 `\\?\` 前缀**：Rust `std::fs::canonicalize()` 在 Windows 上返回 `\\?\` verbatim UNC 路径（如 `\\?\C:\Users\...`），`explorer`、`cmd` 等大量外部程序无法识别。将路径传给外部工具前需转为常规路径（如使用 [dunce](https://lib.rs/crates/dunce)，参见 [rust-lang/rust#42869](https://github.com/rust-lang/rust/issues/42869)）。
2. **`CreateProcessW` 引号二次转义**：若用 `%s` 拼接出含引号的整条命令串（如 `start "" "C:\..."`）再作为单个参数传给 `Command::args`，Rust 构造 `CreateProcessW` 命令行时会对内部引号二次转义，导致 `cmd /c` 解析失败。现行 `scripts.json` 改用 `program` + 独立参数数组从源头规避该问题；若确需传递原始命令串，必须改用 `CommandExt::raw_arg`。
3. **打开文件与目录**：从子进程直接调用 `explorer "path"` 会返回退出码 `1`。Windows 下应走 `ShellExecute` 语义（如 `open.ps1` 中的 `Invoke-Item -LiteralPath`，或 `cmd /c start "" "path"`）。
4. **UTF-8 BOM 处理**：
   - Windows PowerShell 5.1 解析含非 ASCII 字符的 `.ps1` 脚本需要保留文件头的 UTF-8 BOM，但脚本向 stdout 输出协议状态（如 `status_core`）时必须强制设为无 BOM UTF-8（`New-Object System.Text.UTF8Encoding($false)`），否则 Rust 状态解析会因首字节 `\u{feff}` 报错。
   - `serde_yml` 解析带 BOM 的 YAML 配置文件会失败，因此生成配置文件时统一使用无 BOM UTF-8（`UTF8Encoding($false)`）。
