# Linux OpenRC 服务控制设计

Linux 默认使用 `systemd` 管理服务；针对 Gentoo、Alpine 等发行版提供 `openrc` 支持。

## 安装配置与职责边界

- 安装参数：`--service-controller openrc` 选择 OpenRC 模板，`--is-user` 选择 user scope（默认 `systemd` + `system`）。
- 职责拆分：安装器将字面 `scope` 参数写入 `scripts.json`；`config.yaml` 的 `core_service` 仅保存服务名，运行期命令由 `scripts.json` 决定。

## 运行时命令与权限

| 操作 | `systemd` 命令 | `openrc` 命令 |
|---|---|---|
| 启动 | `systemctl start <name>` | `rc-service <name> start` |
| 停止 | `systemctl stop <name>` | `rc-service <name> stop` |
| 重启 | `systemctl restart <name>` | `rc-service <name> restart` |
| 重载 | `systemctl reload <name>` | `rc-service <name> restart` |
| 状态 | `systemctl is-active <name>` | `rc-service <name> status` |

权限由脚本的 `scope` 参数控制：
- **`scope=system`**：写操作按需使用 `sudo rc-service <name> <op>`，状态查询不提权。
- **`scope=user`**：调用 `rc-service --user <name> <op>`，不提权。OpenRC 自 v0.60 起支持用户服务，脚本位于 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`，需已设置 `XDG_RUNTIME_DIR`。

## 安装与卸载（`installs/install`）

```bash
./install --core all                                      # 默认 systemd
./install --service-controller openrc --core all          # OpenRC (system)
./install --service-controller openrc --is-user --core all # OpenRC (user)
```

安装行为（均使用 `supervise-daemon` 托管前台进程，并将对应 `scope` 写入 `scripts.json`）：
- **System 模式**：在 `/etc/init.d/` 生成 init 脚本，通过 `command_user` 指定运行用户。
- **User 模式**：在 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d` 生成 init 脚本，不设 `command_user`（以当前用户运行）。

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

User 模式 init 脚本示例（`mihomo`）：

```sh
#!/sbin/openrc-run

supervisor="supervise-daemon"
name="clashtui_mihomo"
description="mihomo Daemon, Another Clash Kernel."
command="/home/<user>/.local/clashtui/mihomo/mihomo"
command_args="-d /home/<user>/.local/clashtui/mihomo/config"

depend() {
    need net
}
```

卸载（`install --uninstall`）：
- **System 模式**：执行 `sudo rc-update del` 与 `sudo rc-service stop`，删除 `/etc/init.d/` 下对应脚本。
- **User 模式**：执行 `rc-update --user del` 与 `rc-service --user stop`，删除 `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d` 下对应脚本。
