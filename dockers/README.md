# Docker

Test containers for clashtui. Supports multiple Linux targets via `--target` / `-t`.

## Targets

| Target   | Base            | Init system | Service controller |
|----------|-----------------|-------------|---------------------|
| `alpine` | Alpine 3.22     | OpenRC      | `openrc`            |
| `debian` | Debian 13 (Trixie) | systemd   | `systemd`           |
| `gentoo` | Gentoo (stage3) | OpenRC      | `openrc`            |

## Usage

All commands accept `-t <target>` (default: `alpine`).

```bash
# Build images
./dockers/manage.py -t alpine build
./dockers/manage.py -t debian build
./dockers/manage.py -t gentoo build

# Start container (detached, mounts project at /home/johan/workspace/clashtui)
./dockers/manage.py -t alpine start
./dockers/manage.py -t debian start
./dockers/manage.py -t gentoo start

# Open a shell in the container
./dockers/manage.py -t debian shell

# Show container status (all targets)
./dockers/manage.py status

# Show logs
./dockers/manage.py -t debian logs         # One-shot
./dockers/manage.py -t debian logs -f      # Follow

# Stop and remove the container
./dockers/manage.py -t debian stop

# Stop container and remove image
./dockers/manage.py -t debian clean --image
```

The script can run from any directory. It locates the project root by searching upwards for `Cargo.toml`.

## Building a musl binary for Alpine

The release binaries on GitHub are compiled against glibc and will not run on
Alpine (musl libc). To build an Alpine-compatible binary locally:

```bash
cargo install cargo-zigbuild
rustup target add x86_64-unknown-linux-musl
cargo zigbuild --target x86_64-unknown-linux-musl --release --all-features
```

The binary will be at `target/x86_64-unknown-linux-musl/release/clashtui`.
Drop it into the container and it will run without `gcompat` or any glibc
compatibility layer.
