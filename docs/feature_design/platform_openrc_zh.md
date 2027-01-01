# Linux OpenRC 服务控制设计

Linux 默认使用 `systemd`；针对 Gentoo、Alpine 等发行版提供 `openrc` 脚本后端（整体脚本架构见 [script_zh.md](script_zh.md)）。

## 运行时命令与 `scope` 权限

服务控制由 `scripts/coresrvctrl/openrc/service.sh` 执行（`start` / `stop` / `restart` / `reload` / `status` 直接对应 `rc-service <name> <op>`，其中 `sing-box` 的 `reload` 通过 `supervise-daemon --signal HUP` 发送 `SIGHUP`）：

- **`scope=system`**：修改操作按需使用 `sudo rc-service <name> <op>`，状态查询不提权。
- **`scope=user`**：调用 `rc-service --user <name> <op>`，不提权。OpenRC 自 v0.60 起支持用户服务，脚本位于 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`，要求环境已设置 `XDG_RUNTIME_DIR`。若未配置 `pam_openrc` 导致 `$XDG_RUNTIME_DIR/openrc/softlevel` 不存在，`service.sh` 在只读查询状态时直接返回 `inactive`，在 `start` / `restart` 前按需初始化 `softlevel`，在 `enable-autostart` 前自动创建 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/runlevels/default`，并在该目录不存在时跳过 `rc-update --user show default`。

## 安装与卸载（`installs/install`）

```bash
bash installs/install --service-controller openrc --core all          # System 模式
bash installs/install --service-controller openrc --is-user --core all # User 模式
```

安装器生成使用 `supervise-daemon` 托管前台进程的 init 脚本，并将字面 `scope` 写入 `scripts.json`：
- **System 模式**：写入 `/etc/init.d/`，以 `root` 运行（不设置 `command_user`，便于启用 TUN），设置 `pidfile="/run/${RC_SVCNAME}.pid"` 与 `depend() { need net; }`；`sing-box` 额外声明 `extra_started_commands="reload"` 与 `SIGHUP` 重载函数。卸载（`--uninstall`）时执行 `sudo rc-update del` 与 `sudo rc-service stop` 并删除脚本。
- **User 模式**：写入 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`，以当前用户运行（路径指向 `~/.local/clashtui`；不生成 `pidfile` 与 `need net`，因为 `rc-service --user` 仅在用户 init 目录中解析依赖，不存在用户态 `net` 服务），并初始化 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/runlevels/default` 与 `$XDG_RUNTIME_DIR/openrc/softlevel`。卸载时执行 `rc-service --user stop`、`rc-update --user del`（当 `runlevels/default` 存在时）并删除脚本。

System 模式 init 脚本示例（`sing-box`）：

```sh
#!/sbin/openrc-run

supervisor="supervise-daemon"
name="clashtui_singbox"
description="ClashTui sing-box core"
command="/opt/clashtui/sing-box/sing-box"
command_args="-D /opt/clashtui/sing-box/config -c /opt/clashtui/sing-box/config/config.json run"
pidfile="/run/${RC_SVCNAME}.pid"
extra_started_commands="reload"

depend() {
    need net
}

reload() {
    ebegin "Reloading $RC_SVCNAME"
    $supervisor "$RC_SVCNAME" --signal HUP
    eend $?
}
```
