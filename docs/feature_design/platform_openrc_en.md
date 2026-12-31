# Linux OpenRC Service Controller Design

Linux defaults to `systemd`; `openrc` is supported as an alternative script backend for distributions such as Gentoo and Alpine (see [script_en.md](script_en.md) for the overall script architecture).

## Runtime Commands and `scope` Privileges

Service operations run via `scripts/coresrvctrl/openrc/service.sh` (`start`, `stop`, `restart`, `reload`, and `status` map directly to `rc-service <name> <op>`, where `sing-box` `reload` sends `SIGHUP` via `supervise-daemon --signal HUP`):

- **`scope=system`**: mutating operations run `sudo rc-service <name> <op>` as needed; status queries never elevate.
- **`scope=user`**: runs `rc-service --user <name> <op>` without elevation. Supported since OpenRC v0.60; scripts live in `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d` and require `XDG_RUNTIME_DIR`.

## Install and Uninstall (`installs/install`)

```bash
bash installs/install --service-controller openrc --core all          # System mode
bash installs/install --service-controller openrc --is-user --core all # User mode
```

The installer generates `supervise-daemon` init scripts for foreground supervision and writes the literal `scope` into `scripts.json`:
- **System mode**: writes `/etc/init.d/<name>` running as `root` (omitting `command_user` so TUN interfaces work) with `pidfile="/run/${RC_SVCNAME}.pid"`, and adds `extra_started_commands="reload"` + `SIGHUP` `reload()` for `sing-box`. `--uninstall` runs `sudo rc-update del`, `sudo rc-service stop`, and removes the script.
- **User mode**: writes `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d/<name>` running as the current user under `~/.local/clashtui`. `--uninstall` runs `rc-update --user del`, `rc-service --user stop`, and removes the script.

System mode init script example (`sing-box`):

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
