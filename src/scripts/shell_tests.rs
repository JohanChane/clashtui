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

impl ShellHarness {
    fn new(prefix: &str) -> Self {
        let dir = TempDir::new(prefix);
        let stubs = dir.join("stubs");
        std::fs::create_dir_all(&stubs).unwrap();

        let write_exec = |name: &str, body: &str| {
            let path = stubs.join(name);
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };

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
[ -z "${MOCK_LOG:-}" ] || printf 'rc-service %s\n' "$*" >> "$MOCK_LOG"
[ "${1:-}" = "--user" ] && shift
if [ "${1:-}" = "--exists" ]; then
    exit 0
fi
if [ "${2:-}" = status ]; then
    if [ "${MOCK_SVC_STATE:-active}" = inactive ]; then
        printf ' * status: stopped\n'
        exit 3
    fi
    printf ' * status: started\n'
fi
exit 0
"#,
        );
        write_exec(
            "rc-update",
            r#"#!/bin/sh
[ -z "${MOCK_LOG:-}" ] || printf 'rc-update %s\n' "$*" >> "$MOCK_LOG"
[ "${1:-}" = "--user" ] && shift
if [ "${1:-}" = show ]; then
    printf ' clashtui_mihomo | default\n'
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
                timeout: Some(Duration::from_secs(5)),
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
                timeout: Some(Duration::from_secs(5)),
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
                timeout: Some(Duration::from_secs(5)),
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
    write_exec_stub(&h.dir.join("stubs/rc-service-user-help"), &h);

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

fn write_exec_stub(_unused: &Path, h: &ShellHarness) {
    // Ensure `rc-service --help` advertises `--user` for OpenRC user-scope tests.
    let rc_service = h.dir.join("stubs/rc-service");
    let body = r#"#!/bin/sh
if [ "${1:-}" = "--help" ]; then
    printf 'Usage: rc-service [--user]\n'
    exit 0
fi
[ "${1:-}" = "--user" ] && shift
if [ "${1:-}" = "--exists" ]; then
    exit 0
fi
if [ "${2:-}" = status ]; then
    if [ "${MOCK_SVC_STATE:-active}" = inactive ]; then
        printf ' * status: stopped\n'
        exit 3
    fi
    printf ' * status: started\n'
fi
exit 0
"#;
    std::fs::write(&rc_service, body).unwrap();
    std::fs::set_permissions(&rc_service, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn unix_installer_preserves_configs_auto_detects_install_and_resets_with_flag() {
    let h = ShellHarness::new("installer-lifecycle");
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let installer = manifest_dir.join("installs/install");
    let contrib = manifest_dir.join("contrib");

    let home = h.dir.join("home");
    let xdg_cfg = home.join(".config");
    let cfg_dir = xdg_cfg.join("clashtui");
    let user_install = home.join(".local/clashtui");
    let sys_install = h.dir.join("mock-opt-clashtui");
    let preinstalled_bins = h.dir.join("prebins");
    let curl_log = h.dir.join("curl.log");
    std::fs::create_dir_all(&preinstalled_bins).unwrap();
    std::fs::create_dir_all(&xdg_cfg).unwrap();

    for (name, ver) in [("clashtui", "v1"), ("sing-box", "v1"), ("mihomo", "v1")] {
        let p = preinstalled_bins.join(name);
        std::fs::write(&p, format!("#!/bin/sh\nprintf '%s-%s\\n' {name} {ver}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let curl_stub = h.dir.join("stubs/curl");
    let curl_body = r#"#!/bin/sh
set -eu
out=""
url=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        -o|--output) out="$2"; shift 2 ;;
        -H) shift 2 ;;
        --connect-timeout|--retry) shift 2 ;;
        -*) shift ;;
        *) url="$1"; shift ;;
    esac
done
printf '%s\n' "$url" >> "$MOCK_CURL_LOG"
ver="${MOCK_DL_VER:-v2}"
case "$url" in
    */releases/latest*|*/releases?per_page=1*)
        printf '{"tag_name": "v1.0.0"}\n' > "$out"
        ;;
    *sing-box-*.tar.gz)
        tmp=$(mktemp -d)
        base=$(basename "$url" .tar.gz)
        mkdir -p "$tmp/$base"
        printf '#!/bin/sh\nprintf "sing-box-%s\\n"\n' "$ver" > "$tmp/$base/sing-box"
        chmod 755 "$tmp/$base/sing-box"
        tar -czf "$out" -C "$tmp" "$base"
        rm -rf "$tmp"
        ;;
    *clashtui-*.gz)
        printf '#!/bin/sh\nprintf "clashtui-%s\\n"\n' "$ver" | gzip -c > "$out"
        ;;
    *mihomo-*.gz)
        printf '#!/bin/sh\nprintf "mihomo-%s\\n"\n' "$ver" | gzip -c > "$out"
        ;;
    *)
        printf 'mock-data-%s\n' "$ver" > "$out"
        ;;
