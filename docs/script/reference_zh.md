# 配置字段与自定义脚本参考

相关阅读：[快速上手](overview_zh.md) · [核心服务与自定义菜单](service_zh.md) · [编辑文件与剪贴板](files_clipboard_zh.md)

本篇列出 `CONFIG_ROOT/scripts.json` 的全部配置字段、路径写法、自动替换变量，以及自己编写脚本时需要遵守的输入输出规则。

## `scripts.json` 完整结构

```json
{
  "root": "scripts",
  "actions": [
    {
      "id": "start_core",
      "label": "启动核心",
      "cores": ["mihomo", "sing-box"],
      "refresh_core": true,
      "cmd": {
        "program": "/bin/sh",
        "args": ["${root}/coresrvctrl/systemd/service.sh", "--operation", "start", "--scope", "system", "--service-name", "${service_name}"],
        "mode": "auto",
        "output": "error_only",
        "keep_children_on_success": false,
        "timeout_secs": null
      }
    }
  ]
}
```

`scripts.json` 不允许出现未定义的陌生字段，否则启动校验会直接报错。

### 顶层与动作（`actions`）字段

| 字段 | 是否必填 | 说明 |
| --- | --- | --- |
| `root` | 必填 | 脚本根目录（不能为空）。写相对路径（如 `"scripts"`）时基于 `CONFIG_ROOT`，也支持绝对路径。所有命令运行时的工作目录都固定为 `root`。 |
| `actions` | 必填 | 动作配置列表（其中必须为 `"mihomo"` 和 `"sing-box"` 均提供 `status_core`）。 |
| `actions[].id` | 必填 | 动作唯一标识，必须以小写英文字母开头，只能包含 `a-z`、`0-9`、`_`、`-`。 |
| `actions[].label` | 可选 | 在 `CoreSrvCtl` 菜单里显示的名称（填写时不能是纯空白）。省略或设为 `null` 则隐藏；保留动作 `status_core` / `copy` / `edit_file` / `open_dir` 均禁止填写 `label`。 |
| `actions[].cores` | 可选 | 适用的核心列表，可选值为 `"mihomo"`、`"sing-box"`。省略表示两核通用；填写时不能为空数组、不能重复、也不能填 `null`。同 `id` 多条配置的核心范围不能重叠。 |
| `actions[].refresh_core` | 可选 | 动作完成后是否使目标核心的服务/API 状态缓存失效并立即重新探测。默认对核心生命周期动作（`start_core`、`stop_core`、`restart_core`、`reload_core`、`install_core`、`uninstall_core`）为 `true`，其余动作为 `false`。自定义动作如会改变核心运行状态可显式设为 `true`。 |
| `actions[].cmd` | 必填 | 要执行的具体程序与运行方式（见下表）。 |

