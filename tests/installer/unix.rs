use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::Duration,
};

use super::support::{TempDir, run_command};

fn write_executable(path: impl AsRef<Path>, body: &str) {
    let path = path.as_ref();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct UnixInstallerHarness {
    dir: TempDir,
    installer: PathBuf,
    harness: PathBuf,
    contrib: PathBuf,
    home: PathBuf,
    xdg_cfg: PathBuf,
    cfg_dir: PathBuf,
    user_install: PathBuf,
    sys_install: PathBuf,
    sys_service_dir: PathBuf,
    sys_bin_dir: PathBuf,
    curl_log: PathBuf,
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
            "#!/bin/sh\nif [ \"${1:-}\" = -u ]; then printf '%s\\n' \"${MOCK_EUID:-1000}\"; else exec /usr/bin/id \"$@\"; fi\n",
        );
        write_executable(
            stubs.join("sudo"),
            r#"#!/bin/sh
if [ "${1:-}" != "-n" ] || [ "${2:-}" != "--" ]; then
    printf 'unexpected sudo args: %s\n' "$*" >&2
    exit 99
fi
shift 2
umask 077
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
            stubs.join("rc-service"),
            r#"#!/bin/sh
if [ "${1:-}" = "--help" ]; then
    printf 'Usage: rc-service [--user]\n'
    exit 0
fi
is_user=false
if [ "${1:-}" = "--user" ]; then
    is_user=true
    shift
fi
if [ "${1:-}" = "--exists" ]; then
    if [ "$is_user" = true ]; then
        [ -f "${XDG_CONFIG_HOME:-$HOME/.config}/rc/init.d/${2:-}" ] && exit 0
        exit 1
    fi
    exit 0
fi
if [ "$is_user" = true ] && [ ! -f "${XDG_RUNTIME_DIR:-}/openrc/softlevel" ]; then
    printf ' * You are attempting to run an openrc service on a system which openrc did not boot.\n' >&2
    exit 1
fi
if [ "${2:-}" = status ]; then
    printf ' * status: stopped\n'
    exit 3
fi
exit 0
"#,
        );
        write_executable(
            stubs.join("rc-update"),
            r#"#!/bin/sh
is_user=false
if [ "${1:-}" = "--user" ]; then
    is_user=true
    shift
fi
if [ "$is_user" = true ] && [ ! -d "${XDG_CONFIG_HOME:-$HOME/.config}/rc/runlevels/default" ]; then
    printf " * rc-update: \`default' is not a valid runlevel\n" >&2
    exit 1
fi
exit 0
"#,
        );
        write_executable(
            stubs.join("uname"),
            r#"#!/bin/sh
if [ "${1:-}" = "-m" ]; then
    printf '%s\n' "${MOCK_UNAME_M:-x86_64}"
else
    printf '%s\n' "${MOCK_UNAME_S:-Linux}"
fi
"#,
        );
        write_executable(
            stubs.join("ldd"),
            "#!/bin/sh\nprintf '%s\\n' \"${MOCK_LDD_OUT:-ldd (GNU libc) 2.41}\"\n",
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
    *contrib.tar.gz)
        tar -czf "$out" -C "$MOCK_REPO_ROOT" contrib
        ;;
    *)
        printf 'mock-data-%s\n' "$ver" > "$out"
        ;;
