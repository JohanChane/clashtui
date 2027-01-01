use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

use super::{
    ActionRequest, ActionResult, ExecPhase, OutputMode, ScriptEnv,
    action::{AUTH_REQUIRED_EXIT_CODE, SCRIPT_DIR_ENV},
};
use crate::{
    command::{CapturedOutput, CommandSpec, Input, ProcessOutput, ProcessOutputMode},
    config::{CoreSection, CoreType},
    test_support::{TempDir, exit_status},
};

struct ShellHarness {
    dir: TempDir,
    manifest_scripts: PathBuf,
    path_env: String,
    cancel: AtomicBool,
}

fn write_executable(path: impl AsRef<Path>, body: &str) {
    let path = path.as_ref();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl ShellHarness {
    fn new(prefix: &str) -> Self {
        let dir = TempDir::new(prefix);
        let stubs = dir.join("stubs");
        std::fs::create_dir_all(&stubs).unwrap();

        let write_exec = |name: &str, body: &str| write_executable(stubs.join(name), body);

        // Always exercise non-root sudo path even inside root containers.
        write_exec(
            "id",
            "#!/bin/sh\nif [ \"${1:-}\" = -u ]; then printf '1000\\n'; else exec /usr/bin/id \"$@\"; fi\n",
        );
        write_exec(
            "sudo",
            r#"#!/bin/sh
if [ "${1:-}" != "-n" ] || [ "${2:-}" != "--" ]; then
    printf 'unexpected sudo args: %s\n' "$*" >&2
    exit 99
fi
shift 2
case "${MOCK_SUDO_MODE:-ok}" in
    ok) exec "$@" ;;
    need_pw)
        [ "${LC_ALL:-}" = C ] && printf 'sudo: a password is required\n' >&2 || printf 'sudo: 需要密码\n' >&2
        exit 1 ;;
    need_tty)
        [ "${LC_ALL:-}" = C ] && printf 'sudo: a terminal is required to read the password\n' >&2 || printf 'sudo: 需要终端\n' >&2
        exit 1 ;;
    sudo_rs)
        [ "${LC_ALL:-}" = C ] && printf 'sudo: interactive authentication is required\n' >&2 || printf 'sudo: 需要交互认证\n' >&2
        exit 1 ;;
    denied)
        printf 'user is not in the sudoers file\n' >&2
        exit 1 ;;
    cmd_fail)
        printf 'backend failure detail\n' >&2
        exit 42 ;;
esac
"#,
        );
        write_exec(
            "systemctl",
            r#"#!/bin/sh
[ -z "${MOCK_LOG:-}" ] || printf 'systemctl %s\n' "$*" >> "$MOCK_LOG"
for arg do
    if [ "$arg" = show ]; then
        printf 'LoadState=loaded\nActiveState=%s\n' "${MOCK_SVC_STATE:-active}"
        exit 0
    fi
done
exit 0
"#,
        );
        write_exec(
            "rc-service",
            r#"#!/bin/sh
if [ "${1:-}" = "--help" ]; then
    printf 'Usage: rc-service [--user]\n'
    exit 0
fi
[ -z "${MOCK_LOG:-}" ] || printf 'rc-service %s\n' "$*" >> "$MOCK_LOG"
is_user=false
if [ "${1:-}" = "--user" ]; then
    is_user=true
    shift
fi
if [ "${1:-}" = "--exists" ]; then
    [ "${MOCK_SVC_EXISTS:-1}" = 1 ] && exit 0
    exit 1
fi
if [ "$is_user" = true ] && [ ! -f "${XDG_RUNTIME_DIR:-}/openrc/softlevel" ]; then
    printf ' * You are attempting to run an openrc service on a system which openrc did not boot.\n * touch %s/openrc/softlevel\n' "${XDG_RUNTIME_DIR:-}" >&2
    exit 1
fi
if [ "${2:-}" = status ]; then
    case "${MOCK_SVC_STATE:-active}" in
        inactive)
            printf ' * status: stopped\n'
            exit 3
            ;;
        unsupervised)
            printf ' * status: unsupervised\n'
            exit 64
            ;;
    esac
    printf ' * status: started\n'
    exit 0
fi
if [ -n "${MOCK_SUPERVISOR_PIDFILE:-}" ] && { [ "${2:-}" = start ] || [ "${2:-}" = restart ]; }; then
    /bin/sleep 30 </dev/null >/dev/null 2>&1 &
    printf '%s\n' "$!" > "$MOCK_SUPERVISOR_PIDFILE"