### 命令（`cmd`）字段与默认值

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `program` | （必填） | 要运行的程序名或路径，不能为空。 |
| `args` | （必填） | 传给程序的参数数组；没有参数时请写 `[]`。 |
| `mode` | `"background"` | 执行模式，可选 `"background"`、`"interactive"` 或 `"auto"`：<br>• `"background"`：留在界面内后台执行并收集输出<br>• `"interactive"`：暂时切出 ClashTui 界面，把终端屏幕和键盘交给命令<br>• `"auto"`：先在后台以非交互模式运行；仅当子进程退出码为 `77` 且当前标准输入为终端时，才切出界面重跑一次（`status_core` 与 `copy` 均必须为 `"background"`，禁止设为 `"interactive"` 或 `"auto"`） |
| `output` | `"error_only"` | 在后台完成时生效（含 `"mode": "background"`，以及 `"auto"` 在第一阶段直接结束；`"mode": "interactive"` 禁止显式搭配 `"show"` / `"raw_stdout"`）：<br>• `"error_only"`：退出码为 `0` 时静默不展示；失败或非 `0` 退出时在界面（或 CLI 错误输出）展示转义后的输出诊断<br>• `"show"`：无论成功或失败均展示转义后的命令输出，供用户阅读（无输出时展示退出状态；CLI 下打印到标准输出）<br>• `"silent"`：隐藏捕获的输出正文，仅在命令失败时报告退出状态<br>• `"raw_stdout"`：退出码为 `0` 时将标准输出**不经转义**原样直通给宿主终端（供终端解释控制序列，目前用于 `copy` 的 **OSC 52** 剪贴板写入，不作为界面文本展示），非空标准错误单独展示诊断；失败或超过 `2 MiB` 上限时直接报错且不向终端发送任何输出 |
| `keep_children_on_success` | `false` | 默认命令一结束就清理它启动的全部子进程。设为 `true` 时，仅当命令**成功退出**才允许它拉起的后台进程继续运行（用于桌面编辑器窗口，或 Linux 下驻留后台提供剪贴板数据的 `wl-copy` / `xclip`）。命令失败、超时或取消时仍会清理所有受管子进程。 |
| `timeout_secs` | `null` | 最长运行秒数（正整数，不能填 `0`，与 `config.yaml` 的网络超时无关）。省略或 `null` 表示不限时；无论交互还是后台模式都生效（含写入输入数据的时间）。默认 `copy` 和 `status_core` 设为 `5`，文件打开动作不设超时。 |

> [!NOTE]
> 当 `keep_children_on_success: true` 命令成功后，ClashTui 收完主命令的输出就会关闭输出通道，不等待后台子进程退出；留存的后台进程应当与原输入输出通道断开并自行管理后续生命周期（退出 ClashTui 也不会再关闭它）。另外，该选项不会豁免 `timeout_secs` 超时，也不会保留尚未结束的主命令。子进程自动清理仅覆盖受管理的 Unix 进程组或 Windows Job（已自行脱离的进程不在清理范围内，Windows 下触发 UAC 提权的子进程依赖自带脚本配合加入受管 Job）。

---

## 路径写法与特殊字符规则

ClashTui **直接启动目标程序，不会通过系统命令行（shell）二次解析命令文本**：
- **不展开命令行语法**：波浪号 `~`、系统环境变量（如 `$HOME`、`%USERPROFILE%`）、通配符 `*`、引号或 `$(...)` 都不会被展开，而是原封不动作为普通文字传给程序。
- **运行脚本要写明解释器**：运行 `.sh` 或 `.ps1` 脚本时，请在 `program` 里写 `/bin/sh` 或 `powershell.exe`（或者在 Linux / macOS 下给脚本第一行写好 `#!/bin/sh` 并加上可执行权限 `chmod +x`）。
- **`program` 查找方式**：
  - 只写程序名（如 `"sudo"`、`"nvim"`）：按系统 `PATH` 查找。
  - 带路径斜杠的相对路径（如 `"./my.sh"`、`"systemd/service.sh"`）：基于 `root` 目录查找。
  - 绝对路径：直接使用。
  - 注意：`args` 里的普通相对路径**不会**自动拼上 `root`，传脚本或配置文件路径时请显式加上 `"${root}/..."` 或 `"${config_root}/..."`。
