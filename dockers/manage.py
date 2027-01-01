#!/usr/bin/env python3
"""Manage clashtui Docker test containers (multiple targets)."""

import argparse
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

# ── target definitions ──────────────────────────────────────────────
# Each target maps to: image tag, container name, Dockerfile subdir, libc,
# and the service controller used by the target environment.
TARGETS = {
    "alpine": {
        "image": "clashtui-alpine-dev",
        "container": "clashtui-openrc-test",
        "subdir": "alpine",
        "libc": "musl",
        "service_controller": "openrc",
        "shell": "bash",
        "user": "johan",
    },
    "debian": {
        "image": "clashtui-debian-dev",
        "container": "clashtui-systemd-test",
        "subdir": "debian",
        "libc": "gnu",
        "service_controller": "systemd",
        "shell": "bash",
        "user": "johan",
    },
    "gentoo": {
        "image": "clashtui-gentoo-dev",
        "container": "clashtui-gentoo-test",
        "subdir": "gentoo",
        "libc": "gnu",
        "service_controller": "openrc",
        "shell": "bash",
        "user": "johan",
    },
}

DEFAULT_TARGET = "alpine"
CONTAINER_WORKDIR = "/home/johan/workspace/clashtui"
_USER_RUNTIME_ENV_SH = r"""
if [ -z "${XDG_RUNTIME_DIR:-}" ] && [ -d "/run/user/$(id -u)" ]; then
  export XDG_RUNTIME_DIR="/run/user/$(id -u)"
fi
if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] && [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -S "$XDG_RUNTIME_DIR/bus" ]; then
  export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
fi
""".strip()


def _find_project_root(start: Path) -> Path:
    for parent in [start, *start.parents]:
        if (parent / "Cargo.toml").exists():
            return parent
    raise FileNotFoundError("Could not find project root (Cargo.toml)")


SCRIPT_DIR = Path(__file__).resolve().parent
PROJECT_ROOT = _find_project_root(SCRIPT_DIR)
BUILD_CTX = SCRIPT_DIR  # docker build context is the dockers/ directory


def _resolve_target(name: str) -> dict:
    t = TARGETS.get(name)
    if t is None:
        print(f"Unknown target: {name}. Available: {', '.join(TARGETS)}")
        sys.exit(1)
    return t


def run(cmd, check=True, **kwargs):
    return subprocess.run(cmd, check=check, **kwargs)


# ── commands ─────────────────────────────────────────────────────────


def list_targets(args):
    """List all available targets."""
    width_name = max(len("TARGET"), *(len(k) for k in TARGETS))
    width_img = max(len("IMAGE"), *(len(v["image"]) for v in TARGETS.values()))
    width_ctr = max(len("CONTAINER"), *(len(v["container"]) for v in TARGETS.values()))
    width_libc = max(len("LIBC"), *(len(v["libc"]) for v in TARGETS.values()))
    header = (
        f"  {'TARGET':<{width_name}}  {'IMAGE':<{width_img}}  "
        f"{'CONTAINER':<{width_ctr}}  {'LIBC':<{width_libc}}  SERVICE"
    )
    print(header)
    print("  " + "-" * (len(header) - 2))
    for name, t in TARGETS.items():
        print(
            f"  {name:<{width_name}}  {t['image']:<{width_img}}  "
            f"{t['container']:<{width_ctr}}  {t['libc']:<{width_libc}}  "
            f"{t['service_controller']}"
        )


def build(args):
    """Build the Docker image for a target."""
    t = _resolve_target(args.target)
    dockerfile = BUILD_CTX / "images" / t["subdir"] / "Dockerfile"
    image = t["image"]
    print(f"Building {image} (target={args.target})...")
    run(
        [
            "docker",
            "build",
            "-f",
            str(dockerfile),
            "-t",
            image,
            str(BUILD_CTX),
        ]
    )
    print(f"Image {image} built successfully.")


