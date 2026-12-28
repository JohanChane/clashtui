# 编辑文件、打开目录与剪贴板

相关阅读：[快速上手](overview_zh.md) · [核心服务与自定义菜单](service_zh.md) · [配置字段与脚本参考](reference_zh.md)

在文件页编辑配置、用快捷键打开文件夹、以及复制订阅链接或文件路径，都由 `CONFIG_ROOT/scripts.json` 中的 `edit_file`、`open_dir`、`copy` 三个动作控制。

---

## 编辑文件与打开目录

### 哪里会用到这两个动作
- **`edit_file`**：在 `File` 页面选中 Profile、Template 或 provider 后按编辑键（`e` / `E`）时调用。
- **`open_dir`**：按全局目录快捷键打开当前核心数据目录 `CONFIG_ROOT/<core>`（`<C-g> c`）或核心运行配置目录（`<C-g> m`）时调用。

默认情况下，它们会调用系统桌面关联的默认软件打开目标文件或文件夹（macOS 调用 `open`，Linux 桌面调用 `xdg-open`，Windows 调用 PowerShell 的 `Invoke-Item -LiteralPath`）。启动命令返回只代表“软件已打开”，Clashtui 回来后不会自动重读或校验你刚修改过的文件内容。

### 改成终端工具（如 `nvim`、`vim`、`yazi`，适合 SSH 服务器）

通过 SSH 登录没有图形界面的 Linux 主机时，命令是在远程服务器上运行的；此时没有桌面环境，默认脚本会直接提示错误，不会自作主张调用某个终端编辑器。

你可以打开 `CONFIG_ROOT/scripts.json`，保持 `"root"` 和其他动作不动，把 `actions` 里的 `edit_file` 和 `open_dir` 改成下面这样（保存后重启 Clashtui 生效）：

```json
{
  "id": "edit_file",
  "cmd": {
    "program": "nvim",
    "args": ["${path}"],
    "mode": "interactive"
  }
},
{
  "id": "open_dir",
  "cmd": {
    "program": "yazi",
    "args": ["${path}"],
    "mode": "interactive"
  }
}
```

配置要点：
1. **必须写 `"mode": "interactive"`**：这样 Clashtui 才会暂时把当前终端屏幕和键盘交给 `nvim` 或 `yazi`；关闭工具并按回车后回到 Clashtui。
2. **`"${path}"` 单独作为一个参数**：Clashtui 会自动把目标文件或文件夹的绝对路径原样传进去（路径里带空格、中文或括号都不会出错）。
3. **确保能找到程序**：`nvim` / `yazi` 需要已经在系统 `PATH` 中，否则请在 `"program"` 填写程序的完整绝对路径。

### 改成指定的桌面软件（如 VS Code、记事本）

如果是在本地桌面环境，想指定用某个图形界面软件（或另开独立终端窗口的工具）打开，因为软件会自己弹出窗口、不需要占用 Clashtui 所在的终端，请使用后台模式（`"mode": "background"`，可省略），并加上 `"keep_children_on_success": true` 让打开的软件窗口继续留存：

**Linux / macOS 示例（VS Code）：**

```json
{
  "id": "edit_file",
  "cmd": {
    "program": "code",
    "args": ["${path}"],
    "mode": "background",
    "output": "error_only",
    "keep_children_on_success": true
  }
}
```

**Windows 示例（VS Code）：**

> [!NOTE]
> Windows 下 Clashtui 直接调用 `CreateProcessW` 启动可执行文件而不经 `cmd.exe` 解析，因此请直接填写 `Code.exe` 的完整路径，不要直接填 `code` / `code.cmd` 批处理封装名。

```json
{
  "id": "edit_file",
  "cmd": {
    "program": "C:/Users/<YourUser>/AppData/Local/Programs/Microsoft VS Code/Code.exe",
    "args": ["${path}"],
    "mode": "background",
    "output": "error_only",
    "keep_children_on_success": true
  }
}
```

注意事项：
- Unix 默认配置如下（`mode` 默认 `"background"`、`output` 默认 `"error_only"`，成功时静默、桌面打开失败时在界面中展示报错诊断）：
  ```json
  {
    "id": "edit_file",
    "cmd": {
      "program": "/bin/sh",
      "args": ["${root}/files/open.sh", "--path", "${path}"],
      "keep_children_on_success": true
    }
  }
  ```
  （`open_dir` 默认也是同样的命令；Windows 默认写法见仓库模板 `contrib/scripts/windows.json`。）
- 不要给这类动作设很短的 `timeout_secs` 超时；如果给桌面编辑器加了类似 `--wait`（等关掉窗口才结束）的参数，Clashtui 会一直等待该命令结束，退出 Clashtui 时未结束的命令会被取消。
- 请勿在 `"mode": "background"` 的后台脚本里自动回退去启动 `vim` 这类需要当前终端键盘输入的工具。

---

## 复制到剪贴板

### 快捷键与能复制的内容

只有 `File` 页面提供复制功能（代理、连接、日志页没有复制动作）：