fi
exit 0
"#,
        );
        write_exec(
            "rc-update",
            r#"#!/bin/sh
[ -z "${MOCK_LOG:-}" ] || printf 'rc-update %s\n' "$*" >> "$MOCK_LOG"
is_user=false
if [ "${1:-}" = "--user" ]; then
    is_user=true
    shift
fi
if [ "$is_user" = true ]; then
    rc_default="${XDG_CONFIG_HOME:-${HOME:-}/.config}/rc/runlevels/default"
    if [ ! -d "$rc_default" ]; then
        printf " * rc-update: \`default' is not a valid runlevel\n" >&2
        exit 1
    fi
fi
if [ "${1:-}" = show ]; then
    if [ "${MOCK_RC_DEFAULT_ENABLED:-1}" = 1 ]; then
        printf ' clashtui_mihomo | default\n'
    fi
fi
exit 0
"#,
        );
        write_exec(
            "launchctl",
            r#"#!/bin/sh
[ -z "${MOCK_LOG:-}" ] || printf 'launchctl %s\n' "$*" >> "$MOCK_LOG"
if [ "${1:-}" = bootout ]; then
    [ -z "${MOCK_BOOTOUT_MARKER:-}" ] || : > "$MOCK_BOOTOUT_MARKER"
    exit 0
fi
if [ "${1:-}" = print ]; then
    case "${2:-}" in
        */*/*|system/*)
            if [ -n "${MOCK_BOOTOUT_MARKER:-}" ] && [ -f "$MOCK_BOOTOUT_MARKER" ]; then
                if [ "${MOCK_BOOTOUT_ASYNC_ONCE:-0}" = "1" ] && [ ! -f "${MOCK_BOOTOUT_MARKER}.polled" ]; then
                    : > "${MOCK_BOOTOUT_MARKER}.polled"
                    printf 'state = terminating\n'
                    exit 0
                fi
                printf 'Could not find service\n' >&2
                exit 113
            fi
            printf 'state = running\n'
            ;;
    esac
    exit 0
fi
exit 0
"#,
        );
        write_exec(
            "sleep",
            "#!/bin/sh\n[ -z \"${MOCK_LOG:-}\" ] || printf 'sleep %s\\n' \"$*\" >> \"$MOCK_LOG\"\nexit 0\n",
        );
        write_exec(
            "uname",
            "#!/bin/sh\nif [ \"${1:-}\" = \"-m\" ]; then printf '%s\\n' \"${MOCK_ARCH:-x86_64}\"; else printf '%s\\n' \"${MOCK_UNAME:-Linux}\"; fi\n",
        );
        write_exec(
            "open",
            "#!/bin/sh\nprintf 'open:%d:%s\\n' \"$#\" \"${1-}\"\n",
        );
        write_exec(
            "xdg-open",
            "#!/bin/sh\nprintf 'xdg-open:%d:%s\\n' \"$#\" \"${1-}\"\n",
        );

        let manifest_scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("contrib/scripts");
        let path_env = format!(
            "{}:{}",
            stubs.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        Self {
            dir,
            manifest_scripts,
            path_env,
            cancel: AtomicBool::new(false),
        }
    }

    fn run_inline(&self, body: &str, sudo_mode: &str) -> ProcessOutput {
        crate::command::run(
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), body.into()],
                cwd: Some(self.manifest_scripts.clone()),
                envs: vec![
                    ("PATH".into(), self.path_env.clone().into()),
                    ("LC_ALL".into(), "zh_CN.UTF-8".into()),
                    ("MOCK_SUDO_MODE".into(), sudo_mode.into()),
                    (
                        SCRIPT_DIR_ENV.into(),
                        self.manifest_scripts.as_os_str().to_os_string(),
                    ),
                ],
                stdin: Input::Closed,
                output: capture_mode(),
                timeout: Some(Duration::from_secs(15)),
                keep_children_on_success: false,
            },
            &self.cancel,
        )
        .unwrap()
    }

    fn run_lib(&self, fn_name: &str, post_echo: &str, args: &[&str]) -> ProcessOutput {
        let body = format!(
            "set -eu\n. \"$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh\"\npath=untouched\n{fn_name} \"$@\"\n{post_echo}\n"
        );
        let mut full_args: Vec<OsString> = vec!["-c".into(), body.into(), "test-sh".into()];
        full_args.extend(args.iter().map(OsString::from));
        crate::command::run(
            CommandSpec {
                program: "/bin/sh".into(),
                args: full_args,
                cwd: Some(self.dir.to_path_buf()),
                envs: vec![
                    ("PATH".into(), self.path_env.clone().into()),
                    (
                        SCRIPT_DIR_ENV.into(),
                        self.manifest_scripts.as_os_str().to_os_string(),
                    ),
                ],
                stdin: Input::Closed,
                output: capture_mode(),
                timeout: Some(Duration::from_secs(15)),
                keep_children_on_success: false,
            },
            &self.cancel,
        )
        .unwrap()
    }

    fn run_script(
        &self,
        rel_script: &str,
        args: &[&str],
        inject_dir: Option<&Path>,
        extra_envs: &[(&str, &str)],
        stdin: Input,
    ) -> ProcessOutput {
        let script_path = self.manifest_scripts.join(rel_script);
        let mut full_args: Vec<OsString> = Vec::new();
        let mut envs = vec![
            ("PATH".into(), self.path_env.clone().into()),
            ("SSH_TTY".into(), "".into()),
            ("SSH_CONNECTION".into(), "".into()),
            ("SSH_CLIENT".into(), "".into()),
            ("DISPLAY".into(), "".into()),
            ("WAYLAND_DISPLAY".into(), "".into()),
        ];
        if let Some(script_dir) = inject_dir {
            full_args.push(script_path.as_os_str().to_os_string());
            full_args.extend(args.iter().map(OsString::from));
            envs.push((SCRIPT_DIR_ENV.into(), script_dir.as_os_str().to_os_string()));
        } else {
            full_args.push("-c".into());
            full_args.push("unset CLASHTUI_SCRIPT_DIR; exec /bin/sh \"$@\"".into());
            full_args.push("unset-wrapper".into());
            full_args.push(script_path.as_os_str().to_os_string());
            full_args.extend(args.iter().map(OsString::from));
        }
        for (k, v) in extra_envs {
            envs.push(((*k).into(), (*v).into()));
        }
        crate::command::run(
            CommandSpec {
                program: "/bin/sh".into(),
                args: full_args,
                cwd: Some(self.dir.to_path_buf()),
                envs,
                stdin,
                output: capture_mode(),
                timeout: Some(Duration::from_secs(15)),
                keep_children_on_success: false,
            },
            &self.cancel,
        )
        .unwrap()
    }
}

fn capture_mode() -> ProcessOutputMode {
    ProcessOutputMode::Capture {
        stdout_limit: 64 * 1024,
        stderr_limit: 64 * 1024,
        fail_on_stdout_overflow: false,
    }
}

fn assert_fail(res: &ProcessOutput, expected_msg: &str, context: &str) {
    let stderr = String::from_utf8_lossy(&res.captured.stderr);
    assert_eq!(
        res.status.code(),
        Some(1),
        "{context}: expected exit 1, stderr={stderr:?}"
    );
    assert!(
        stderr.contains(expected_msg),
        "{context}: expected stderr containing {expected_msg:?}, got {stderr:?}"
    );
    assert!(
        !stderr.contains("unbound variable") && !stderr.contains("parameter not set"),
        "{context}: triggered set -u failure: {stderr:?}"
    );
}

#[test]
fn unix_shell_lib_and_service_scripts_follow_auth_exit_protocol() {
    let h = ShellHarness::new("clashtui-sh-proto");

    let lib_ok = h.run_inline(
        r#"set -eu
. "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"
out=$(run_privileged printf 'hello-stdout')
printf '%s|%s' "$out" "$LC_ALL"
"#,
        "ok",
    );
    assert_eq!(lib_ok.status.code(), Some(0));
    assert_eq!(lib_ok.captured.stdout, b"hello-stdout|zh_CN.UTF-8");
    assert!(lib_ok.captured.stderr.is_empty());

    for auth_mode in ["need_pw", "need_tty", "sudo_rs"] {
        let res = h.run_inline(
            r#"set -eu
. "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"
run_privileged true || fail 'must not override 77'
"#,
            auth_mode,
        );
        assert_eq!(
            res.status.code(),
            Some(AUTH_REQUIRED_EXIT_CODE),
            "mode {auth_mode} stderr={:?}",
            String::from_utf8_lossy(&res.captured.stderr)
        );
        assert!(res.captured.stderr.is_empty());
    }

    let lib_cmd_fail = h.run_inline(
        "set -u\n. \"$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh\"\nrun_privileged true\n",
        "cmd_fail",
    );
    assert_eq!(lib_cmd_fail.status.code(), Some(42));
    assert!(
        String::from_utf8_lossy(&lib_cmd_fail.captured.stderr).contains("backend failure detail")
    );

    let lib_or_fail = h.run_inline(
        "set -eu\n. \"$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh\"\nrun_privileged true || fail 'wrapped error'\n",
        "denied",
    );
    assert_fail(&lib_or_fail, "wrapped error", "denied || fail");
    assert!(
        String::from_utf8_lossy(&lib_or_fail.captured.stderr).contains("not in the sudoers file")
    );

    let bootout_marker = h.dir.join("bootout.marker");
    for (rel_script, op, expect_fail_code) in [
        ("coresrvctrl/systemd/service.sh", "start", 42),
        ("coresrvctrl/openrc/service.sh", "start", 42),
        ("coresrvctrl/launchd/service.sh", "enable-autostart", 42),
        // launchd stop exercises `run_launchctl bootout "$target" || fail ...`
        ("coresrvctrl/launchd/service.sh", "stop", 1),
    ] {
        for inject_dir in [Some(h.manifest_scripts.as_path()), None] {
            let args = [
                "--operation",
                op,
                "--scope",
                "system",
                "--service-name",
                "clashtui_mihomo",
            ];
            let _ = std::fs::remove_file(&bootout_marker);
            let marker_str = bootout_marker.to_str().unwrap();

            let ok = h.run_script(
                rel_script,
                &args,
                inject_dir,
                &[
                    ("MOCK_SUDO_MODE", "ok"),
                    ("MOCK_SVC_STATE", "inactive"),
                    ("MOCK_BOOTOUT_MARKER", marker_str),
                ],
                Input::Closed,
            );
            assert_eq!(
                ok.status.code(),
                Some(0),
                "{rel_script} {op} inject={} stderr={:?}",
                inject_dir.is_some(),
                String::from_utf8_lossy(&ok.captured.stderr)
            );
            if rel_script.contains("launchd") && op == "stop" {
                assert!(
                    bootout_marker.exists(),
                    "launchd stop should invoke bootout"
                );
            }

            for auth_mode in ["need_pw", "sudo_rs"] {
                let _ = std::fs::remove_file(&bootout_marker);
                let auth = h.run_script(
                    rel_script,
                    &args,
                    inject_dir,
                    &[
                        ("MOCK_SUDO_MODE", auth_mode),
                        ("MOCK_SVC_STATE", "inactive"),
                        ("MOCK_BOOTOUT_MARKER", marker_str),
                    ],
                    Input::Closed,
                );
                assert_eq!(
                    auth.status.code(),
                    Some(AUTH_REQUIRED_EXIT_CODE),
                    "{rel_script} {op} {auth_mode}"
                );
            }

            let _ = std::fs::remove_file(&bootout_marker);
            let failed = h.run_script(
                rel_script,
                &args,
                inject_dir,
                &[
                    ("MOCK_SUDO_MODE", "cmd_fail"),
                    ("MOCK_SVC_STATE", "inactive"),
                    ("MOCK_BOOTOUT_MARKER", marker_str),
                ],
                Input::Closed,
            );
            assert_eq!(failed.status.code(), Some(expect_fail_code));
            assert!(
                String::from_utf8_lossy(&failed.captured.stderr).contains("backend failure detail")
            );
        }
    }

    // End-to-end ScriptConfig::execute -> command::run with unix.json template.
    let unix_template = std::fs::read_to_string(h.manifest_scripts.join("unix.json")).unwrap();
    let rendered = unix_template
        .replace("${backend}", "systemd")
        .replace("\"${scope}\"", "\"system\"");
    let config = super::config::parse(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("contrib")
            .as_path(),
        &rendered,
    )
    .unwrap();
    let mut section = CoreSection::default();
    section.core_service.service_name = "clashtui_mihomo".into();
    let env = ScriptEnv {
        core: CoreType::Mihomo,
        section: &section,
        stdin_is_terminal: true,
    };

    let mut modes = Vec::new();
    let ok_res = config
        .execute(
            env,
            ActionRequest::Run("start_core".into()),
            &h.cancel,
            || anyhow::bail!("no port"),
            |mode, mut spec| {
                modes.push(mode);
                spec.envs.push(("PATH".into(), h.path_env.clone().into()));
                spec.envs.push(("MOCK_SUDO_MODE".into(), "ok".into()));
                spec.envs.push(("MOCK_SVC_STATE".into(), "inactive".into()));
                crate::command::run(spec, &h.cancel)
            },
        )
        .unwrap();
    assert_eq!(modes, [ExecPhase::Background]);
    let ActionResult::Completed { display, process } = ok_res else {
        panic!()
    };
    assert_eq!(display, OutputMode::ErrorOnly);
    assert!(process.unwrap().status.success());

    let mut modes = Vec::new();
    let esc_res = config
        .execute(
            env,
            ActionRequest::Run("start_core".into()),
            &h.cancel,
            || anyhow::bail!("no port"),
            |mode, mut spec| {
                modes.push(mode);
                if mode == ExecPhase::Background {
                    spec.envs.push(("PATH".into(), h.path_env.clone().into()));
                    spec.envs.push(("MOCK_SUDO_MODE".into(), "need_pw".into()));
                    spec.envs.push(("MOCK_SVC_STATE".into(), "inactive".into()));
                    crate::command::run(spec, &h.cancel)
                } else {
                    Ok(ProcessOutput {
                        status: exit_status(0),
                        captured: CapturedOutput::default(),
                    })
                }
            },
        )
        .unwrap();
    assert_eq!(
        modes,
        [
            ExecPhase::Background,
            ExecPhase::Interactive { escalated: true }
        ]
    );
    let ActionResult::Completed { display, process } = esc_res else {
        panic!()
    };
    assert_eq!(display, OutputMode::Silent);
    assert!(process.unwrap().status.success());
}

#[test]
fn unix_shell_named_args_and_script_entry_contracts() {
    let h = ShellHarness::new("clashtui-sh-args");

    let ok = h.run_lib(
        "parse_service_args",
        "printf '%s|%s|%s' \"$operation\" \"$scope\" \"$service\"",
        &[
            "--service-name",
            "clashtui_mihomo",
            "--scope=system",
            "--operation",
            "uninstall",
        ],
    );
    assert_eq!(ok.status.code(), Some(0));
    assert_eq!(ok.captured.stdout, b"uninstall|system|clashtui_mihomo");

    let last_wins = h.run_lib(
        "parse_service_args",
        "printf '%s|%s|%s' \"$operation\" \"$scope\" \"$service\"",
        &[
            "--operation",
            "stop",
            "--scope",
            "user",
            "--service-name",
            "old",
            "--operation=reload",
            "--scope=system",
            "--service-name=svc.1@test:foo-bar",
        ],
    );
    assert_eq!(last_wins.status.code(), Some(0));
    assert_eq!(
        last_wins.captured.stdout,
        b"reload|system|svc.1@test:foo-bar"
    );

    for (args, expected) in [
        (
            vec!["start", "system", "clashtui_mihomo"],
            "Unknown argument: start",
        ),
        (
            vec!["--operation", "start", "--service-name", "clashtui_mihomo"],
            "Missing required option: --scope",
        ),
        (
            vec!["--scope", "system", "--service-name", "clashtui_mihomo"],
            "Missing required option: --operation",
        ),
        (
            vec!["--operation", "start", "--scope", "system"],
            "Missing required option: --service-name",
        ),
        (
            vec![
                "--scope",
                "system",
                "--service-name",
                "clashtui_mihomo",
                "--operation",
            ],
            "Missing value for --operation",
        ),
        (
            vec![
                "--operation=",
                "--scope",
                "system",
                "--service-name",
                "clashtui_mihomo",
            ],
            "Missing value for --operation",
        ),
        (
            vec![
                "--operation",
                "start",
                "--scope=",
                "--service-name",
                "clashtui_mihomo",
            ],
            "Missing value for --scope",
        ),
        (
            vec![
                "--operation",
                "start",
                "--scope",
                "system",
                "--service-name=",
            ],
            "Missing value for --service-name",
        ),
        (
            vec![
                "--operation",
                "start",
                "--scope",
                "system",
                "--service-name",
                "-bad",
            ],
            "Invalid service name",
        ),
        (
            vec![
                "--operation",
                "bogus",
                "--scope",
                "system",
                "--service-name",
                "clashtui_mihomo",
            ],
            "Unknown operation: bogus",
        ),
        (
            vec![
                "--operation",
                "start",
                "--scope",
                "global",
                "--service-name",
                "clashtui_mihomo",
            ],
            "Unknown scope: global",
        ),
    ] {
        let res = h.run_lib("parse_service_args", "", &args);
        assert_fail(&res, expected, &format!("parse_service_args {args:?}"));
    }

    let open_ok = h.run_lib(
        "parse_open_args",
        "printf '%s|%s' \"$path\" \"$target_path\"",
        &["--path", "/tmp/first", "--path=/dir/--weird=name"],
    );
    assert_eq!(open_ok.status.code(), Some(0));
    assert_eq!(open_ok.captured.stdout, b"untouched|/dir/--weird=name");

    for (args, expected) in [
        (vec!["/tmp/a"], "Unknown argument: /tmp/a"),
        (vec![], "Missing required option: --path"),
        (vec!["--path"], "Missing value for --path"),
        (vec!["--path="], "Missing value for --path"),
        (
            vec!["--path", "relative/path"],
            "open.sh: --path must be absolute",
        ),
    ] {
        let res = h.run_lib("parse_open_args", "", &args);
        assert_fail(&res, expected, &format!("parse_open_args {args:?}"));
    }

    let copy_default = h.run_lib("parse_copy_args", "printf '%s' \"$backend\"", &[]);
    assert_eq!(copy_default.status.code(), Some(0));
    assert_eq!(copy_default.captured.stdout, b"auto");

    let copy_eq = h.run_lib(
        "parse_copy_args",
        "printf '%s' \"$backend\"",
        &["--backend", "xclip", "--backend=osc52"],
    );
    assert_eq!(copy_eq.status.code(), Some(0));
    assert_eq!(copy_eq.captured.stdout, b"osc52");

    for (args, expected) in [
        (vec!["auto"], "Unknown argument: auto"),
        (vec!["--backend"], "Missing value for --backend"),
        (vec!["--backend="], "Missing value for --backend"),
        (
            vec!["--backend", "unknown"],
            "Unknown clipboard backend: unknown",
        ),
    ] {
        let res = h.run_lib("parse_copy_args", "", &args);
        assert_fail(&res, expected, &format!("parse_copy_args {args:?}"));
    }

    // Real service.sh scripts: status + user-scope uninstall + legacy positional rejection.
    let home = h.dir.join("home");
    let xdg_cfg = home.join(".config");
    let xdg_rt = h.dir.join("runtime");
    std::fs::create_dir_all(xdg_cfg.join("systemd/user")).unwrap();
    std::fs::create_dir_all(xdg_cfg.join("rc/init.d")).unwrap();
    std::fs::create_dir_all(home.join("Library/LaunchAgents")).unwrap();
    std::fs::create_dir_all(&xdg_rt).unwrap();

    for (rel_script, unit_file) in [
        (
            "coresrvctrl/systemd/service.sh",
            xdg_cfg.join("systemd/user/clashtui_mihomo.service"),
        ),
        (
            "coresrvctrl/openrc/service.sh",
            xdg_cfg.join("rc/init.d/clashtui_mihomo"),
        ),
        (
            "coresrvctrl/launchd/service.sh",
            home.join("Library/LaunchAgents/clashtui_mihomo.plist"),
        ),
    ] {
        for inject_dir in [Some(h.manifest_scripts.as_path()), None] {
            let ok = h.run_script(
                rel_script,
                &[
                    "--service-name",
                    "clashtui_mihomo",
                    "--scope=system",
                    "--operation=status",
                ],
                inject_dir,
                &[],
                Input::Closed,
            );
            assert_eq!(ok.status.code(), Some(0));
            assert_eq!(ok.captured.stdout, b"active\n");

            std::fs::write(&unit_file, "unit").unwrap();
            let bootout_marker = h.dir.join("uninstall.bootout");
            let _ = std::fs::remove_file(&bootout_marker);
            let uninst = h.run_script(
                rel_script,
                &[
                    "--operation=uninstall",
                    "--scope=user",
                    "--service-name=clashtui_mihomo",
                ],
                inject_dir,
                &[
                    ("HOME", home.to_str().unwrap()),
                    ("XDG_CONFIG_HOME", xdg_cfg.to_str().unwrap()),
                    ("XDG_RUNTIME_DIR", xdg_rt.to_str().unwrap()),
                    ("MOCK_BOOTOUT_MARKER", bootout_marker.to_str().unwrap()),
                ],
                Input::Closed,
            );
            assert_eq!(
                uninst.status.code(),
                Some(0),
                "{rel_script} uninstall stderr={:?}",
                String::from_utf8_lossy(&uninst.captured.stderr)
            );
            assert!(!unit_file.exists(), "{rel_script} did not remove unit file");

            if rel_script.contains("launchd") {
                // Verify launchd unload_service polls until asynchronous bootout finishes.
                std::fs::write(&unit_file, "unit").unwrap();
                let async_marker = h.dir.join("async.bootout");
                let _ = std::fs::remove_file(&async_marker);
                let _ = std::fs::remove_file(h.dir.join("async.bootout.polled"));
                let async_uninst = h.run_script(
                    rel_script,
                    &[
                        "--operation=uninstall",
                        "--scope=user",
                        "--service-name=clashtui_mihomo",
                    ],
                    inject_dir,
                    &[
                        ("HOME", home.to_str().unwrap()),
                        ("MOCK_BOOTOUT_MARKER", async_marker.to_str().unwrap()),
                        ("MOCK_BOOTOUT_ASYNC_ONCE", "1"),
                    ],
                    Input::Closed,
                );
                assert_eq!(
                    async_uninst.status.code(),
                    Some(0),
                    "launchd async bootout uninstall stderr={:?}",
                    String::from_utf8_lossy(&async_uninst.captured.stderr)
                );
                assert!(h.dir.join("async.bootout.polled").exists());
                assert!(!unit_file.exists());
            }

            let legacy = h.run_script(
                rel_script,
                &["start", "system", "clashtui_mihomo"],
                inject_dir,
                &[],
                Input::Closed,
            );
            assert_fail(&legacy, "Unknown argument: start", rel_script);
        }
    }

    // Real copy.sh
    let sample = b"hello\n\n";
    let expected_osc52 = b"\x1b]52;c;aGVsbG8KCg==\x07";
    for inject_dir in [Some(h.manifest_scripts.as_path()), None] {
        let default_auto = h.run_script(
            "clipboard/copy.sh",
            &[],
            inject_dir,
            &[("SSH_TTY", "/dev/pts/0")],
            Input::Bytes(sample.to_vec()),
        );
        assert_eq!(default_auto.status.code(), Some(0));
        assert_eq!(default_auto.captured.stdout, expected_osc52);

        for args in [&["--backend", "osc52"][..], &["--backend=osc52"][..]] {
            let explicit = h.run_script(
                "clipboard/copy.sh",
                args,
                inject_dir,
                &[],
                Input::Bytes(sample.to_vec()),
            );
            assert_eq!(explicit.status.code(), Some(0));
            assert_eq!(explicit.captured.stdout, expected_osc52);
        }

        for (args, expected) in [
            (vec!["auto"], "Unknown argument: auto"),
            (vec!["--backend"], "Missing value for --backend"),
            (
                vec!["--backend", "unknown"],
                "Unknown clipboard backend: unknown",
            ),
        ] {
            let res = h.run_script(
                "clipboard/copy.sh",
                &args,
                inject_dir,
                &[],
                Input::Bytes(b"x".to_vec()),
            );
            assert_fail(&res, expected, &format!("copy.sh {args:?}"));
        }
    }

    // Real open.sh
    for inject_dir in [Some(h.manifest_scripts.as_path()), None] {
        let darwin_ok = h.run_script(
            "files/open.sh",
            &["--path", "/dir/--weird=name"],
            inject_dir,
            &[("MOCK_UNAME", "Darwin")],
            Input::Closed,
        );
        assert_eq!(darwin_ok.status.code(), Some(0));
        assert_eq!(darwin_ok.captured.stdout, b"open:1:/dir/--weird=name\n");

        let linux_ok = h.run_script(
            "files/open.sh",
            &["--path=/dir/--weird=name"],
            inject_dir,
            &[("MOCK_UNAME", "Linux"), ("DISPLAY", ":0")],
            Input::Closed,
        );
        assert_eq!(linux_ok.status.code(), Some(0));
        assert_eq!(linux_ok.captured.stdout, b"xdg-open:1:/dir/--weird=name\n");

        let no_desktop = h.run_script(
            "files/open.sh",
            &["--path", "/tmp/a"],
            inject_dir,
            &[("MOCK_UNAME", "Linux")],
            Input::Closed,
        );
        assert_fail(&no_desktop, "mode: \"interactive\"", "open.sh no desktop");
    }
}

#[test]
fn openrc_user_service_requires_running_session_except_on_uninstall() {
    let h = ShellHarness::new("clashtui-openrc-user");
    let home = h.dir.join("home");
    let xdg_cfg = home.join(".config");
    let xdg_rt = h.dir.join("runtime");
    let mock_log = h.dir.join("openrc.log");
    let unit_file = xdg_cfg.join("rc/init.d/clashtui_mihomo");
    let softlevel = xdg_rt.join("openrc/softlevel");
    let default_runlevel = xdg_cfg.join("rc/runlevels/default");

    std::fs::create_dir_all(unit_file.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&xdg_rt).unwrap();
    std::fs::write(&unit_file, "#!/sbin/openrc-run\n").unwrap();

    let run_openrc_user = |op: &str, svc_state: &str| -> ProcessOutput {
        h.run_script(
            "coresrvctrl/openrc/service.sh",
            &[
                "--operation",
                op,
                "--scope",
                "user",
                "--service-name",
                "clashtui_mihomo",
            ],
            Some(h.manifest_scripts.as_path()),
            &[
                ("HOME", home.to_str().unwrap()),
                ("XDG_CONFIG_HOME", xdg_cfg.to_str().unwrap()),
                ("XDG_RUNTIME_DIR", xdg_rt.to_str().unwrap()),
                ("MOCK_LOG", mock_log.to_str().unwrap()),
                ("MOCK_SVC_STATE", svc_state),
            ],
            Input::Closed,
        )
    };

    // 1. Without an OS-started OpenRC user session (no softlevel), runtime operations fail fast without creating files.
    for op in [
        "status",
        "start",
        "stop",
        "restart",
        "reload",
        "enable-autostart",
        "disable-autostart",
    ] {
        let res = run_openrc_user(op, "inactive");
        assert_fail(
            &res,
            "OpenRC user session is not running",
            &format!("unbooted openrc user {op}"),
        );
    }
    assert!(!softlevel.exists());
    assert!(!default_runlevel.exists());
    assert!(!mock_log.exists());

    // 2. Uninstall still cleans up unit and runlevel symlink even when the OpenRC user session is stopped.
    std::fs::create_dir_all(&default_runlevel).unwrap();
    let runlevel_link = default_runlevel.join("clashtui_mihomo");
    std::os::unix::fs::symlink(&unit_file, &runlevel_link).unwrap();
    let unbooted_uninstall = run_openrc_user("uninstall", "inactive");
    assert_eq!(
        unbooted_uninstall.status.code(),
        Some(0),
        "unbooted uninstall stderr={:?}",
        String::from_utf8_lossy(&unbooted_uninstall.captured.stderr)
    );
    assert!(!unit_file.exists());
    assert!(std::fs::symlink_metadata(&runlevel_link).is_err());

    // 3. When the OS has initialized the OpenRC user session (softlevel + runlevels/default), lifecycle ops run natively.
    std::fs::write(&unit_file, "#!/sbin/openrc-run\n").unwrap();
    std::fs::create_dir_all(softlevel.parent().unwrap()).unwrap();
    std::fs::write(&softlevel, "default\n").unwrap();

    let status_inactive = run_openrc_user("status", "inactive");
    assert_eq!(status_inactive.status.code(), Some(0));
    assert_eq!(status_inactive.captured.stdout, b"inactive\n");

    let status_unsupervised = run_openrc_user("status", "unsupervised");
    assert_eq!(status_unsupervised.status.code(), Some(0));
    assert_eq!(status_unsupervised.captured.stdout, b"inactive\n");

    let _ = std::fs::remove_file(&mock_log);
    let enable = run_openrc_user("enable-autostart", "inactive");
    assert_eq!(enable.status.code(), Some(0));
    assert!(
        std::fs::read_to_string(&mock_log)
            .unwrap()
            .contains("rc-update --user add clashtui_mihomo default")
    );

    let _ = std::fs::remove_file(&mock_log);
    let sup_pidfile = h.dir.join("supervisor.pid");
    let start = h.run_script(
        "coresrvctrl/openrc/service.sh",
        &[
            "--operation",
            "start",
            "--scope",
            "user",
            "--service-name",
            "clashtui_mihomo",
        ],
        Some(h.manifest_scripts.as_path()),
        &[
            ("HOME", home.to_str().unwrap()),
            ("XDG_CONFIG_HOME", xdg_cfg.to_str().unwrap()),
            ("XDG_RUNTIME_DIR", xdg_rt.to_str().unwrap()),
            ("MOCK_LOG", mock_log.to_str().unwrap()),
            ("MOCK_SVC_STATE", "inactive"),
            ("MOCK_SUPERVISOR_PIDFILE", sup_pidfile.to_str().unwrap()),
        ],
        Input::Closed,
    );
    assert_eq!(start.status.code(), Some(0));
    assert!(
        std::fs::read_to_string(&mock_log)
            .unwrap()
            .contains("rc-service --user clashtui_mihomo start")
    );
    #[cfg(target_os = "linux")]
    {
        use nix::{
            sys::signal::{Signal, kill},
            unistd::Pid,
        };
        let sup_pid: i32 = std::fs::read_to_string(&sup_pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let pid = Pid::from_raw(sup_pid);
        let alive = kill(pid, None).is_ok();
        let _ = kill(pid, Signal::SIGKILL);
        assert!(
            alive,
            "OpenRC supervise-daemon child must survive command process-group cleanup via setsid"
        );
    }

    let _ = std::fs::remove_file(&mock_log);
    let uninstall = run_openrc_user("uninstall", "active");
    assert_eq!(uninstall.status.code(), Some(0));
    let log = std::fs::read_to_string(&mock_log).unwrap();
    assert!(log.contains("rc-service --user clashtui_mihomo stop"));
    assert!(log.contains("rc-update --user del clashtui_mihomo default"));
    assert!(!unit_file.exists());
}
