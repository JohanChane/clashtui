# Linux OpenRC 服务控制设计

Linux 默认使用 `systemd`；针对 Gentoo、Alpine 等发行版提供 `openrc` 脚本后端（整体脚本架构见 [script_zh.md](script_zh.md)）。

## 运行时命令与 `scope` 权限

服务控制由 `scripts/coresrvctrl/openrc/service.sh` 执行（`start` / `stop` / `restart` / `reload` / `status` 直接对应 `rc-service <name> <op>`，其中 `start` / `restart` 通过 `setsid` 脱离当前进程组以免 OpenRC `supervise-daemon` 随脚本进程组清理被终止，`sing-box` 的 `reload` 通过 `supervise-daemon --signal HUP` 发送 `SIGHUP`）：

- **`scope=system`**：修改操作按需使用 `sudo rc-service <name> <op>`，状态查询不提权。
- **`scope=user`**：调用 `rc-service --user <name> <op>`，不提权。OpenRC 自 v0.60 起支持用户服务，脚本位于 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`，要求环境已设置 `XDG_RUNTIME_DIR` 且系统已启动 OpenRC 用户会话（由登录时的 `pam_openrc` 或开机系统服务 `/etc/init.d/user.<username>` 初始化 `$XDG_RUNTIME_DIR/openrc/softlevel` 与 `~/.config/rc/runlevels/*`）。

## 安装与卸载（`installs/install`）

```bash
bash installs/install --service-controller openrc --core all          # System 模式
bash installs/install --service-controller openrc --is-user --core all # User 模式
```

安装器生成使用 `supervise-daemon` 托管前台进程的 init 脚本，并将字面 `scope` 写入 `scripts.json`：
- **System 模式**：写入 `/etc/init.d/`，以 `root` 运行（不设置 `command_user`，便于启用 TUN），设置 `pidfile="/run/${RC_SVCNAME}.pid"` 与 `depend() { need net; }`；`sing-box` 额外声明 `extra_started_commands="reload"` 与 `SIGHUP` 重载函数。卸载（`--uninstall`）时执行 `sudo rc-update del` 与 `sudo rc-service stop` 并删除脚本。
- **User 模式**：前置校验 OpenRC 用户会话已启动（`$XDG_RUNTIME_DIR/openrc/softlevel`），写入 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`，以当前用户运行（路径指向 `~/.local/clashtui`；不生成 `pidfile` 与 `need net`，因为 `rc-service --user` 仅在用户 init 目录中解析依赖，不存在用户态 `net` 服务）。卸载时若用户会话在运行则执行 `rc-service --user stop` 与 `rc-update --user del` 并删除脚本，若用户会话未运行则直接清理单元文件与 `default` runlevel 软链接。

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
