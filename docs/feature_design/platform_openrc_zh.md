# Linux OpenRC 服务控制设计

Linux 默认使用 `systemd`；针对 Gentoo、Alpine 等发行版提供 `openrc` 脚本后端（整体脚本架构见 [script_zh.md](script_zh.md)）。

## 运行时命令与 `scope` 权限

服务控制由 `scripts/coresrvctrl/openrc/service.sh` 执行（`start` / `stop` / `restart` / `status` 直接对应 `rc-service <name> <op>`，`reload` 映射为 `rc-service <name> restart`）：

- **`scope=system`**：修改操作按需使用 `sudo rc-service <name> <op>`，状态查询不提权。
- **`scope=user`**：调用 `rc-service --user <name> <op>`，不提权。OpenRC 自 v0.60 起支持用户服务，脚本位于 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`，要求环境已设置 `XDG_RUNTIME_DIR`。

## 安装与卸载（`installs/install`）

```bash
./install --service-controller openrc --core all          # System 模式
./install --service-controller openrc --is-user --core all # User 模式
```

安装器生成使用 `supervise-daemon` 托管前台进程的 init 脚本，并将字面 `scope` 写入 `scripts.json`：
- **System 模式**：写入 `/etc/init.d/`，设置 `command_user` 指定专用运行用户与 `pidfile`。卸载（`--uninstall`）时执行 `sudo rc-update del` 与 `sudo rc-service stop` 并删除脚本。
- **User 模式**：写入 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`，不设 `command_user`（以当前用户运行，路径指向 `~/.local/clashtui`）。卸载时执行 `rc-update --user del` 与 `rc-service --user stop` 并删除脚本。

System 模式 init 脚本示例（`mihomo`）：

```sh
#!/sbin/openrc-run

supervisor="supervise-daemon"
name="clashtui_mihomo"
description="mihomo Daemon, Another Clash Kernel."
command="/opt/clashtui/mihomo/mihomo"
command_args="-d /opt/clashtui/mihomo/config"
command_user="mihomo:mihomo"
pidfile="/run/${RC_SVCNAME}.pid"

depend() {
    need net
}
```
