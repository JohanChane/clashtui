# Linux OpenRC Service Controller Design

Linux defaults to `systemd`; `openrc` is supported for OpenRC-based distributions such as Gentoo and Alpine.

## Configuration and Responsibility Split

- Installer flags: `--service-controller openrc` selects the OpenRC template; `--is-user` selects user scope (defaults: `systemd` + `system`).
- Responsibility split: the installer writes literal `scope` arguments into `scripts.json`, while `core_service` in `config.yaml` stores only the service name. Runtime commands come from `scripts.json`.

## Runtime Commands and Privileges

| Operation | `systemd` Command | `openrc` Command |
|---|---|---|
| Start | `systemctl start <name>` | `rc-service <name> start` |
| Stop | `systemctl stop <name>` | `rc-service <name> stop` |
| Restart | `systemctl restart <name>` | `rc-service <name> restart` |
| Reload | `systemctl reload <name>` | `rc-service <name> restart` |
| Status | `systemctl is-active <name>` | `rc-service <name> status` |

Privileges depend on the script's `scope` argument:
- **`scope=system`**: mutating operations run `sudo rc-service <name> <op>` as needed; status queries do not elevate.
- **`scope=user`**: runs `rc-service --user <name> <op>` without elevation. Supported since OpenRC v0.60; scripts live in `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d` and require `XDG_RUNTIME_DIR`.

## Install and Uninstall (`installs/install`)

```bash
./install --core all                                      # Default: systemd
./install --service-controller openrc --core all          # OpenRC (system)
./install --service-controller openrc --is-user --core all # OpenRC (user)
```

Install behavior (both modes use `supervise-daemon` for foreground supervision and record literal `scope` in `scripts.json`):
- **System mode**: generates init scripts in `/etc/init.d/` with `command_user`.
- **User mode**: generates init scripts in `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d` without `command_user` (runs as current user).

System mode init script example (`mihomo`):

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

User mode init script example (`mihomo`):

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

Uninstall (`install --uninstall`):
- **System mode**: runs `sudo rc-update del` and `sudo rc-service stop`, then removes scripts from `/etc/init.d/`.
- **User mode**: runs `rc-update --user del` and `rc-service --user stop`, then removes scripts from `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`.