esac
"#;
    std::fs::write(&curl_stub, curl_body).unwrap();
    std::fs::set_permissions(&curl_stub, std::fs::Permissions::from_mode(0o755)).unwrap();

    let wrapper = h.dir.join("run_installer.sh");
    let wrapper_body = format!(
        r#"#!/usr/bin/env bash
source "{}"
installation_dir() {{
  case "$1:$2" in
    user:*) printf '%s/.local/clashtui' "$HOME" ;;
    *) printf '%s' "$MOCK_SYS_DIR" ;;
  esac
}}
main "$@"
"#,
        installer.display()
    );
    std::fs::write(&wrapper, wrapper_body).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();

    let path_with_prebins = format!("{}:{}", preinstalled_bins.display(), h.path_env);
    let run_installer = |args: &[&str], dl_ver: &str| -> ProcessOutput {
        let mut cmd_args = vec![wrapper.as_os_str().to_os_string()];
        cmd_args.extend(args.iter().map(OsString::from));
        crate::command::run(
            CommandSpec {
                program: "bash".into(),
                args: cmd_args,
                cwd: Some(h.dir.to_path_buf()),
                envs: vec![
                    ("PATH".into(), path_with_prebins.clone().into()),
                    ("HOME".into(), home.as_os_str().to_os_string()),
                    ("XDG_CONFIG_HOME".into(), xdg_cfg.as_os_str().to_os_string()),
                    (
                        "MOCK_SYS_DIR".into(),
                        sys_install.as_os_str().to_os_string(),
                    ),
                    ("MOCK_CURL_LOG".into(), curl_log.as_os_str().to_os_string()),
                    ("MOCK_DL_VER".into(), dl_ver.into()),
                ],
                stdin: Input::Closed,
                output: capture_mode(),
                timeout: Some(Duration::from_secs(10)),
                keep_children_on_success: false,
            },
            &h.cancel,
        )
        .unwrap()
    };

    // 1. Flag conflict validations
    let bad_no_core = run_installer(&["--no-core-upgrade", "--no-prompt"], "v2");
    assert_ne!(bad_no_core.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&bad_no_core.captured.stderr)
            .contains("--no-core-upgrade requires --upgrade")
    );

    let bad_reset_uninstall =
        run_installer(&["--uninstall", "--reset-config", "--no-prompt"], "v2");
    assert_ne!(bad_reset_uninstall.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&bad_reset_uninstall.captured.stderr)
            .contains("Cannot combine --reset-config with --uninstall")
    );

    let contrib_arg = contrib.to_str().unwrap();

    // 2. Initial user install with sing-box only
    let init = run_installer(
        &[
            "--is-user",
            "--core",
            "sing-box",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            contrib_arg,
            "--no-prompt",
        ],
        "v2",
    );
    let init_stderr = String::from_utf8_lossy(&init.captured.stderr);
    assert_eq!(init.status.code(), Some(0), "init stderr: {init_stderr}");
    assert!(user_install.join("bin/clashtui").is_file());
    assert!(
        !std::fs::symlink_metadata(user_install.join("bin/clashtui"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(user_install.join("sing-box/sing-box").is_file());
    assert!(
        !std::fs::symlink_metadata(user_install.join("sing-box/sing-box"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!user_install.join("mihomo/mihomo").exists());
    let user_cli_link = home.join(".local/bin/clashtui");
    assert_eq!(
        std::fs::read_link(&user_cli_link).unwrap(),
        user_install.join("bin/clashtui")
    );
    assert!(init_stderr.contains("export PATH=\"$HOME/.local/bin:$PATH\""));

    // 3. Customize user configs, built-in script, and service unit
    let config_yaml = cfg_dir.join("config.yaml");
    let scripts_json = cfg_dir.join("scripts.json");
    let override_json = cfg_dir.join("sing-box/core_override_config.json");
    let runtime_json = user_install.join("sing-box/config/config.json");
    let copy_sh = cfg_dir.join("scripts/clipboard/copy.sh");
    let unit_file = xdg_cfg.join("systemd/user/clashtui_singbox.service");

    let custom_cfg = "# custom config referencing /custom/bin/sing-box\ntimeout: 15\n";
    let custom_scripts = "{\"custom_scripts\": true}\n";
    let custom_override = "{\"custom_override\": true}\n";
    let custom_runtime = "{\"active_profile\": \"my-sub\"}\n";
    std::fs::write(&config_yaml, custom_cfg).unwrap();
    std::fs::write(&scripts_json, custom_scripts).unwrap();
    std::fs::write(&override_json, custom_override).unwrap();
    std::fs::write(&runtime_json, custom_runtime).unwrap();
    std::fs::write(&copy_sh, "#!/bin/sh\n# local copy tweak\n").unwrap();
    std::fs::write(&unit_file, "[Unit]\n# local unit tweak\n").unwrap();

    // 4. Upgrade without --is-user or --core: auto-detects user scope & sing-box, keeps user configs
    let _ = std::fs::remove_file(&curl_log);
    let upg = run_installer(
        &[
            "--upgrade",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            contrib_arg,
            "--no-prompt",
        ],
        "v2",
    );
    let upg_stderr = String::from_utf8_lossy(&upg.captured.stderr);
    assert_eq!(upg.status.code(), Some(0), "upgrade stderr: {upg_stderr}");
    assert!(upg_stderr.contains("Detected existing user installation"));
    assert!(upg_stderr.contains("Detected installed core: sing-box"));
    assert!(upg_stderr.contains("pass --is-user --reset-config to rewrite paths"));

    let downloads = std::fs::read_to_string(&curl_log).unwrap();
    assert!(downloads.contains("clashtui-"));
    assert!(downloads.contains("sing-box-"));
    assert!(!downloads.contains("mihomo"));
    assert!(!downloads.contains("geoip.metadb"));

    assert!(
        std::fs::read_to_string(user_install.join("bin/clashtui"))
            .unwrap()
            .contains("clashtui-v2")
    );
    assert!(
        std::fs::read_to_string(user_install.join("sing-box/sing-box"))
            .unwrap()
            .contains("sing-box-v2")
    );
    // Binaries and service units must not leave .bak.N clutter
    assert!(!user_install.join("bin/clashtui.bak.1").exists());
    assert!(!user_install.join("sing-box/sing-box.bak.1").exists());
    assert!(
        !xdg_cfg
            .join("systemd/user/clashtui_singbox.service.bak.1")
            .exists()
    );
    assert!(
        !std::fs::read_to_string(&unit_file)
            .unwrap()
            .contains("# local unit tweak")
    );

    // Built-in script is synced and its local tweak is backed up
    assert!(cfg_dir.join("scripts/clipboard/copy.sh.bak.1").is_file());
    assert!(
        !std::fs::read_to_string(&copy_sh)
            .unwrap()
            .contains("# local copy tweak")
    );

    // All 4 user config files remain untouched without .bak.1
    assert_eq!(std::fs::read_to_string(&config_yaml).unwrap(), custom_cfg);
    assert_eq!(
        std::fs::read_to_string(&scripts_json).unwrap(),
        custom_scripts
    );
    assert_eq!(
        std::fs::read_to_string(&override_json).unwrap(),
        custom_override
    );
    assert_eq!(
        std::fs::read_to_string(&runtime_json).unwrap(),
        custom_runtime
    );
    assert!(!cfg_dir.join("config.yaml.bak.1").exists());
    assert!(!cfg_dir.join("scripts.json.bak.1").exists());
    assert!(
        !cfg_dir
            .join("sing-box/core_override_config.json.bak.1")
            .exists()
    );
    assert!(
        !user_install
            .join("sing-box/config/config.json.bak.1")
            .exists()
    );

    // 5. Upgrade with --no-core-upgrade keeps sing-box at v2 while updating clashtui to v3,
    //    and leaves a pre-existing non-managed ~/.local/bin/clashtui untouched.
    std::fs::remove_file(&user_cli_link).unwrap();
    std::fs::write(&user_cli_link, "foreign-clashtui").unwrap();
    let upg_nocore = run_installer(
        &[
            "--upgrade",
            "--no-core-upgrade",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            contrib_arg,
            "--no-prompt",
        ],
        "v3",
    );
    assert_eq!(
        upg_nocore.status.code(),
        Some(0),
        "upg_nocore stderr: {}",
        String::from_utf8_lossy(&upg_nocore.captured.stderr)
    );
    assert!(
        std::fs::read_to_string(user_install.join("bin/clashtui"))
            .unwrap()
            .contains("clashtui-v3")
    );
    assert!(
        std::fs::read_to_string(user_install.join("sing-box/sing-box"))
            .unwrap()
            .contains("sing-box-v2")
    );
    assert_eq!(
        std::fs::read_to_string(&user_cli_link).unwrap(),
        "foreign-clashtui"
    );

    // 6. --reset-config backs up customized configs to .bak.1, recreates missing ~/.local/bin/clashtui,
    //    and restores defaults without re-downloading binaries.
    std::fs::remove_file(&user_cli_link).unwrap();
    let _ = std::fs::remove_file(&curl_log);
    let reset = run_installer(
        &[
            "--reset-config",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            contrib_arg,
            "--no-prompt",
        ],
        "v4",
    );
    assert_eq!(
        reset.status.code(),
        Some(0),
        "reset stderr: {}",
        String::from_utf8_lossy(&reset.captured.stderr)
    );
    assert!(!curl_log.exists());
    assert_eq!(
        std::fs::read_to_string(cfg_dir.join("config.yaml.bak.1")).unwrap(),
        custom_cfg
    );
    assert_eq!(
        std::fs::read_to_string(cfg_dir.join("scripts.json.bak.1")).unwrap(),
        custom_scripts
    );
    assert_eq!(
        std::fs::read_to_string(cfg_dir.join("sing-box/core_override_config.json.bak.1")).unwrap(),
        custom_override
    );
    assert_eq!(
        std::fs::read_to_string(user_install.join("sing-box/config/config.json.bak.1")).unwrap(),
        custom_runtime
    );
    assert!(
        std::fs::read_to_string(&config_yaml)
            .unwrap()
            .contains(&user_install.display().to_string())
    );
    assert_ne!(
        std::fs::read_to_string(&scripts_json).unwrap(),
        custom_scripts
    );
    assert_eq!(
        std::fs::read_link(&user_cli_link).unwrap(),
        user_install.join("bin/clashtui")
    );

    // 7. --uninstall without --is-user auto-detects user installation, removes owned link, and preserves configs/backups
    let uninst = run_installer(
        &[
            "--uninstall",
            "--service-controller",
            "systemd",
            "--no-prompt",
        ],
        "v4",
    );
    assert_eq!(
        uninst.status.code(),
        Some(0),
        "uninst stderr: {}",
        String::from_utf8_lossy(&uninst.captured.stderr)
    );
    assert!(!user_install.join("bin/clashtui").exists());
    assert!(std::fs::symlink_metadata(&user_cli_link).is_err());
    assert!(!user_install.join("sing-box/sing-box").exists());
    assert!(!unit_file.exists());
    assert!(config_yaml.is_file());
    assert!(cfg_dir.join("config.yaml.bak.1").is_file());
    assert!(runtime_json.is_file());

    // 8. Non-root Debian-style PATH (without /usr/sbin or /sbin) still resolves shadow-utils and BusyBox tools
    let isolated_bin = h.dir.join("isolated-bin");
    let debian_sbin = h.dir.join("debian-sbin");
    let alpine_sbin = h.dir.join("alpine-sbin");
    let acct_log = h.dir.join("acct.log");
    std::fs::create_dir_all(&isolated_bin).unwrap();
    std::fs::create_dir_all(&debian_sbin).unwrap();
    std::fs::create_dir_all(&alpine_sbin).unwrap();

    std::os::unix::fs::symlink(h.dir.join("stubs/sudo"), isolated_bin.join("sudo")).unwrap();
    let write_stub = |path: PathBuf, body: &str| {
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    write_stub(
        isolated_bin.join("id"),
        r#"#!/bin/sh
if [ "${1:-}" = -u ]; then
    printf '1000\n'
elif [ "${1:-}" = -un ]; then
    printf 'johan\n'
elif [ "${1:-}" = -Gn ]; then
    printf '%s\n' "${MOCK_USER_GROUPS:-johan sudo}"
elif [ "${MOCK_ACCOUNT_EXISTS:-0}" = 1 ]; then
    exit 0
else
    exit 1
fi
"#,
    );
    write_stub(isolated_bin.join("getent"), "#!/bin/sh\nexit 1\n");
    for tool in ["groupadd", "useradd", "usermod"] {
        write_stub(
            debian_sbin.join(tool),
            &format!("#!/bin/sh\nprintf '{tool} %s\\n' \"$*\" >> \"$MOCK_ACCT_LOG\"\n"),
        );
    }
    for tool in ["addgroup", "adduser"] {
        write_stub(
            alpine_sbin.join(tool),
            &format!("#!/bin/sh\nprintf '{tool} %s\\n' \"$*\" >> \"$MOCK_ACCT_LOG\"\n"),
        );
    }

    for (sbin_dir, acct_exists, groups, expected) in [
        (
            &debian_sbin,
            "0",
            "johan sudo",
            Some(
                "groupadd --system mihomo\nuseradd --system --no-create-home --gid mihomo --shell /bin/false mihomo\nusermod -a -G mihomo johan\n",
            ),
        ),
        (
            &alpine_sbin,
            "0",
            "johan wheel",
            Some(
                "addgroup -S mihomo\nadduser -S -H -D -G mihomo -s /sbin/nologin mihomo\naddgroup johan mihomo\n",
            ),
        ),
        (&debian_sbin, "1", "johan sudo mihomo", None),
    ] {
        let _ = std::fs::remove_file(&acct_log);
        let res = crate::command::run(
            CommandSpec {
                program: "bash".into(),
                args: vec![
                    "-c".into(),
                    format!(
                        "set -eEuo pipefail\nsource \"{}\"\nPATH=\"$MOCK_ISOLATED_BIN\"\ncreate_system_account mihomo\n",
                        installer.display()
                    )
                    .into(),
                ],
                cwd: Some(h.dir.to_path_buf()),
                envs: vec![
                    ("PATH".into(), h.path_env.clone().into()),
                    (
                        "MOCK_ISOLATED_BIN".into(),
                        isolated_bin.as_os_str().to_os_string(),
                    ),
                    (
                        "CLASHTUI_SBIN_PATH".into(),
                        sbin_dir.as_os_str().to_os_string(),
                    ),
                    ("MOCK_ACCOUNT_EXISTS".into(), acct_exists.into()),
                    ("MOCK_USER_GROUPS".into(), groups.into()),
                    ("USER".into(), "johan".into()),
                    ("SUDO_USER".into(), "".into()),
                    ("MOCK_SUDO_MODE".into(), "ok".into()),
                    ("MOCK_ACCT_LOG".into(), acct_log.as_os_str().to_os_string()),
                ],
                stdin: Input::Closed,
                output: capture_mode(),
                timeout: Some(Duration::from_secs(5)),
                keep_children_on_success: false,
            },
            &h.cancel,
        )
        .unwrap();
        assert_eq!(
            res.status.code(),
            Some(0),
            "sbin test stderr: {}",
            String::from_utf8_lossy(&res.captured.stderr)
        );
        match expected {
            Some(expected_log) => {
                assert_eq!(std::fs::read_to_string(&acct_log).unwrap(), expected_log)
            }
            None => assert!(
                !acct_log.exists(),
                "should skip usermod/addgroup when user is already in group"
            ),
        }
    }
}