| 所在面板 | 按键 | 动作名 | 复制到剪贴板的内容 |
| --- | --- | --- | --- |
| `File` → `Profile` | 先按 `y` 再按 `s` | `CopySubscription` | 当前高亮配置的完整订阅链接（保留 `?` 后所有参数） |
| `File` → `Profile` | 先按 `y` 再按 `p` | `CopyPath` | 当前高亮配置文件的完整本地路径 |
| `File` → `Template` | 先按 `y` 再按 `p` | `CopyPath` | 当前高亮模板文件的完整本地路径 |

使用细节：
- 如果列表做过搜索筛选，复制的是筛选后当前高亮的那一条。列表为空，或者选中的本地配置没有订阅链接时，会直接提示错误，不会运行复制脚本。
- 复制路径只复制路径文字，不会读取文件里面的内容；Windows 下会自动去掉 `\\?\` 扩展前缀并统一成正斜杠 `/`。
- 只按一下 `y` 会显示后续按键提示，按 `Esc` 可取消。上一次复制还没跑完时，重复按键会被忽略。

### 修改复制快捷键

可以在 `CONFIG_ROOT/keymap.yaml` 里改键，例如把 `Profile` 面板复制路径从 `y p` 改成 `Ctrl-y`：

```yaml
file:
  profile:
    - {on: [y, p], action: null}
    - {on: "<C-y>", action: CopyPath}
```

> [!IMPORTANT]
> 同一个文件面板里，不能同时绑定单键 `y` 和以 `y` 开头的组合键（如 `y s`），否则启动时会提示按键冲突。

### 本地与 SSH 远程怎么选剪贴板工具

安装器默认自带了 `copy` 动作和脚本（Unix 为 `scripts/clipboard/copy.sh`，默认传 `"--backend", "auto"`；Windows 为 `scripts/clipboard/copy.ps1`，默认传 `"-Backend", "auto"`；省略该选项时也等同于 `auto`）：

1. **检测到 SSH 远程登录**（环境变量 `SSH_TTY`、`SSH_CONNECTION` 或 `SSH_CLIENT` 非空）：自动使用 `osc52` 模式，把复制内容穿过 SSH 发送回你本地电脑的剪贴板。
2. **本地直接运行**：
   - **macOS**：调用系统 `pbcopy`
   - **Windows**：调用系统剪贴板（`Set-Clipboard`）
   - **Linux**：有对应桌面会话且安装了工具时，优先选 Wayland 的 `wl-copy`，其次选 X11 的 `xclip` 或 `xsel`；都没有时改用 `osc52`

如果你想跳过自动判断、固定使用某一种剪贴板方式，把 `scripts.json` 里 `copy` 的 `--backend`（Unix）或 `-Backend`（Windows）取值从 `"auto"` 改成指定名字即可（指定后一旦失败会直接报错，不会再尝试其他工具）：
- `copy.sh` 的 `--backend` 可选值（也支持 `--backend=<值>`，省略该选项时默认 `auto`）：`auto`、`osc52`、`pbcopy`、`wl-copy`、`xclip`、`xsel`
- `copy.ps1` 的 `-Backend` 可选值（省略该选项时默认 `auto`）：`auto`、`native`、`osc52`

### SSH（`osc52`）复制没生效怎么排查

通过 `osc52` 复制时，界面底部提示 `Copy output sent to terminal` 只表示 Clashtui 已经把复制控制指令发给了你的终端软件，**并不代表终端一定允许写入剪贴板**。如果粘贴不出内容，请检查：
1. 你使用的本地终端软件是否支持 **OSC 52**，并在终端设置里开启了“允许应用写入剪贴板”。
2. 如果你在服务器里用了 `tmux`、`screen` 等终端复用工具，需要在复用工具配置中开启剪贴板透传转发。
3. 复制内容上限为 `1 MiB`，但部分终端软件或 `tmux` 对单次 OSC 52 文本长度有更小的限制。

### 附：手动补齐默认 `copy` 配置

如果你从旧版本升级或手动安装，尚未在 `CONFIG_ROOT/scripts.json` 的 `actions` 数组里配置 `copy`，在复制好 `clipboard/` 脚本后，按系统把下面这一段加进 `actions` 数组即可（保留原有的 `"root"` 和其他动作）：

**Linux / macOS：**
```json
{
  "id": "copy",
  "cmd": {
    "program": "/bin/sh",
    "args": ["${root}/clipboard/copy.sh", "--backend", "auto"],
    "output": "raw_stdout",
    "keep_children_on_success": true,
    "timeout_secs": 5
  }
}
```

**Windows：**
```json
{
  "id": "copy",
  "cmd": {
    "program": "powershell.exe",
    "args": ["-NoProfile", "-NonInteractive", "-STA", "-ExecutionPolicy", "Bypass", "-File", "${root}/clipboard/copy.ps1", "-Backend", "auto"],
    "output": "raw_stdout",
    "timeout_secs": 5
  }
}
```
