# Linux OpenRC Service Controller Design

Linux defaults to `systemd`; `openrc` is supported as an alternative script backend for distributions such as Gentoo and Alpine (see [script_en.md](script_en.md) for the overall script architecture).

## Runtime Commands and `scope` Privileges

Service operations run via `scripts/coresrvctrl/openrc/service.sh` (`start`, `stop`, `restart`, `reload`, and `status` map directly to `rc-service <name> <op>`, where `sing-box` `reload` sends `SIGHUP` via `supervise-daemon --signal HUP`):

- **`scope=system`**: mutating operations run `sudo rc-service <name> <op>` as needed; status queries never elevate.
- **`scope=user`**: runs `rc-service --user <name> <op>` without elevation. Supported since OpenRC v0.60; scripts live in `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d` and require `XDG_RUNTIME_DIR`. When `$XDG_RUNTIME_DIR/openrc/softlevel` is absent (for example after login without `pam_openrc`), `service.sh` reports `inactive` on read-only status checks, initializes `softlevel` on demand before `start` / `restart`, creates `${XDG_CONFIG_HOME:-$HOME/.config}/rc/runlevels/default` before `enable-autostart`, and skips `rc-update --user show default` when that runlevel directory does not exist.

## Install and Uninstall (`installs/install`)

```bash
bash installs/install --service-controller openrc --core all          # System mode
bash installs/install --service-controller openrc --is-user --core all # User mode
```

The installer generates `supervise-daemon` init scripts for foreground supervision and writes the literal `scope` into `scripts.json`:
- **System mode**: writes `/etc/init.d/<name>` running as `root` (omitting `command_user` so TUN interfaces work) with `pidfile="/run/${RC_SVCNAME}.pid"` and `depend() { need net; }`, and adds `extra_started_commands="reload"` + `SIGHUP` `reload()` for `sing-box`. `--uninstall` runs `sudo rc-update del`, `sudo rc-service stop`, and removes the script.
- **User mode**: writes `${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d/<name>` running as the current user under `~/.local/clashtui` (omitting `pidfile` and `need net` because OpenRC `--user` resolves dependencies solely within user init directories where no `net` service exists), and prepares `${XDG_CONFIG_HOME:-$HOME/.config}/rc/runlevels/default` plus `$XDG_RUNTIME_DIR/openrc/softlevel`. `--uninstall` runs `rc-service --user stop`, `rc-update --user del` (when `runlevels/default` exists), and removes the script.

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
