# Docker

Test containers for clashtui across Linux init systems and libcs. Select a target with `-t <target>` (default: `alpine`).

## Targets

| Target   | Base               | libc  | Init system | Service controller |
|----------|--------------------|-------|-------------|--------------------|
| `alpine` | Alpine 3.22        | musl  | OpenRC      | `openrc`           |
| `debian` | Debian 13 (Trixie) | glibc | systemd     | `systemd`          |
| `gentoo` | Gentoo (stage3)    | glibc | OpenRC      | `openrc`           |

## Prerequisites

Containers do not include a Rust toolchain. `install` and `update-bin` cross-compile on the host with [Zig](https://ziglang.org/) and `cargo-zigbuild` (`musl` for Alpine without `gcompat`; `gnu.2.17` for Debian and Gentoo to avoid host-glibc mismatches):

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

## Installing and updating clashtui

Start the target container first (`./dockers/manage.py -t <target> start`), then run from the host:

```bash
# Build release binary, run ./installs/install with local ./contrib, and sync binary
./dockers/manage.py -t debian install
./dockers/manage.py -t debian install --yes --rules-dat no
./dockers/manage.py -t gentoo install --is-user --yes

# Rebuild and overwrite only the installed clashtui binary (re-run `install` if contrib/ changed)
./dockers/manage.py -t debian update-bin
./dockers/manage.py -t gentoo update-bin --is-user

# Uninstall inside the container
./dockers/manage.py -t debian install --uninstall --yes
```

- Pass `--debug` to `install` or `update-bin` for faster debug builds (default: `--release`).
- Extra flags after `install` are forwarded to `./installs/install` (use `-- --help` to view installer options).
- `update-bin` auto-detects `system` (`/opt/clashtui/bin/clashtui`) vs `user` (`~/.local/clashtui/bin/clashtui`) from the container's `config.yaml` unless `--system` or `--is-user` is specified.
- Verify in `./dockers/manage.py -t <target> shell` (`clashtui --version`, `clashtui service status`, `clashtui`; use `~/.local/clashtui/bin/clashtui` in user mode). In system mode, re-enter any shell opened before `install` so `mihomo`/`sing-box` group memberships apply.
