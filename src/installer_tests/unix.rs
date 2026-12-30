use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

use crate::{
    command::{CommandSpec, Input, ProcessOutput, ProcessOutputMode},
    test_support::TempDir,
};

fn write_executable(path: impl AsRef<Path>, body: &str) {
    let path = path.as_ref();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn capture_mode() -> ProcessOutputMode {
    ProcessOutputMode::Capture {
        stdout_limit: 64 * 1024,
        stderr_limit: 64 * 1024,
        fail_on_stdout_overflow: false,
    }
}

struct UnixInstallerHarness {
    dir: TempDir,
    cancel: AtomicBool,
    contrib: PathBuf,
    home: PathBuf,
    xdg_cfg: PathBuf,
    cfg_dir: PathBuf,
    user_install: PathBuf,
    sys_install: PathBuf,
    sys_service_dir: PathBuf,
    sys_bin_dir: PathBuf,
    curl_log: PathBuf,
    wrapper: PathBuf,
    stubs: PathBuf,
    path_env: String,
    path_with_prebins: String,
}

impl UnixInstallerHarness {
    fn new(prefix: &str) -> Self {
        let dir = TempDir::new(prefix);
        let stubs = dir.join("stubs");
        std::fs::create_dir_all(&stubs).unwrap();

        write_executable(
            stubs.join("id"),
            "#!/bin/sh\nif [ \"${1:-}\" = -u ]; then printf '1000\\n'; else exec /usr/bin/id \"$@\"; fi\n",
        );
        write_executable(
            stubs.join("sudo"),
            r#"#!/bin/sh
if [ "${1:-}" != "-n" ] || [ "${2:-}" != "--" ]; then
    printf 'unexpected sudo args: %s\n' "$*" >&2
    exit 99
fi
shift 2
exec "$@"
"#,
        );
        write_executable(
            stubs.join("systemctl"),
            r#"#!/bin/sh
for arg do
    if [ "$arg" = show ]; then
        printf 'LoadState=loaded\nActiveState=active\n'
        exit 0
    fi
done
exit 0
"#,
        );
        write_executable(
            stubs.join("uname"),
            "#!/bin/sh\nif [ \"${1:-}\" = \"-m\" ]; then printf 'x86_64\\n'; else printf 'Linux\\n'; fi\n",
        );
        write_executable(
            stubs.join("curl"),
            r#"#!/bin/sh
set -eu
out=""
url=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        -o|--output) out="$2"; shift 2 ;;
        -H|--connect-timeout|--retry) shift 2 ;;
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
"#,
        );

        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let installer = manifest_dir.join("installs/install");
        let contrib = manifest_dir.join("contrib");

        let home = dir.join("home");
        let xdg_cfg = home.join(".config");
        let cfg_dir = xdg_cfg.join("clashtui");
        let user_install = home.join(".local/clashtui");
        let sys_install = dir.join("mock-opt-clashtui");
        let sys_service_dir = dir.join("mock-systemd-system");
        let sys_bin_dir = dir.join("mock-usr-local-bin");
        let preinstalled_bins = dir.join("prebins");
        let curl_log = dir.join("curl.log");

        for p in [&preinstalled_bins, &xdg_cfg, &sys_service_dir, &sys_bin_dir] {
            std::fs::create_dir_all(p).unwrap();
        }
        for (name, ver) in [("clashtui", "v1"), ("sing-box", "v1"), ("mihomo", "v1")] {
            write_executable(
                preinstalled_bins.join(name),
                &format!("#!/bin/sh\nprintf '{name}-{ver}\\n'\n"),
            );
        }

        let wrapper = dir.join("run_installer.sh");
        write_executable(
            &wrapper,
            &format!(
                r#"#!/usr/bin/env bash
source "{}"
installation_dir() {{
  case "$1:$2" in
    user:*) printf '%s/.local/clashtui' "$HOME" ;;
    *) printf '%s' "$MOCK_SYS_DIR" ;;
  esac
}}
service_dir() {{
  case "$1:$2" in
    user:systemd) printf '%s/systemd/user' "${{XDG_CONFIG_HOME:-$HOME/.config}}" ;;
    system:systemd) printf '%s' "$MOCK_SYS_SERVICE_DIR" ;;
    *) die "unexpected service_dir $1:$2" ;;
  esac
}}
cli_link_path() {{
  case "$1" in
    user) printf '%s/.local/bin/clashtui' "$HOME" ;;
    system) printf '%s/clashtui' "$MOCK_SYS_BIN_DIR" ;;
  esac
}}
create_system_account() {{ :; }}
fix_config_permissions() {{ :; }}
need_group_relogin() {{ return 1; }}
orig_remove_service=$(declare -f remove_service)
eval "real_${{orig_remove_service}}"
remove_service() {{
  if [ "$3" = system ]; then
    rm -f -- "$4/$(service_filename "$1" "$2")"
  else
    real_remove_service "$@"
  fi
}}
main "$@"
"#,
                installer.display()
            ),
        );

        let path_env = format!(
            "{}:{}",
            stubs.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let path_with_prebins = format!("{}:{path_env}", preinstalled_bins.display());

        Self {
            dir,
            cancel: AtomicBool::new(false),
            contrib,
            home,
            xdg_cfg,
            cfg_dir,
            user_install,
            sys_install,
            sys_service_dir,
            sys_bin_dir,
            curl_log,
            wrapper,
            stubs,
            path_env,
            path_with_prebins,
        }
    }

    fn contrib_arg(&self) -> &str {
        self.contrib.to_str().unwrap()
    }

    fn user_cli_link(&self) -> PathBuf {
        self.home.join(".local/bin/clashtui")
    }

    fn sys_cli_link(&self) -> PathBuf {
        self.sys_bin_dir.join("clashtui")
    }

    fn clear_curl_log(&self) {
        let _ = std::fs::remove_file(&self.curl_log);
    }

    fn run(&self, args: &[&str], dl_ver: &str) -> ProcessOutput {
        let mut cmd_args = vec![self.wrapper.as_os_str().to_os_string()];
        cmd_args.extend(args.iter().map(OsString::from));
        crate::command::run(
            CommandSpec {
                program: "bash".into(),
                args: cmd_args,
                cwd: Some(self.dir.to_path_buf()),
                envs: vec![
                    ("PATH".into(), self.path_with_prebins.clone().into()),
                    ("HOME".into(), self.home.as_os_str().to_os_string()),
                    (
                        "XDG_CONFIG_HOME".into(),
                        self.xdg_cfg.as_os_str().to_os_string(),
                    ),
                    (
                        "MOCK_SYS_DIR".into(),
                        self.sys_install.as_os_str().to_os_string(),
                    ),
                    (
                        "MOCK_SYS_SERVICE_DIR".into(),
                        self.sys_service_dir.as_os_str().to_os_string(),
                    ),
                    (
                        "MOCK_SYS_BIN_DIR".into(),
                        self.sys_bin_dir.as_os_str().to_os_string(),
                    ),
                    (
                        "MOCK_CURL_LOG".into(),
                        self.curl_log.as_os_str().to_os_string(),
                    ),
                    ("MOCK_DL_VER".into(), dl_ver.into()),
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

    fn assert_ok(&self, args: &[&str], dl_ver: &str) -> String {
        let out = self.run(args, dl_ver);
        let stderr = String::from_utf8_lossy(&out.captured.stderr).into_owned();
        assert_eq!(out.status.code(), Some(0), "args={args:?} stderr={stderr}");
        stderr
    }

    fn assert_err(&self, args: &[&str], expected_stderr: &str) {
        let out = self.run(args, "v2");
        let stderr = String::from_utf8_lossy(&out.captured.stderr);
        assert_ne!(
            out.status.code(),
            Some(0),
            "expected failure for {args:?}, got success"
        );
        assert!(
            stderr.contains(expected_stderr),
            "args={args:?} expected {expected_stderr:?} in {stderr:?}"
        );
    }
}

#[test]
fn unix_installer_rejects_invalid_and_conflicting_options() {
    let h = UnixInstallerHarness::new("installer-flags");

    for (args, expected) in [
        (
            &["--no-core-upgrade", "--no-prompt"][..],
            "--no-core-upgrade requires --upgrade",
        ),
        (
            &["--uninstall", "--reset-config", "--no-prompt"][..],
            "Cannot combine --reset-config with --uninstall",
        ),
        (
            &["--prerelease", "--version", "v1.0.0", "--no-prompt"][..],
            "Cannot combine --prerelease with --version",
        ),
        (
            &["--core", "clash", "--no-prompt"][..],
            "Invalid --core: use all, mihomo, sing-box",
        ),
        (
            &["--repo", "invalid_repo", "--no-prompt"][..],
            "Invalid --repo: expected OWNER/REPO",
        ),
        (&["--bogus"][..], "Unknown option: --bogus"),
    ] {
        h.assert_err(args, expected);
    }
}

#[test]
fn unix_installer_copies_binaries_manages_cli_links_and_preserves_configs_on_upgrade() {
    let h = UnixInstallerHarness::new("installer-upgrade");

    // 1. Initial user install with sing-box copies PATH binaries and creates ~/.local/bin/clashtui symlink
    let init_stderr = h.assert_ok(
        &[
            "--is-user",
            "--core",
            "sing-box",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v2",
    );
    for rel in ["bin/clashtui", "sing-box/sing-box"] {
        let bin = h.user_install.join(rel);
        assert!(bin.is_file());
        assert!(
            !std::fs::symlink_metadata(&bin)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
    assert!(!h.user_install.join("mihomo/mihomo").exists());
    assert_eq!(
        std::fs::read_link(h.user_cli_link()).unwrap(),
        h.user_install.join("bin/clashtui")
    );
    assert!(init_stderr.contains("export PATH=\"$HOME/.local/bin:$PATH\""));

    // 2. Customize all 4 user config files, built-in script, and systemd unit
    let config_yaml = h.cfg_dir.join("config.yaml");
    let scripts_json = h.cfg_dir.join("scripts.json");
    let override_json = h.cfg_dir.join("sing-box/core_override_config.json");
    let runtime_json = h.user_install.join("sing-box/config/config.json");
    let copy_sh = h.cfg_dir.join("scripts/clipboard/copy.sh");
    let unit_file = h.xdg_cfg.join("systemd/user/clashtui_singbox.service");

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

    // 3. Upgrade without --is-user or --core auto-detects user install & sing-box, preserving configs
    h.clear_curl_log();
    let upg_stderr = h.assert_ok(
        &[
            "--upgrade",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v2",
    );
    assert!(upg_stderr.contains("Detected existing user installation"));
    assert!(upg_stderr.contains("Detected installed core: sing-box"));
    assert!(upg_stderr.contains("pass --is-user --reset-config to rewrite paths"));

    let downloads = std::fs::read_to_string(&h.curl_log).unwrap();
    assert!(downloads.contains("clashtui-"));
    assert!(downloads.contains("sing-box-"));
    assert!(!downloads.contains("mihomo"));
    assert!(!downloads.contains("geoip.metadb"));

    assert!(
        std::fs::read_to_string(h.user_install.join("bin/clashtui"))
            .unwrap()
            .contains("clashtui-v2")
    );
    assert!(
        std::fs::read_to_string(h.user_install.join("sing-box/sing-box"))
            .unwrap()
            .contains("sing-box-v2")
    );
    assert!(!h.user_install.join("bin/clashtui.bak.1").exists());
    assert!(!h.user_install.join("sing-box/sing-box.bak.1").exists());
    assert!(
        !h.xdg_cfg
            .join("systemd/user/clashtui_singbox.service.bak.1")
            .exists()
    );
    assert!(
        !std::fs::read_to_string(&unit_file)
            .unwrap()
            .contains("# local unit tweak")
    );

    assert!(h.cfg_dir.join("scripts/clipboard/copy.sh.bak.1").is_file());
    assert!(
        !std::fs::read_to_string(&copy_sh)
            .unwrap()
            .contains("# local copy tweak")
    );

    for (path, expected, bak) in [
        (
            &config_yaml,
            custom_cfg,
            h.cfg_dir.join("config.yaml.bak.1"),
        ),
        (
            &scripts_json,
            custom_scripts,
            h.cfg_dir.join("scripts.json.bak.1"),
        ),
        (
            &override_json,
            custom_override,
            h.cfg_dir.join("sing-box/core_override_config.json.bak.1"),
        ),
        (
            &runtime_json,
            custom_runtime,
            h.user_install.join("sing-box/config/config.json.bak.1"),
        ),
    ] {
        assert_eq!(std::fs::read_to_string(path).unwrap(), expected);
        assert!(!bak.exists());
    }

    // 4. --upgrade --no-core-upgrade updates clashtui alone and leaves foreign CLI binary untouched
    let user_cli_link = h.user_cli_link();
    std::fs::remove_file(&user_cli_link).unwrap();
    std::fs::write(&user_cli_link, "foreign-clashtui").unwrap();
    h.assert_ok(
        &[
            "--upgrade",
            "--no-core-upgrade",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v3",
    );
    assert!(
        std::fs::read_to_string(h.user_install.join("bin/clashtui"))
            .unwrap()
            .contains("clashtui-v3")
    );
    assert!(
        std::fs::read_to_string(h.user_install.join("sing-box/sing-box"))
            .unwrap()
            .contains("sing-box-v2")
    );
    assert_eq!(
        std::fs::read_to_string(&user_cli_link).unwrap(),
        "foreign-clashtui"
    );
}

#[test]
fn unix_installer_reset_config_backs_up_and_restores_defaults_without_redownloading() {
    let h = UnixInstallerHarness::new("installer-reset");

    h.assert_ok(
        &[
            "--is-user",
            "--core",
            "sing-box",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v2",
    );

    let config_yaml = h.cfg_dir.join("config.yaml");
    let scripts_json = h.cfg_dir.join("scripts.json");
    let override_json = h.cfg_dir.join("sing-box/core_override_config.json");
    let runtime_json = h.user_install.join("sing-box/config/config.json");
    let seeded_tpl = h.cfg_dir.join("sing-box/templates/tun_common_tpl.json");
    let user_profile = h.cfg_dir.join("sing-box/profiles/sub.json");

    let custom_cfg = "# broken config\ntimeout: 99\n";
    let custom_scripts = "{\"broken\": true}\n";
    let custom_override = "{\"override\": 1}\n";
    let custom_runtime = "{\"runtime\": 1}\n";
    std::fs::write(&config_yaml, custom_cfg).unwrap();
    std::fs::write(&scripts_json, custom_scripts).unwrap();
    std::fs::write(&override_json, custom_override).unwrap();
    std::fs::write(&runtime_json, custom_runtime).unwrap();
    std::fs::write(&seeded_tpl, "{\"my_template\": true}\n").unwrap();
    std::fs::write(&user_profile, "{\"my_profile\": true}\n").unwrap();
    std::fs::remove_file(h.user_cli_link()).unwrap();

    // Standalone --reset-config performs zero downloads, backs up all 4 configs, and preserves templates/profiles
    h.clear_curl_log();
    h.assert_ok(
        &[
            "--reset-config",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v4",
    );
    assert!(!h.curl_log.exists());
    assert_eq!(
        std::fs::read_to_string(h.cfg_dir.join("config.yaml.bak.1")).unwrap(),
        custom_cfg
    );
    assert_eq!(
        std::fs::read_to_string(h.cfg_dir.join("scripts.json.bak.1")).unwrap(),
        custom_scripts
    );
    assert_eq!(
        std::fs::read_to_string(h.cfg_dir.join("sing-box/core_override_config.json.bak.1"))
            .unwrap(),
        custom_override
    );
    assert_eq!(
        std::fs::read_to_string(h.user_install.join("sing-box/config/config.json.bak.1")).unwrap(),
        custom_runtime
    );
    assert!(
        std::fs::read_to_string(&config_yaml)
            .unwrap()
            .contains(&h.user_install.display().to_string())
    );
    assert_ne!(
        std::fs::read_to_string(&scripts_json).unwrap(),
        custom_scripts
    );
    assert_eq!(
        std::fs::read_to_string(&seeded_tpl).unwrap(),
        "{\"my_template\": true}\n"
    );
    assert_eq!(
        std::fs::read_to_string(&user_profile).unwrap(),
        "{\"my_profile\": true}\n"
    );
    assert_eq!(
        std::fs::read_link(h.user_cli_link()).unwrap(),
        h.user_install.join("bin/clashtui")
    );
}

#[test]
fn unix_installer_handles_dual_scope_detection_and_partial_or_full_uninstall() {
    let h = UnixInstallerHarness::new("installer-uninstall");

    // Install both system (all cores) and user (sing-box) trees
    h.assert_ok(
        &[
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v2",
    );
    h.assert_ok(
        &[
            "--is-user",
            "--core",
            "sing-box",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v2",
    );

    // When both scopes exist, --no-prompt warns and defaults to system
    let dual_stderr = h.assert_ok(
        &[
            "--upgrade",
            "--no-core-upgrade",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v3",
    );
    assert!(dual_stderr.contains("Both system"));
    assert!(
        std::fs::read_to_string(h.sys_install.join("bin/clashtui"))
            .unwrap()
            .contains("clashtui-v3")
    );
    assert!(
        std::fs::read_to_string(h.user_install.join("bin/clashtui"))
            .unwrap()
            .contains("clashtui-v1")
    );

    // Partial system uninstall (-u --core mihomo) keeps sing-box and clashtui
    h.assert_ok(
        &[
            "-u",
            "--core",
            "mihomo",
            "--service-controller",
            "systemd",
            "-y",
        ],
        "v3",
    );
    assert!(!h.sys_install.join("mihomo/mihomo").exists());
    assert!(h.sys_install.join("sing-box/sing-box").is_file());
    assert!(h.sys_install.join("bin/clashtui").is_file());
    assert!(h.sys_cli_link().is_symlink());

    // Remaining system core auto-detected on -u -y; removes binaries, unit, and owned link, keeps configs
    h.assert_ok(&["-u", "--service-controller", "systemd", "-y"], "v3");
    assert!(!h.sys_install.join("sing-box/sing-box").exists());
    assert!(!h.sys_install.join("bin/clashtui").exists());
    assert!(std::fs::symlink_metadata(h.sys_cli_link()).is_err());
    assert!(!h.sys_service_dir.join("clashtui_singbox.service").exists());
    assert!(h.sys_install.join("sing-box/config/config.json").is_file());

    // Now only user installation remains; -u -y auto-detects user scope and cleans up user binaries/link
    h.assert_ok(&["-u", "--service-controller", "systemd", "-y"], "v3");
    assert!(!h.user_install.join("bin/clashtui").exists());
    assert!(!h.user_install.join("sing-box/sing-box").exists());
    assert!(std::fs::symlink_metadata(h.user_cli_link()).is_err());
    assert!(h.cfg_dir.join("config.yaml").is_file());
}

#[test]
fn unix_installer_resolves_sbin_account_tools_and_group_relogin() {
    let h = UnixInstallerHarness::new("installer-sbin");
    let installer = Path::new(env!("CARGO_MANIFEST_DIR")).join("installs/install");

    let isolated_bin = h.dir.join("isolated-bin");
    let debian_sbin = h.dir.join("debian-sbin");
    let alpine_sbin = h.dir.join("alpine-sbin");
    let acct_log = h.dir.join("acct.log");
    for dir in [&isolated_bin, &debian_sbin, &alpine_sbin] {
        std::fs::create_dir_all(dir).unwrap();
    }

    std::os::unix::fs::symlink(h.stubs.join("sudo"), isolated_bin.join("sudo")).unwrap();
    write_executable(
        isolated_bin.join("id"),
        r#"#!/bin/sh
if [ "${1:-}" = -u ]; then
    printf '%s\n' "${MOCK_EUID:-1000}"
elif [ "${1:-}" = -un ]; then
    printf 'johan\n'
elif [ "${1:-}" = -Gn ]; then
    if [ "$#" -ge 2 ]; then
        printf '%s\n' "${MOCK_USER_GROUPS:-johan sudo}"
    else
        printf '%s\n' "${MOCK_PROC_GROUPS:-johan sudo}"
    fi
elif [ "${MOCK_ACCOUNT_EXISTS:-0}" = 1 ]; then
    exit 0
else
    exit 1
fi
"#,
    );
    write_executable(isolated_bin.join("getent"), "#!/bin/sh\nexit 1\n");
    for tool in ["groupadd", "useradd", "usermod"] {
        write_executable(
            debian_sbin.join(tool),
            &format!("#!/bin/sh\nprintf '{tool} %s\\n' \"$*\" >> \"$MOCK_ACCT_LOG\"\n"),
        );
    }
    for tool in ["addgroup", "adduser"] {
        write_executable(
            alpine_sbin.join(tool),
            &format!("#!/bin/sh\nprintf '{tool} %s\\n' \"$*\" >> \"$MOCK_ACCT_LOG\"\n"),
        );
    }

    let run_acct_snippet = |snippet: &str, envs: &[(&str, &str)]| -> ProcessOutput {
        let mut full_envs = vec![
            ("PATH".into(), h.path_env.clone().into()),
            (
                "MOCK_ISOLATED_BIN".into(),
                isolated_bin.as_os_str().to_os_string(),
            ),
            ("USER".into(), "johan".into()),
            ("SUDO_USER".into(), "".into()),
            ("MOCK_ACCT_LOG".into(), acct_log.as_os_str().to_os_string()),
        ];
        for (k, v) in envs {
            full_envs.push(((*k).into(), (*v).into()));
        }
        crate::command::run(
            CommandSpec {
                program: "bash".into(),
                args: vec![
                    "-c".into(),
                    format!(
                        "set -eEuo pipefail\nsource \"{}\"\nPATH=\"$MOCK_ISOLATED_BIN\"\n{snippet}\n",
                        installer.display()
                    )
                    .into(),
                ],
                cwd: Some(h.dir.to_path_buf()),
                envs: full_envs,
                stdin: Input::Closed,
                output: capture_mode(),
                timeout: Some(Duration::from_secs(15)),
                keep_children_on_success: false,
            },
            &h.cancel,
        )
        .unwrap()
    };

    for (sbin_dir, acct_exists, groups, expected) in [
        (
            debian_sbin.to_str().unwrap(),
            "0",
            "johan sudo",
            Some(
                "groupadd --system mihomo\nuseradd --system --no-create-home --gid mihomo --shell /bin/false mihomo\nusermod -a -G mihomo johan\n",
            ),
        ),
        (
            alpine_sbin.to_str().unwrap(),
            "0",
            "johan wheel",
            Some(
                "addgroup -S mihomo\nadduser -S -H -D -G mihomo -s /sbin/nologin mihomo\naddgroup johan mihomo\n",
            ),
        ),
        (
            debian_sbin.to_str().unwrap(),
            "1",
            "johan sudo mihomo",
            None,
        ),
    ] {
        let _ = std::fs::remove_file(&acct_log);
        let res = run_acct_snippet(
            "create_system_account mihomo",
            &[
                ("CLASHTUI_SBIN_PATH", sbin_dir),
                ("MOCK_ACCOUNT_EXISTS", acct_exists),
                ("MOCK_USER_GROUPS", groups),
            ],
        );
        assert_eq!(
            res.status.code(),
            Some(0),
            "sbin stderr: {}",
            String::from_utf8_lossy(&res.captured.stderr)
        );
        match expected {
            Some(expected_log) => {
                assert_eq!(std::fs::read_to_string(&acct_log).unwrap(), expected_log);
            }
            None => assert!(!acct_log.exists()),
        }
    }

    // need_group_relogin checks live process groups for non-root and group_added for sudo/root
    let relogin = run_acct_snippet(
        r#"
need_group_relogin mihomo false && printf 'nonroot_missing=yes\n'
MOCK_PROC_GROUPS='johan sudo mihomo' need_group_relogin mihomo false || printf 'nonroot_present=no\n'
MOCK_EUID=0 SUDO_USER=johan need_group_relogin mihomo true && printf 'root_added=yes\n'
MOCK_EUID=0 SUDO_USER=johan need_group_relogin mihomo false || printf 'root_existing=no\n'
"#,
        &[("MOCK_PROC_GROUPS", "johan sudo")],
    );
    assert_eq!(relogin.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&relogin.captured.stdout),
        "nonroot_missing=yes\nnonroot_present=no\nroot_added=yes\nroot_existing=no\n"
    );
}
