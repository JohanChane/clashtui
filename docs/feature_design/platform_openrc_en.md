# Linux Platform Support for `openrc` Service Controller

## Overview

ClashTui defaults to `systemd` as the service manager on Linux. Support for `openrc` is added for Linux distributions running OpenRC (e.g. Gentoo, Alpine).

## Configuration

The installer option `--service-controller openrc` selects the OpenRC template; `--is-user` selects user scope. Defaults use systemd/system on Linux. The installer writes literal scope arguments into `scripts.json`; `config.yaml` only stores the service name under `core_service`. Runtime service commands come from `scripts.json`.

## Runtime Behavior

| Operation    | systemd Command                    | OpenRC Command                    |
|-------------|------------------------------------|----------------------------------|
| Start        | `systemctl start <name>`           | `rc-service <name> start`        |
| Stop         | `systemctl stop <name>`            | `rc-service <name> stop`         |
| Restart      | `systemctl restart <name>`         | `rc-service <name> restart`      |
| Reload       | `systemctl reload <name>`          | `rc-service <name> restart`      |
| Status       | `systemctl is-active <name>`       | `rc-service <name> status`       |

The script scope argument controls runtime privileges:

- `scope=system`: writes use `sudo rc-service <name> <op>` when needed; queries do not elevate
- `scope=user`: `rc-service --user <name> <op>`, without elevation
- OpenRC has supported user services since v0.60; scripts go in `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`; requires `XDG_RUNTIME_DIR` to be set

## Install Script (`installs/install`)

The `install` script accepts a `--service-controller` argument:

```bash
# Default: systemd
./install --core all

# OpenRC (system mode)
./install --service-controller openrc --core all

# OpenRC (user mode)
./install --service-controller openrc --is-user --core all
```

When `--service-controller openrc`:
- System mode: generates OpenRC init scripts in `/etc/init.d/`, uses `command_user` for the service user
- User mode: generates OpenRC init scripts in `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d`, no `command_user` (runs as current user)
- Installs the OpenRC script and writes its literal scope into `scripts.json`
- Uses `supervise-daemon` to manage foreground processes

Generated OpenRC init script — system mode (mihomo):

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

Generated OpenRC init script — user mode (mihomo):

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

## Uninstall (`--uninstall`)

`install --uninstall` correctly handles openrc mode:
- System mode: runs `sudo rc-update del`, `sudo rc-service stop`, removes scripts from `/etc/init.d/`
- User mode: runs `rc-update --user del`, `rc-service --user stop`, removes scripts from `/etc/user/init.d/`
