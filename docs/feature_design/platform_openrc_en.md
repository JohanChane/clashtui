# Linux OpenRC Service Controller Design

Linux defaults to `systemd`; `openrc` is supported as an alternative script backend for distributions such as Gentoo and Alpine (see [script_en.md](script_en.md) for the overall script architecture).

## Runtime Commands and `scope` Privileges

Service operations run via `scripts/coresrvctrl/openrc/service.sh` (`start`, `stop`, `restart`, and `status` map to `rc-service <name> <op>`; `reload` maps to `rc-service <name> restart`):

- **`scope=system`**: mutating operations run `sudo rc-service <name> <op>` as needed; status queries never elevate.
- **`scope=user`**: runs `rc-service --user <name> <op>` without elevation. Supported since OpenRC v0.60; scripts live in `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d` and require `XDG_RUNTIME_DIR`.

## Install and Uninstall (`installs/install`)

```bash
./install --service-controller openrc --core all          # System mode
./install --service-controller openrc --is-user --core all # User mode
```

The installer generates `supervise-daemon` init scripts for foreground supervision and writes the literal `scope` into `scripts.json`:
- **System mode**: writes `/etc/init.d/<name>` with `command_user` and `pidfile`. `--uninstall` runs `sudo rc-update del`, `sudo rc-service stop`, and removes the script.
- **User mode**: writes `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d/<name>` without `command_user` (runs as the current user under `~/.local/clashtui`). `--uninstall` runs `rc-update --user del`, `rc-service --user stop`, and removes the script.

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
