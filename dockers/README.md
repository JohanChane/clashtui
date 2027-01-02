# Docker

Test containers for ClashTui across Linux init systems and libcs. Select a target with `-t <target>` (default: `alpine`).

## Targets

| Target   | Base               | libc  | Init system | Service controller |
|----------|--------------------|-------|-------------|--------------------|
| `alpine` | Alpine 3.22        | musl  | OpenRC      | `openrc`           |
| `debian` | Debian 13 (Trixie) | glibc | systemd     | `systemd`          |
| `gentoo` | Gentoo (stage3)    | glibc | OpenRC      | `openrc`           |

## Prerequisites

Containers do not include a Rust toolchain. `install` and `upgrade` cross-compile `clashtui` on the host with [Zig](https://ziglang.org/) and `cargo-zigbuild` (`musl` for Alpine without `gcompat`; `gnu.2.17` for Debian and Gentoo to avoid host-glibc mismatches):

```bash
cargo install cargo-zigbuild
```

## Usage

`manage.py` can run from any directory (it locates the repository root via `Cargo.toml`).

```bash
# Container lifecycle
./dockers/manage.py list-targets
./dockers/manage.py -t debian build          # Build image (alpine | debian | gentoo)
./dockers/manage.py -t debian start          # Start detached (mounts repo at /home/johan/workspace/clashtui)
./dockers/manage.py -t debian shell          # Open container shell
./dockers/manage.py status                   # Show status for all targets
./dockers/manage.py -t debian logs [-f]      # View container logs
./dockers/manage.py -t debian stop           # Stop and remove container
./dockers/manage.py -t debian clean --image  # Remove container and image
```

## Installing and updating ClashTui

Start the target container first (`./dockers/manage.py -t <target> start`), then run from the host:

```bash
# Install: build release binary, run `bash installs/install --contrib-dir ./contrib [--is-user] -y`, and sync clashtui
./dockers/manage.py -t debian install
./dockers/manage.py -t alpine install --is-user

# Upgrade: build release binary, run `bash installs/install --upgrade --contrib-dir ./contrib [--is-user] [--reset-config] -y`, and sync clashtui
./dockers/manage.py -t debian upgrade
./dockers/manage.py -t alpine upgrade --is-user --reset-config
```

- `install` defaults to `system` mode (`/opt/clashtui`); pass `--is-user` for `user` mode (`~/.local/clashtui`).
- `upgrade` auto-detects the installed scope when `--is-user` is omitted (matching `installs/install --upgrade`), supports `--reset-config`, and atomically overwrites `clashtui` with the freshly built host binary. For other `installs/install` flags (such as `-u`), open `./dockers/manage.py -t <target> shell` and run `bash installs/install ...` directly.
- Verify in `./dockers/manage.py -t <target> shell` (`clashtui --version`, `clashtui service status`, `clashtui`; use `~/.local/clashtui/bin/clashtui` in user mode). In system mode, re-enter any shell opened before `install` so `mihomo`/`sing-box` group memberships apply.