- **Windows 路径格式**：正斜杠 `/` 和反斜杠 `\` 都可以用，但拒绝不完整的路径（如 `C:foo` 或 `\foo`，必须写带盘符的完整路径如 `C:/foo` 或 `C:\foo`）。

---

## 9 个自动替换变量（`${...}`）

在 `cmd.program` 和 `cmd.args` 的每个字符串里，可以使用以下 9 个内置变量：

| 变量 | 自动替换成的值 |
| --- | --- |
| `${root}` | 脚本根目录（`root`）的完整绝对路径 |
| `${config_root}` | ClashTui 配置目录（`CONFIG_ROOT`）的完整绝对路径 |
| `${core_type}` | 当前目标核心标识：`mihomo` 或 `sing-box` |
| `${service_name}` | `config.yaml` 中配置的目标核心服务名称 |
| `${core_bin}` | 目标核心可执行文件的完整绝对路径（`config.yaml` 填程序名时从 `PATH` 解析绝对路径，填相对路径时基于 `CONFIG_ROOT`） |
| `${core_config_dir}` | 目标核心配置目录的完整绝对路径 |
| `${core_config_path}` | 目标核心主配置文件的完整绝对路径 |
| `${proxy_port}` | 运行中目标核心的本地代理端口：优先取核心 `/configs` 接口的 `mixed-port`，其次 `port`；`sing-box` 若接口返回 `0`，会回退读取其核心配置文件里首个有效 `mixed` 或 `http` 入站的 `listen_port` |
| `${path}` | 要打开的文件或文件夹绝对路径（**仅在触发 `edit_file` 或 `open_dir` 时可用**，其他动作中使用会报错） |

替换规则：
- **只替换一次**：替换出来的值里即使含有空格、中文、引号或 `${...}` 字样，也不会被二次解析。
- **原样输出 `${...}`**：把开头写成两个美元符号（如 `$${name}`），就会把字面文字 `${name}` 传给程序。
- **校验时机**：写了上面 9 个以外的未知变量名会在加载时直接报错；而变量值为空（例如未配置某路径，或查询 `${proxy_port}` 时核心未运行）只会在真正执行用到它的那条命令时报错，不影响其他不用该变量的动作（例如关闭 Windows 系统代理不引用 `${proxy_port}`，核心没启动也能关闭）。核心 API 密钥仅由 ClashTui 内部查询端口时使用，不会传给脚本。
- 在 Shell 脚本里接收 `${path}` 等参数时，请始终用带双引号的 `"$1"`，不要把路径拼进 `sh -c "..."` 字符串里。

---

## 自写脚本的输入、输出与返回值约定

### 1. 普通动作与按需交互（`mode: "auto"`）
- **退出码**：返回 `0` 代表成功（Shell 脚本写 `exit 0`），返回非 `0` 代表失败。
- **退出码 `77`（按需升级协议）**：当动作设为 `"mode": "auto"` 时，第一阶段以关闭 `stdin` 的后台捕获模式运行。子进程返回退出码 `77` 表示需要交互式认证：若当前标准输入为终端，ClashTui 会切出界面并继承终端以相同参数重跑一次；若标准输入不是终端（如管道或无 TTY 自动化环境），则不再重跑并直接报错（保留第一阶段输出诊断）。
- **幂等要求**：设为 `"mode": "auto"` 的脚本，在可能返回 `77` 的提权点之前不得产生不可逆副作用，或在第二阶段重跑时须保持幂等。
- **环境变量 `CLASHTUI_SCRIPT_DIR` 与公共库 `lib/clashtui.sh`**：ClashTui 执行所有脚本动作时都会注入环境变量 `CLASHTUI_SCRIPT_DIR`（值与 `${root}` 一致）。Unix 自定义脚本可加载该 POSIX Shell 库（兼容 `set -eu`）直接复用提权与参数解析函数：
  ```sh
  . "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"
  run_privileged systemctl reload "$service"
  ```
  可供自定义脚本直接调用的函数：
  - 常量 `CLASHTUI_AUTH_REQUIRED_EXIT_CODE=77`、报错退出函数 `fail` 与 `run_privileged`：当前为 `root` 时直接执行；`stdin` 为终端时调用 `sudo --`；非交互阶段则运行 `LC_ALL=C sudo -n --`，遇到密码/交互认证提示时在当前 Shell 进程内直接 `exit 77`（不触碰 `/dev/tty`，且不会被 `|| fail` 吞掉退出码），其余真实报错原样写回 `stderr` 并返回原退出码。
  - 具名参数解析函数 `require_opt_value "$1" "$#" "${2-}"`、`require_opt_eq_value "$1" "$val"`、`parse_service_args`、`parse_open_args` 与 `parse_copy_args`（库内另有供自带服务脚本使用的调度辅助函数 `require_installed`、`print_status`、`dispatch_service_op`，依赖调用方脚本先按 `coresrvctrl/*/service.sh` 约定定义 `query_status`、`check_environment` 及各 `*_service` 钩子函数）。
- **输出长度上限**：后台模式下，标准输出（`stdout`）和标准错误（`stderr`）各自最多保留 `64 KiB`，超出部分会标记截断；当设为 `"output": "raw_stdout"` 时，标准输出上限放宽到 `2 MiB`（用于容纳编码后的剪贴板序列），一旦超过 `2 MiB` 会直接判为失败且不向终端输出半截数据。

### 2. 剪贴板脚本（`copy`）
- **输入方式**：要复制的文本（最大 `1 MiB`，UTF-8 编码，保留原始换行）始终通过**标准输入（`stdin`）**完整传给脚本，不会拼在命令行参数里；脚本继承 ClashTui 当前环境变量并自动注入 `CLASHTUI_SCRIPT_DIR`，不会额外注入复制来源或格式信息。`copy` 必须使用 `"mode": "background"`（禁止设为 `"auto"` 或 `"interactive"`）。
- **输出约定**：调用本地剪贴板工具时保持标准输出为空；走终端控制序列（如 OSC 52）时将完整控制序列写到标准输出，配合 `"output": "raw_stdout"` 由 ClashTui 原样转发给终端，报错信息写到标准错误。
- **Shell 编写提示**：自定义脚本请直接用管道把标准输入传给剪贴板工具（如 `exec pbcopy`），避免写 `text=$(cat)`——命令替换会自动吞掉文本末尾的换行符。

### 3. 服务状态查询脚本（`status_core`）
- **配置要求**：`status_core` 在 `scripts.json` 中必须设置 `"mode": "background"`（可省略使用默认值），不能写 `label`，`"keep_children_on_success"` 必须为 `false`，并建议设置 `"timeout_secs": 5`。
- **禁止交互弹窗**：状态脚本在后台定时运行，绝不能弹出密码输入或 UAC 窗口（若确实需要 `sudo`，必须加 `-n` 参数即 `sudo -n`，无免密权限时直接失败返回），也不要自行脱离 ClashTui 的进程管理（由系统服务管理器真正启动的核心服务本身不受脚本清理影响）。
- **严格输出格式**：查询成功时退出码必须为 `0`，且标准输出**只能有一行纯文本**（UTF-8 无 BOM，允许末尾带一个 `\n` 或 `\r\n`）：
  - `active`：服务正在运行（不代表是否开启了开机自启）
  - `inactive`：服务已安装，但当前未运行或处于启动失败状态
  - `missing`：确认服务尚未安装
- 任何其他文字、多余空行、无权限、缺少工具、非 `0` 退出码、超时或输出超限，都会被归为 `unknown` 状态；标准错误里的诊断文字会写入 `CONFIG_ROOT/clashtui.log` 供排查。

---

## 如何调试脚本

默认情况下脚本不会打印每一步执行的内部命令。需要排查脚本问题时：
- 可以直接在系统终端里手动测试，例如：
  ```sh
  /bin/sh -x ~/.config/clashtui/scripts/coresrvctrl/systemd/service.sh --operation restart --scope system --service-name clashtui_mihomo
  ```
- 也可以在脚本内部需要观察的段落前后加上 `set -x` 和 `set +x`。
- 如果想在 ClashTui 里实时观察跟踪日志，可在 `scripts.json` 对应动作的 `"args"` 数组里，把 `"-x"` 放在脚本路径**前面**（例如 `["-x", "${root}/coresrvctrl/systemd/service.sh", ...]`）。Shell 的跟踪信息会写到标准错误（`stderr`），不会破坏 `status_core` 标准输出的单行格式。