esac
"#,
        );

        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let installer = manifest_dir.join("installs/install");
        let harness = manifest_dir.join("tests/installer/unix_harness.sh");
        let contrib = manifest_dir.join("contrib");

        let home = dir.join("home");
        let xdg_cfg = home.join(".config");
        let cfg_dir = xdg_cfg.join("clashtui");
        let user_install = home.join(".local/clashtui");
        let sys_install = dir.join("mock-opt/clashtui");
        let sys_service_dir = dir.join("mock-systemd/system");
        let sys_bin_dir = dir.join("mock-usr-local/bin");
        let preinstalled_bins = dir.join("prebins");
        let curl_log = dir.join("curl.log");

        for p in [&preinstalled_bins, &xdg_cfg] {
            std::fs::create_dir_all(p).unwrap();
        }
        for (name, ver) in [("clashtui", "v1"), ("sing-box", "v1"), ("mihomo", "v1")] {
            write_executable(
                preinstalled_bins.join(name),
                &format!("#!/bin/sh\nprintf '{name}-{ver}\\n'\n"),
            );
        }

        let path_env = format!(
            "{}:{}",
            stubs.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let path_with_prebins = format!("{}:{path_env}", preinstalled_bins.display());

        Self {
            dir,
            installer,
            harness,
            contrib,
            home,
            xdg_cfg,
            cfg_dir,
            user_install,
            sys_install,
            sys_service_dir,
            sys_bin_dir,
            curl_log,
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

    fn run_with_envs(&self, args: &[&str], dl_ver: &str, extra_envs: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new("bash");
        cmd.arg(&self.harness)
            .arg(&self.installer)
            .args(args)
            .current_dir(self.dir.to_path_buf())
            .env("PATH", &self.path_with_prebins)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.xdg_cfg)
            .env("MOCK_SYS_DIR", &self.sys_install)
            .env("MOCK_SYS_SERVICE_DIR", &self.sys_service_dir)
            .env("MOCK_SYS_BIN_DIR", &self.sys_bin_dir)
            .env("MOCK_CURL_LOG", &self.curl_log)
            .env("MOCK_REPO_ROOT", env!("CARGO_MANIFEST_DIR"))
            .env("MOCK_DL_VER", dl_ver)
            .env("SUDO_USER", "");
        for (k, v) in extra_envs {
            cmd.env(k, v);
        }
        run_command(&mut cmd, Duration::from_secs(15))
    }

    fn run(&self, args: &[&str], dl_ver: &str) -> Output {
        self.run_with_envs(args, dl_ver, &[])
    }

    fn assert_ok(&self, args: &[&str], dl_ver: &str) -> String {
        let out = self.run(args, dl_ver);
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(0), "args={args:?} stderr={stderr}");
        stderr
    }

    fn assert_err(&self, args: &[&str], expected_stderr: &str) {
        let out = self.run(args, "v2");
        let stderr = String::from_utf8_lossy(&out.stderr);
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
            &["--uninstall", "--clashtui-bin", "/bin/sh", "--no-prompt"][..],
            "Cannot combine --clashtui-bin with --uninstall",
        ),
        (
            &[
                "--clashtui-bin",
                "/nonexistent/clashtui-bin",
                "--service-controller",
                "systemd",
                "--no-prompt",
            ][..],
            "Invalid --clashtui-bin",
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

    // Running directly under `sudo` from a non-root account is rejected before polluting ~$SUDO_USER/.config
    let sudo_direct = h.run_with_envs(
        &["--service-controller", "systemd", "--no-prompt"],
        "v2",
        &[("MOCK_EUID", "0"), ("SUDO_USER", "johan")],
    );
    assert_ne!(sudo_direct.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&sudo_direct.stderr)
            .contains("Do not run with sudo directly; run as johan instead")
    );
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

    // 5. --upgrade skips downloading clashtui (-V, non-dirty) and cores (-v / version) matching release tag v1.0.0
    write_executable(
        h.user_install.join("bin/clashtui"),
        "#!/bin/sh\nif [ \"${1:-}\" = -V ]; then printf 'clashtui 1.0.0 (779029c)\\n'; fi\n",
    );
    write_executable(
        h.user_install.join("sing-box/sing-box"),
        "#!/bin/sh\nif [ \"${1:-}\" = version ]; then printf 'sing-box version 1.0.0\\n'; fi\n",
    );
    h.clear_curl_log();
    let up_to_date_stderr = h.assert_ok(
        &[
            "--upgrade",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v4",
    );
    assert!(up_to_date_stderr.contains("ClashTui is already up to date (v1.0.0)"));
    assert!(up_to_date_stderr.contains("Core sing-box is already up to date (v1.0.0)"));
    assert!(!up_to_date_stderr.contains("Keep binary:"));
    let skip_downloads = std::fs::read_to_string(&h.curl_log).unwrap_or_default();
    assert!(
        !skip_downloads.contains("clashtui-linux-"),
        "clashtui archive should not be downloaded when clean -V matches v1.0.0: {skip_downloads}"
    );
    assert!(
        !skip_downloads.contains("sing-box-1.0.0-"),
        "sing-box archive should not be downloaded when already at v1.0.0: {skip_downloads}"
    );

    // 5b. A dirty clashtui -V build (`(779029c dirty)`) is NOT skipped on --upgrade;
    //     and --clashtui-bin installs a local binary directly without downloading clashtui from GitHub.
    write_executable(
        h.user_install.join("bin/clashtui"),
        "#!/bin/sh\nif [ \"${1:-}\" = -V ]; then printf 'clashtui 1.0.0 (779029c dirty)\\n'; fi\n",
    );
    h.clear_curl_log();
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
        "v4",
    );
    let dirty_downloads = std::fs::read_to_string(&h.curl_log).unwrap();
    assert!(
        dirty_downloads.contains("clashtui-linux-"),
        "dirty clashtui build must be replaced on --upgrade: {dirty_downloads}"
    );

    let local_bin = h.dir.join("local-built-clashtui");
    write_executable(&local_bin, "#!/bin/sh\nprintf 'local-clashtui-custom\\n'\n");
    h.clear_curl_log();
    let local_bin_stderr = h.assert_ok(
        &[
            "--upgrade",
            "--no-core-upgrade",
            "--clashtui-bin",
            local_bin.to_str().unwrap(),
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--no-prompt",
        ],
        "v9",
    );
    assert!(local_bin_stderr.contains("Use local clashtui binary:"));
    assert!(
        !h.curl_log.exists(),
        "--clashtui-bin with --contrib-dir and --no-core-upgrade must perform zero curl calls"
    );
    assert!(
        std::fs::read_to_string(h.user_install.join("bin/clashtui"))
            .unwrap()
            .contains("local-clashtui-custom")
    );

    // 6. Omitting --contrib-dir downloads contrib.tar.gz from the release even when run from installs/install
    h.clear_curl_log();
    let remote_contrib_stderr = h.assert_ok(
        &[
            "--upgrade",
            "--no-core-upgrade",
            "--service-controller",
            "systemd",
            "--no-prompt",
        ],
        "v5",
    );
    assert!(!remote_contrib_stderr.contains("Use local resources:"));
    let remote_downloads = std::fs::read_to_string(&h.curl_log).unwrap();
    assert!(
        remote_downloads.contains("/releases/download/v1.0.0/contrib.tar.gz"),
        "expected release contrib.tar.gz download when --contrib-dir is omitted: {remote_downloads}"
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
    let seeded_tpl = h
        .cfg_dir
        .join("sing-box/templates/v1.12-tun_common_tpl.json");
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

    // Standalone --reset-config (even without --no-prompt) skips templates/rules-dat prompts,
    // performs zero downloads, backs up all 4 configs, and preserves templates/profiles.
    h.clear_curl_log();
    h.assert_ok(
        &[
            "--reset-config",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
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

    // Install both system (all cores, under simulated sudo `umask 077`) and user (sing-box) trees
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
    for sys_dir in [
        h.sys_install.parent().unwrap().to_path_buf(),
        h.sys_install.clone(),
        h.sys_install.join("bin"),
        h.sys_install.join("sing-box"),
        h.sys_install.join("sing-box/config"),
        h.sys_service_dir.parent().unwrap().to_path_buf(),
        h.sys_service_dir.clone(),
        h.sys_bin_dir.parent().unwrap().to_path_buf(),
        h.sys_bin_dir.clone(),
    ] {
        let mode = std::fs::metadata(&sys_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755, "expected 0755 on {}", sys_dir.display());
    }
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

    let run_acct_snippet = |snippet: &str, envs: &[(&str, &str)]| -> Output {
        let mut cmd = Command::new("bash");
        cmd.arg("-c")
            .arg(format!(
                "set -eEuo pipefail\nsource \"{}\"\nPATH=\"$MOCK_ISOLATED_BIN\"\n{snippet}\n",
                h.installer.display()
            ))
            .current_dir(h.dir.to_path_buf())
            .env("PATH", &h.path_env)
            .env("MOCK_ISOLATED_BIN", &isolated_bin)
            .env("USER", "johan")
            .env("SUDO_USER", "")
            .env("MOCK_ACCT_LOG", &acct_log);
        for (k, v) in envs {
            cmd.env(k, v);
        }
        run_command(&mut cmd, Duration::from_secs(15))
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
            String::from_utf8_lossy(&res.stderr)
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
        String::from_utf8_lossy(&relogin.stdout),
        "nonroot_missing=yes\nnonroot_present=no\nroot_added=yes\nroot_existing=no\n"
    );
}

#[test]
fn unix_installer_selects_musl_release_assets_for_clashtui_and_singbox() {
    let h = UnixInstallerHarness::new("installer-musl");

    // 1. Default glibc environment downloads standard Linux archives (--upgrade bypasses host PATH binaries)
    h.clear_curl_log();
    let glibc_out = h.run_with_envs(
        &[
            "--upgrade",
            "--is-user",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--rules-dat",
            "no",
            "--no-prompt",
        ],
        "v2",
        &[("PATH", &h.path_env)],
    );
    assert_eq!(
        glibc_out.status.code(),
        Some(0),
        "glibc install stderr: {}",
        String::from_utf8_lossy(&glibc_out.stderr)
    );
    let glibc_urls = std::fs::read_to_string(&h.curl_log).unwrap();
    assert!(glibc_urls.contains(
        "https://github.com/JohanChane/clashtui/releases/download/v1.0.0/clashtui-linux-amd64-v1.0.0.gz"
    ));
    assert!(glibc_urls.contains(
        "https://github.com/MetaCubeX/mihomo/releases/download/v1.0.0/mihomo-linux-amd64-v1-v1.0.0.gz"
    ));
    assert!(glibc_urls.contains(
        "https://github.com/SagerNet/sing-box/releases/download/v1.0.0/sing-box-1.0.0-linux-amd64.tar.gz"
    ));

    // 2. musl environment selects -musl archives for clashtui and sing-box while keeping static mihomo asset
    h.clear_curl_log();
    let musl_out = h.run_with_envs(
        &[
            "--upgrade",
            "--is-user",
            "--service-controller",
            "systemd",
            "--contrib-dir",
            h.contrib_arg(),
            "--rules-dat",
            "no",
            "--no-prompt",
        ],
        "v3",
        &[
            ("PATH", &h.path_env),
            ("MOCK_LDD_OUT", "musl libc (x86_64)\nVersion 1.2.5"),
        ],
    );
    assert_eq!(
        musl_out.status.code(),
        Some(0),
        "musl upgrade stderr: {}",
        String::from_utf8_lossy(&musl_out.stderr)
    );
    let musl_urls = std::fs::read_to_string(&h.curl_log).unwrap();
    assert!(musl_urls.contains(
        "https://github.com/JohanChane/clashtui/releases/download/v1.0.0/clashtui-linux-amd64-musl-v1.0.0.gz"
    ));
    assert!(musl_urls.contains(
        "https://github.com/MetaCubeX/mihomo/releases/download/v1.0.0/mihomo-linux-amd64-v1-v1.0.0.gz"
    ));
    assert!(musl_urls.contains(
        "https://github.com/SagerNet/sing-box/releases/download/v1.0.0/sing-box-1.0.0-linux-amd64-musl.tar.gz"
    ));

    // 3. Loader-path fallback (when ldd and getconf are absent) and armv6 sing-box fallback (no -musl archive)
    let fake_root = h.dir.join("libc-root");
    std::fs::create_dir_all(fake_root.join("lib")).unwrap();
    let no_ldd_bin = h.dir.join("no-ldd-bin");
    std::fs::create_dir_all(&no_ldd_bin).unwrap();
    std::os::unix::fs::symlink(h.stubs.join("uname"), no_ldd_bin.join("uname")).unwrap();

    let probe = |has_loader: bool| -> Output {
        let loader = fake_root.join("lib/ld-musl-x86_64.so.1");
        if has_loader {
            std::fs::write(&loader, "").unwrap();
        } else {
            let _ = std::fs::remove_file(&loader);
        }
        let mut cmd = Command::new("bash");
        cmd.arg("-c")
            .arg(format!(
                "set -eEuo pipefail\nsource \"{}\"\nPATH=\"{}\"\nif is_linux_musl; then printf musl; else printf glibc; fi\n",
                h.installer.display(),
                no_ldd_bin.display()
            ))
            .env("CLASHTUI_LIBC_ROOT", &fake_root);
        run_command(&mut cmd, Duration::from_secs(10))
    };
    assert_eq!(String::from_utf8_lossy(&probe(false).stdout), "glibc");
    assert_eq!(String::from_utf8_lossy(&probe(true).stdout), "musl");

    h.clear_curl_log();
    let armv6_work = h.dir.join("armv6-work");
    std::fs::create_dir_all(&armv6_work).unwrap();
    let mut armv6_cmd = Command::new("bash");
    armv6_cmd
        .arg("-c")
        .arg(format!(
            "set -eEuo pipefail\nsource \"{}\"\nprepare_binary sing-box \"{}/dest\" JohanChane/clashtui latest \"{}\" true false >/dev/null\n",
            h.installer.display(),
            armv6_work.display(),
            armv6_work.display(),
        ))
        .env("PATH", &h.path_env)
        .env("MOCK_CURL_LOG", &h.curl_log)
        .env("MOCK_DL_VER", "v4")
        .env("MOCK_UNAME_M", "armv6l")
        .env("MOCK_LDD_OUT", "musl libc (armhf)");
    let armv6_out = run_command(&mut armv6_cmd, Duration::from_secs(10));
    assert_eq!(
        armv6_out.status.code(),
        Some(0),
        "armv6 musl prepare_binary stderr: {}",
        String::from_utf8_lossy(&armv6_out.stderr)
    );
    let armv6_urls = std::fs::read_to_string(&h.curl_log).unwrap();
    assert!(armv6_urls.contains(
        "https://github.com/SagerNet/sing-box/releases/download/v1.0.0/sing-box-1.0.0-linux-armv6.tar.gz"
    ));
}

#[test]
fn unix_installer_openrc_scopes_net_dependency_and_requires_running_user_session() {
    let h = UnixInstallerHarness::new("installer-openrc");
    let xdg_rt = h.dir.join("xdg-runtime");
    std::fs::create_dir_all(&xdg_rt).unwrap();

    // 1. System OpenRC install retains pidfile and `need net` dependency.
    let sys_out = h.run(
        &[
            "--service-controller",
            "openrc",
            "--contrib-dir",
            h.contrib_arg(),
            "--rules-dat",
            "no",
            "--no-prompt",
        ],
        "v2",
    );
    assert_eq!(
        sys_out.status.code(),
        Some(0),
        "openrc system stderr: {}",
        String::from_utf8_lossy(&sys_out.stderr)
    );
    for svc in ["clashtui_mihomo", "clashtui_singbox"] {
        let path = h.sys_service_dir.join(svc);
        let body = std::fs::read_to_string(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        assert!(body.contains("pidfile=\"/run/${RC_SVCNAME}.pid\""));
        assert!(body.contains("depend() {\n    need net\n}"));
        if svc == "clashtui_singbox" {
            assert!(body.contains("extra_started_commands=\"reload\""));
        }
    }

    // 2. User OpenRC install rejects unbooted OpenRC user session instead of faking softlevel/runlevels.
    let unbooted_out = h.run_with_envs(
        &[
            "--is-user",
            "--service-controller",
            "openrc",
            "--contrib-dir",
            h.contrib_arg(),
            "--rules-dat",
            "no",
            "--no-prompt",
        ],
        "v2",
        &[("XDG_RUNTIME_DIR", xdg_rt.to_str().unwrap())],
    );
    assert_ne!(unbooted_out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&unbooted_out.stderr)
            .contains("OpenRC user session is not running"),
        "expected unbooted OpenRC user session error, got: {}",
        String::from_utf8_lossy(&unbooted_out.stderr)
    );
    assert!(!xdg_rt.join("openrc/softlevel").exists());
    assert!(!h.xdg_cfg.join("rc/runlevels/default").exists());

    // 3. When the OS has initialized the OpenRC user session, user install omits system-only pidfile/`need net`.
    std::fs::create_dir_all(xdg_rt.join("openrc")).unwrap();
    std::fs::write(xdg_rt.join("openrc/softlevel"), "default\n").unwrap();
    std::fs::create_dir_all(h.xdg_cfg.join("rc/runlevels/default")).unwrap();

    let user_out = h.run_with_envs(
        &[
            "--is-user",
            "--service-controller",
            "openrc",
            "--contrib-dir",
            h.contrib_arg(),
            "--rules-dat",
            "no",
            "--no-prompt",
        ],
        "v2",
        &[("XDG_RUNTIME_DIR", xdg_rt.to_str().unwrap())],
    );
    assert_eq!(
        user_out.status.code(),
        Some(0),
        "openrc user stderr: {}",
        String::from_utf8_lossy(&user_out.stderr)
    );
    for svc in ["clashtui_mihomo", "clashtui_singbox"] {
        let path = h.xdg_cfg.join("rc/init.d").join(svc);
        let body = std::fs::read_to_string(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        assert!(!body.contains("pidfile="), "unexpected pidfile in {body}");
        assert!(
            !body.contains("need net"),
            "unexpected system `need net` dependency in user OpenRC script: {body}"
        );
        if svc == "clashtui_singbox" {
            assert!(body.contains("extra_started_commands=\"reload\""));
        }
    }

    // 4. Uninstall succeeds cleanly even if the OpenRC user session is currently stopped.
    std::fs::remove_dir_all(xdg_rt.join("openrc")).unwrap();
    let uninst_out = h.run_with_envs(
        &["-u", "--is-user", "--service-controller", "openrc", "-y"],
        "v2",
        &[("XDG_RUNTIME_DIR", xdg_rt.to_str().unwrap())],
    );
    assert_eq!(
        uninst_out.status.code(),
        Some(0),
        "openrc user uninstall stderr: {}",
        String::from_utf8_lossy(&uninst_out.stderr)
    );
    assert!(!h.xdg_cfg.join("rc/init.d/clashtui_mihomo").exists());
    assert!(!h.xdg_cfg.join("rc/init.d/clashtui_singbox").exists());
}