def start_container(args):
    """Start the container in detached mode."""
    t = _resolve_target(args.target)
    _stop_existing(t)
    extra_args = args.extra or []
    cmd = [
        "docker",
        "run",
        "-d",
        "--name",
        t["container"],
        "--hostname",
        f"clashtui-{args.target}",
        "--privileged",
    ]
    # systemd needs host cgroup namespace + writable cgroup fs;
    # openrc runs sleep infinity, so --init (tini) is needed as PID 1 to reap
    # zombie processes (otherwise supervise-daemon --stop spins waiting on them).
    if t["service_controller"] == "systemd":
        cmd += [
            "--cgroupns=host",
            "-v",
            "/sys/fs/cgroup:/sys/fs/cgroup:rw",
        ]
    elif t["service_controller"] == "openrc":
        cmd += ["--init"]
    cmd += [
        "-v",
        f"{PROJECT_ROOT}:{CONTAINER_WORKDIR}",
        "-w",
        CONTAINER_WORKDIR,
        *extra_args,
        t["image"],
    ]
    # systemd images use /sbin/init from Dockerfile CMD; openrc images use sleep infinity
    if t["service_controller"] == "openrc":
        cmd += ["sleep", "infinity"]

    print(f"Starting container: {t['container']}")
    run(cmd)
    if t["service_controller"] == "systemd":
        _wait_systemd_ready(t)
    print(f"Container {t['container']} is running.")


def _wait_systemd_ready(t: dict):
    """Wait for container systemd (and lingered user manager, if any) to finish startup."""
    user = t.get("user", "")
    script = r"""
user="$1"
uid=""
if [ -n "$user" ]; then
  uid=$(id -u "$user")
fi
i=0
while [ "$i" -lt 60 ]; do
  state=$(systemctl is-system-running 2>/dev/null || true)
  case "$state" in
    running|degraded)
      if [ -z "$uid" ] || { systemctl is-active --quiet "user@$uid.service" && [ -S "/run/user/$uid/bus" ]; }; then
        exit 0
      fi
      ;;
  esac
  i=$((i + 1))
  sleep 0.25
done
echo "Timed out waiting for systemd readiness in container (state=${state:-unknown})" >&2
if [ -n "$uid" ]; then
  systemctl status "user@$uid.service" --no-pager >&2 || true
fi
exit 1
"""
    run(["docker", "exec", t["container"], "sh", "-c", script, "_", user])


def _stop_existing(t: dict):
    if _container_exists(t):
        print(f"Removing existing container: {t['container']}")
        run(["docker", "stop", t["container"]], check=False)
        run(["docker", "rm", t["container"]], check=False)


def _container_exists(t: dict) -> bool:
    result = subprocess.run(
        [
            "docker",
            "ps",
            "-a",
            "--filter",
            f"name=^{t['container']}$",
            "--format",
            "{{.Names}}",
        ],
        capture_output=True,
        text=True,
    )
    return t["container"] in result.stdout.splitlines()


def _container_running(t: dict) -> bool:
    result = subprocess.run(
        [
            "docker",
            "ps",
            "--filter",
            f"name=^{t['container']}$",
            "--filter",
            "status=running",
            "--format",
            "{{.Names}}",
        ],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        err = result.stderr.strip() or f"docker ps exited with {result.returncode}"
        print(err, file=sys.stderr)
        sys.exit(result.returncode)
    return t["container"] in result.stdout.splitlines()


def _require_running_container(t: dict, target_name: str):
    if not _container_running(t):
        print(
            f"Container {t['container']} is not running. "
            f"Start it first: ./dockers/manage.py -t {target_name} start",
            file=sys.stderr,
        )
        sys.exit(1)


def stop(args):
    """Stop and remove the container."""
    t = _resolve_target(args.target)
    print(f"Stopping {t['container']}...")
    run(["docker", "stop", t["container"]], check=False)
    run(["docker", "rm", t["container"]], check=False)
    print(f"Container {t['container']} removed.")


def _maybe_user_env(t: dict):
    """Return docker exec args for user when target defines one."""
    if "user" in t:
        u = t["user"]
        return [
            "-u",
            u,
            "-e",
            f"USER={u}",
            "-e",
            f"LOGNAME={u}",
            "-e",
            f"HOME=/home/{u}",
        ]
    return []


def shell(args):
    """Open a shell in the running container."""
    t = _resolve_target(args.target)
    extra_args = args.extra or []
    shell_cmd = (
        ["sh", "-c", f'{_USER_RUNTIME_ENV_SH}\nexec "$@"', "_", t["shell"]]
        if "user" in t
        else [t["shell"]]
    )
    cmd = [
        "docker",
        "exec",
        "-it",
        "-w",
        CONTAINER_WORKDIR,
        *_maybe_user_env(t),
        *extra_args,
        t["container"],
        *shell_cmd,
    ]
    os.execvp("docker", cmd)


def status(args):
    """Show container status (all targets)."""
    containers = "|".join(v["container"] for v in TARGETS.values())
    run(["docker", "ps", "-a", "--filter", f"name={containers}"])


def logs(args):
    """Show container logs."""
    t = _resolve_target(args.target)
    follow = ["-f"] if args.follow else []
    run(["docker", "logs", *follow, t["container"]])


def clean(args):
    """Remove container and optionally image."""
    t = _resolve_target(args.target)
    stop(args)
    if args.image:
        print(f"Removing image {t['image']}...")
        run(["docker", "rmi", t["image"]], check=False)


# ── host build & container install/sync ──────────────────────────────


def _build_clashtui(t: dict, debug: bool = False) -> tuple[str, str]:
    """Cross-compile clashtui on the host for the target container."""
    machine = platform.machine().lower()
    if machine in ("x86_64", "amd64"):
        arch = "x86_64"
    elif machine in ("aarch64", "arm64"):
        arch = "aarch64"
    else:
        print(f"Unsupported host architecture: {machine}", file=sys.stderr)
        sys.exit(1)

    libc = t["libc"]
    if libc == "musl":
        rust_target = f"{arch}-unknown-linux-musl"
        zig_target = rust_target
    elif libc == "gnu":
        rust_target = f"{arch}-unknown-linux-gnu"
        zig_target = f"{rust_target}.2.17"
    else:
        print(f"Unsupported target libc: {libc}", file=sys.stderr)
        sys.exit(1)

    profile_dir = "debug" if debug else "release"

    if not shutil.which("cargo") or not shutil.which("zig"):
        print(
            "Missing required host tools: install Zig (https://ziglang.org/) "
            "and cargo-zigbuild (`cargo install cargo-zigbuild`).",
            file=sys.stderr,
        )
        sys.exit(1)

    # Probe via `cargo zigbuild --help`: cargo resolves $CARGO_HOME/bin even when
    # ~/.cargo/bin is not on PATH, and `cargo zigbuild --version` exits with code 2.
    zigbuild_probe = subprocess.run(
        ["cargo", "zigbuild", "--help"],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    if zigbuild_probe.returncode != 0:
        print(
            "cargo-zigbuild is not available. Install Zig (https://ziglang.org/) "
            "and run: cargo install cargo-zigbuild",
            file=sys.stderr,
        )
        sys.exit(1)

    if shutil.which("rustup"):
        installed = subprocess.run(
            ["rustup", "target", "list", "--installed"],
            capture_output=True,
            text=True,
        )
        if installed.returncode != 0:
            err = installed.stderr.strip() or "Failed to list installed rustup targets"
            print(err, file=sys.stderr)
            sys.exit(installed.returncode)
        if rust_target not in installed.stdout.splitlines():
            print(f"Adding rustup target: {rust_target}")
            run(["rustup", "target", "add", rust_target])

    cmd = ["cargo", "zigbuild", "--target", zig_target, "--all-features"]
    if not debug:
        cmd.append("--release")
    print(f"Building clashtui ({zig_target}, {profile_dir})...")
    run(cmd, cwd=PROJECT_ROOT)

    binary = PROJECT_ROOT / "target" / rust_target / profile_dir / "clashtui"
    if not binary.is_file() or binary.stat().st_size == 0:
        print(f"Expected built binary not found or empty: {binary}", file=sys.stderr)
        sys.exit(1)

    return rust_target, profile_dir


def _resolve_container_scope(t: dict, explicit_scope: str | None) -> str:
    """Resolve install scope ('user' or 'system') from explicit flag or container config.yaml."""
    if explicit_scope in ("user", "system"):
        return explicit_scope

    script = r"""
cfg="${CLASHTUI_CONFIG_DIR:-${XDG_CONFIG_HOME:-$HOME/.config}/clashtui}/config.yaml"
if [ -f "$cfg" ] && grep -q '/\.local/clashtui/' "$cfg"; then
  printf user
else
  printf system
fi
"""
    result = subprocess.run(
        [
            "docker",
            "exec",
            "-w",
            CONTAINER_WORKDIR,
            *_maybe_user_env(t),
            t["container"],
            "sh",
            "-c",
            script,
        ],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        err = (
            result.stderr.strip()
            or f"Failed to detect install scope in {t['container']}"
        )
        print(err, file=sys.stderr)
        sys.exit(result.returncode)
    return result.stdout.strip()


def _sync_container_binary(t: dict, rust_target: str, profile_dir: str, scope: str):
    """Atomically replace the clashtui binary inside the container."""
    src = f"{CONTAINER_WORKDIR}/target/{rust_target}/{profile_dir}/clashtui"
    if scope == "user":
        home = f"/home/{t['user']}" if "user" in t else "/root"
        dest = f"{home}/.local/clashtui/bin/clashtui"
    else:
        dest = "/opt/clashtui/bin/clashtui"

    script = r"""
set -eu
src="$1"; dest="$2"; scope="$3"
as_scope() {
  if [ "$scope" = system ] && [ "$(id -u)" -ne 0 ]; then sudo -n -- "$@"; else "$@"; fi
}
as_scope mkdir -p "$(dirname "$dest")"
if [ -f "$dest" ] && [ ! -L "$dest" ] && cmp -s "$src" "$dest"; then
  as_scope chmod 755 "$dest"
else
  tmp=$(as_scope mktemp "$dest.tmp.XXXXXX")
  trap 'as_scope rm -f "$tmp"' EXIT
  as_scope install -m 755 "$src" "$tmp"
  as_scope mv -f "$tmp" "$dest"
  trap - EXIT
fi
"""
    run(
        [
            "docker",
            "exec",
            "-w",
            CONTAINER_WORKDIR,
            *_maybe_user_env(t),
            t["container"],
            "sh",
            "-c",
            script,
            "_",
            src,
            dest,
            scope,
        ]
    )
    print(f"Synced clashtui binary ({scope}): {dest}")


def install_clashtui(args):
    """Build clashtui on the host, run ./installs/install in the container, and sync binary."""
    t = _resolve_target(args.target)
    _require_running_container(t, args.target)

    install_args = list(args.extra or [])
    passthrough_only = any(
        a in ("-h", "--help", "-u", "--uninstall") for a in install_args
    )
    remote_release = any(
        a in ("--prerelease", "--version") or a.startswith("--version=")
        for a in install_args
    )
    use_local_build = not passthrough_only and not remote_release

    rust_target = ""
    profile_dir = ""
    if use_local_build:
        rust_target, profile_dir = _build_clashtui(t, debug=args.debug)
        bin_dir = f"{CONTAINER_WORKDIR}/target/{rust_target}/{profile_dir}"
        has_contrib_dir = any(
            a == "--contrib-dir" or a.startswith("--contrib-dir=") for a in install_args
        )
        if not has_contrib_dir:
            install_args = ["--contrib-dir", "./contrib", *install_args]
    else:
        bin_dir = ""

    tty_args = ["-it"] if sys.stdin.isatty() and sys.stdout.isatty() else []
    script = f"""
bin_dir="$1"; shift
{_USER_RUNTIME_ENV_SH}
if [ -n "$bin_dir" ]; then
  export PATH="$bin_dir:$PATH"
fi
exec ./installs/install "$@"
"""
    run(
        [
            "docker",
            "exec",
            *tty_args,
            "-w",
            CONTAINER_WORKDIR,
            *_maybe_user_env(t),
            t["container"],
            "bash",
            "-c",
            script,
            "_",
            bin_dir,
            *install_args,
        ]
    )

    if use_local_build:
        explicit = "user" if "--is-user" in install_args else None
        scope = _resolve_container_scope(t, explicit)
        _sync_container_binary(t, rust_target, profile_dir, scope)


def update_bin(args):
    """Rebuild clashtui on the host and overwrite the binary inside the container."""
    t = _resolve_target(args.target)
    _require_running_container(t, args.target)
    rust_target, profile_dir = _build_clashtui(t, debug=args.debug)
    scope = _resolve_container_scope(t, args.scope)
    _sync_container_binary(t, rust_target, profile_dir, scope)


# ── main ─────────────────────────────────────────────────────────────


def main():
    top = argparse.ArgumentParser(add_help=False)
    top.add_argument(
        "-t",
        "--target",
        default=DEFAULT_TARGET,
        choices=list(TARGETS.keys()),
        help=f"Target image to use (default: {DEFAULT_TARGET})",
    )

    parser = argparse.ArgumentParser(
        description="Manage clashtui Docker test containers",
        parents=[top],
    )

    sub = parser.add_subparsers(dest="command")

    sub.add_parser("list-targets", help="List all available targets")
    sub.add_parser("build", help="Build the Docker image")

    sub.add_parser(
        "start",
        help="Start the container (detached)",
        epilog="Extra arguments are forwarded to 'docker run'.",
    )

    sub.add_parser("stop", help="Stop and remove the container")

    sub.add_parser(
        "shell",
        help="Open a shell in the container",
        epilog="Extra arguments are forwarded to 'docker exec'.",
    )

    sub.add_parser("status", help="Show container status (all targets)")

    p_logs = sub.add_parser("logs", help="Show container logs")
    p_logs.add_argument("-f", "--follow", action="store_true", help="Follow log output")

    p_clean = sub.add_parser("clean", help="Stop container and optionally remove image")
    p_clean.add_argument("--image", action="store_true", help="Also remove the image")

    p_install = sub.add_parser(
        "install",
        help="Build clashtui on host and run ./installs/install in the container",
        epilog="Extra arguments are forwarded to ./installs/install (use '-- --help' to view installer options).",
    )
    p_install.add_argument(
        "--debug",
        action="store_true",
        help="Build debug binary instead of release",
    )

    p_update_bin = sub.add_parser(
        "update-bin",
        help="Rebuild clashtui on host and overwrite binary in the container",
    )
    p_update_bin.add_argument(
        "--debug",
        action="store_true",
        help="Build debug binary instead of release",
    )
    scope_group = p_update_bin.add_mutually_exclusive_group()
    scope_group.add_argument(
        "--is-user",
        dest="scope",
        action="store_const",
        const="user",
        help="Update user installation (~/.local/clashtui/bin/clashtui)",
    )
    scope_group.add_argument(
        "--system",
        dest="scope",
        action="store_const",
        const="system",
        help="Update system installation (/opt/clashtui/bin/clashtui)",
    )

    argv = sys.argv[1:]
    args, extra = parser.parse_known_args(argv)
    if extra and extra[0] == "--":
        extra = extra[1:]

    if args.command is None:
        if extra:
            parser.error(f"unrecognized arguments: {' '.join(extra)}")
        parser.print_help()
        sys.exit(1)

    top.parse_args(argv[: argv.index(args.command)])

    if args.command in ("start", "shell", "install"):
        args.extra = extra
    elif extra:
        parser.error(f"unrecognized arguments: {' '.join(extra)}")

    commands = {
        "list-targets": list_targets,
        "build": build,
        "start": start_container,
        "stop": stop,
        "shell": shell,
        "status": status,
        "logs": logs,
        "clean": clean,
        "install": install_clashtui,
        "update-bin": update_bin,
    }

    try:
        commands[args.command](args)
    except subprocess.CalledProcessError as exc:
        sys.exit(exc.returncode)
    except KeyboardInterrupt:
        sys.exit(130)


if __name__ == "__main__":
    main()
