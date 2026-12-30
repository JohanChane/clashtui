use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
    time::Duration,
};

use super::support::{TempDir, run_command};

fn powershell_program() -> PathBuf {
    if let Some(sys_root) = std::env::var_os("SystemRoot") {
        let win_ps = PathBuf::from(sys_root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if win_ps.is_file() {
            return win_ps;
        }
    }
    PathBuf::from("powershell.exe")
}

fn combined_output(res: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&res.stdout),
        String::from_utf8_lossy(&res.stderr)
    )
}

struct PsInstallerHarness {
    dir: TempDir,
    installer: PathBuf,
    harness: PathBuf,
    contrib: PathBuf,
    default_install: PathBuf,
    cfg_dir: PathBuf,
    event_log: PathBuf,
    state_file: PathBuf,
    ps: PathBuf,
}

impl PsInstallerHarness {
    fn new(prefix: &str) -> Self {
        let dir = TempDir::new(prefix);
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let installer = manifest_dir.join("installs").join("install.ps1");
        let harness = manifest_dir
            .join("tests")
            .join("installer")
            .join("windows_harness.ps1");
        let contrib = manifest_dir.join("contrib");
        let default_install = dir.join("LocalAppData").join("ClashTui");
        let cfg_dir = dir.join("AppData").join("clashtui");
        let event_log = dir.join("events.log");
        let state_file = dir.join("svc_state.txt");

        Self {
            dir,
            installer,
            harness,
            contrib,
            default_install,
            cfg_dir,
            event_log,
            state_file,
            ps: powershell_program(),
        }
    }

    fn contrib_arg(&self) -> &str {
        self.contrib.to_str().unwrap()
    }

    fn clear_events(&self) {
        let _ = std::fs::remove_file(&self.event_log);
    }

    fn read_events(&self) -> Vec<String> {
        std::fs::read_to_string(&self.event_log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn set_service_state(&self, state: &str) {
        std::fs::write(&self.state_file, state).unwrap();
    }

    fn service_state(&self) -> String {
        std::fs::read_to_string(&self.state_file).unwrap()
    }

    fn run(&self, args: &[&str], extra_envs: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(&self.ps);
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&self.harness)
        .arg("-InstallerPath")
        .arg(&self.installer)
        .current_dir(self.dir.to_path_buf());

        cmd.env_clear();
        for (k, v) in std::env::vars_os() {
            if k.eq_ignore_ascii_case("PSModulePath")
                || extra_envs.iter().any(|(ek, _)| k.eq_ignore_ascii_case(ek))
            {
                continue;
            }
            cmd.env(k, v);
        }
        // Strip PSModulePath so Windows PowerShell 5.1 never loads PowerShell 7 modules
        // (as on GitHub Actions windows-latest) and install.ps1 stays module-independent.
        cmd.env("PSModulePath", "")
            .env("MOCK_FORWARD_ARGS", args.join("\n"))
            .env("MOCK_DEFAULT_INSTALL_DIR", &self.default_install)
            .env("MOCK_CONFIG_DIR", &self.cfg_dir)
            .env("MOCK_EVENT_LOG", &self.event_log)
            .env("MOCK_STATE_FILE", &self.state_file);
        for (k, v) in extra_envs {
            cmd.env(k, v);
        }

        run_command(&mut cmd, Duration::from_secs(20))
    }

    fn assert_ok(&self, args: &[&str], extra_envs: &[(&str, &str)]) -> String {
        let res = self.run(args, extra_envs);
        let out = combined_output(&res);
        assert_eq!(res.status.code(), Some(0), "args={args:?} output={out}");
        out
    }

    fn assert_err(&self, args: &[&str], extra_envs: &[(&str, &str)], expected_substr: &str) {
        let res = self.run(args, extra_envs);
        let out = combined_output(&res);
        assert_ne!(
            res.status.code(),
            Some(0),
            "expected failure for args={args:?}, got success: {out}"
        );
        assert!(
            out.contains(expected_substr),
            "args={args:?} expected {expected_substr:?} in {out:?}"
        );
    }
}

#[test]
fn windows_installer_validates_flags_preserves_configs_and_resets_with_backups() {
    let h = PsInstallerHarness::new("clashtui-ps-configs");

    let help_out = h.assert_ok(&["--help"], &[]);
    assert!(help_out.contains("Usage:"));

    for (args, expected) in [
        (
            &["-NoCoreUpgrade", "-y"][..],
            "-NoCoreUpgrade requires -Upgrade",
        ),
        (
            &["-u", "-ResetConfig", "-y"][..],
            "Cannot combine -ResetConfig with -Uninstall",
        ),
        (
            &["-Prerelease", "-Version", "v1.0.0", "-y"][..],
            "Cannot combine -Prerelease with -Version",
        ),
        (&["--bogus"][..], "Unknown option: --bogus"),
    ] {
        h.assert_err(args, &[("MOCK_DL_VER", "v1")], expected);
    }

    // 1. Initial sing-box install via -y alias prints PATH hint when bin/ is absent from PATH
    let init_out = h.assert_ok(
        &["-Core", "sing-box", "-ContribDir", h.contrib_arg(), "-y"],
        &[("MOCK_DL_VER", "v1")],
    );
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("bin/clashtui.exe")).unwrap(),
        "clashtui-v1"
    );
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("sing-box/sing-box.exe")).unwrap(),
        "sing-box-v1"
    );
    assert!(!h.default_install.join("mihomo/mihomo.exe").exists());
    assert!(init_out.contains("Add '"));

    // 2. Customize all 4 config files + copy.ps1; -Upgrade -y auto-narrows to sing-box, preserves configs,
    //    and suppresses PATH hint when bin/ is already present in PATH.
    let config_yaml = h.cfg_dir.join("config.yaml");
    let scripts_json = h.cfg_dir.join("scripts.json");
    let override_json = h.cfg_dir.join("sing-box/core_override_config.json");
    let runtime_json = h.default_install.join("sing-box/config/config.json");
    let copy_ps1 = h.cfg_dir.join("scripts/clipboard/copy.ps1");

    let custom_cfg = std::fs::read_to_string(&config_yaml).unwrap() + "# user-comment\n";
    let custom_scripts = "{\"custom\": true}\n";
    let custom_override = "{\"custom_override\": true}\n";
    let custom_runtime = "{\"active_profile\": \"sub\"}\n";
    std::fs::write(&config_yaml, &custom_cfg).unwrap();
    std::fs::write(&scripts_json, custom_scripts).unwrap();
    std::fs::write(&override_json, custom_override).unwrap();
    std::fs::write(&runtime_json, custom_runtime).unwrap();
    std::fs::write(&copy_ps1, "# custom copy tweak\n").unwrap();

    let path_with_bin = format!(
        "{};{}",
        h.default_install.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    h.clear_events();
    let upg_out = h.assert_ok(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-y"],
        &[("MOCK_DL_VER", "v2"), ("Path", &path_with_bin)],
    );
    assert!(upg_out.contains("Detected installed core: sing-box"));
    assert!(!upg_out.contains("to user PATH"));
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("sing-box/sing-box.exe")).unwrap(),
        "sing-box-v2"
    );
    let events = h.read_events().join("\n");
    assert!(!events.contains("mihomo"));
    assert!(h.cfg_dir.join("scripts/clipboard/copy.ps1.bak.1").is_file());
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

    // 3. Active installation in another directory pointed to by config.yaml blocks both -Upgrade and -ResetConfig
    let other_active = h.dir.join("OtherActiveInstall");
    std::fs::create_dir_all(other_active.join("bin")).unwrap();
    std::fs::write(other_active.join("bin/clashtui.exe"), "other-bin").unwrap();
    let conflict_cfg = format!(
        "sing-box:\n  core:\n    config_dir: '{}'\n    bin_path: '{}'\n    config_path: '{}'\n  core_service:\n    service_name: clashtui_singbox\ntimeout: 9\n",
        other_active.join("sing-box/config").display(),
        other_active.join("sing-box/sing-box.exe").display(),
        other_active.join("sing-box/config/config.json").display(),
    );
    std::fs::write(&config_yaml, &conflict_cfg).unwrap();
    h.assert_err(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-y"],
        &[("MOCK_DL_VER", "v3")],
        "Pass -InstallDir <PATH> explicitly",
    );
    h.assert_err(
        &["-ResetConfig", "-ContribDir", h.contrib_arg(), "-y"],
        &[("MOCK_DL_VER", "v3")],
        "Pass -InstallDir <PATH> explicitly",
    );

    // 4. Once the conflicting directory has no installation (stale/broken config.yaml),
    //    -Upgrade still blocks, while -ResetConfig rejects directory collisions on target files
    //    and otherwise backs up all 4 configs and rewrites defaults without prompts or downloads.
    std::fs::remove_dir_all(&other_active).unwrap();
    h.assert_err(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-y"],
        &[("MOCK_DL_VER", "v3")],
        "Pass -InstallDir <PATH> explicitly",
    );

    std::fs::remove_file(&scripts_json).unwrap();
    std::fs::create_dir(&scripts_json).unwrap();
    h.assert_err(
        &["-ResetConfig", "-ContribDir", h.contrib_arg()],
        &[("MOCK_DL_VER", "v3")],
        "Refusing to replace directory",
    );
    std::fs::remove_dir(&scripts_json).unwrap();
    std::fs::write(&scripts_json, custom_scripts).unwrap();

    h.clear_events();
    h.assert_ok(
        &["-ResetConfig", "-ContribDir", h.contrib_arg()],
        &[("MOCK_DL_VER", "v3")],
    );
    assert!(
        !h.event_log.exists(),
        "-ResetConfig must not download binaries"
    );
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("sing-box/sing-box.exe")).unwrap(),
        "sing-box-v2"
    );
    assert_eq!(
        std::fs::read_to_string(h.cfg_dir.join("config.yaml.bak.1")).unwrap(),
        conflict_cfg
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
        std::fs::read_to_string(h.default_install.join("sing-box/config/config.json.bak.1"))
            .unwrap(),
        custom_runtime
    );
    let rewritten_cfg = std::fs::read_to_string(&config_yaml).unwrap();
    assert!(
        rewritten_cfg.contains(r"LocalAppData\ClashTui\sing-box\sing-box.exe")
            && !rewritten_cfg.contains("OtherActiveInstall"),
        "unexpected rewritten config.yaml: {rewritten_cfg}"
    );
}

#[test]
fn windows_installer_keeps_running_core_service_online_during_upgrade_downloads() {
    let h = PsInstallerHarness::new("clashtui-ps-service");

    h.assert_ok(
        &[
            "-Core",
            "mihomo",
            "-ContribDir",
            h.contrib_arg(),
            "-NoPrompt",
        ],
        &[("MOCK_DL_VER", "v1")],
    );
    h.set_service_state("Running");

    // 1. Phase 1 download failure never stops the running proxy service
    h.clear_events();
    h.assert_err(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-NoPrompt"],
        &[
            ("MOCK_DL_VER", "v2"),
            ("MOCK_REQUIRE_PROXY", "1"),
            ("MOCK_FAIL_DOWNLOAD", "1"),
        ],
        "Simulated network failure",
    );
    assert!(!h.read_events().iter().any(|e| e.starts_with("svc:stop")));
    assert_eq!(h.service_state(), "Running");
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v1"
    );

    // 2. Preflight rejects -NoPrompt without service start/stop rights or when clashtui.exe is locked
    h.clear_events();
    h.assert_err(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-NoPrompt"],
        &[("MOCK_DL_VER", "v2"), ("MOCK_SVC_ACCESS", "denied")],
        "requires Administrator privileges to restart",
    );
    assert!(!h.event_log.exists());

    let clashtui_exe = h.default_install.join("bin/clashtui.exe");
    h.assert_err(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-NoPrompt"],
        &[
            ("MOCK_DL_VER", "v2"),
            ("MOCK_EXTRA_LOCK_PATH", clashtui_exe.to_str().unwrap()),
        ],
        "close running clashtui.exe and retry",
    );
    assert!(!h.event_log.exists());
    assert_eq!(h.service_state(), "Running");

    // 3. Full upgrade completes all downloads while service is Running, then stops, replaces, and restarts
    h.clear_events();
    h.assert_ok(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-NoPrompt"],
        &[("MOCK_DL_VER", "v2"), ("MOCK_REQUIRE_PROXY", "1")],
    );
    assert_eq!(h.service_state(), "Running");
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("bin/clashtui.exe")).unwrap(),
        "clashtui-v2"
    );
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v2"
    );
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("mihomo/config/geoip.metadb")).unwrap(),
        "rules-v2"
    );

    let events = h.read_events();
    let stop_idx = events
        .iter()
        .position(|e| e == "svc:stop:clashtui_mihomo")
        .expect("expected svc:stop:clashtui_mihomo");
    let start_idx = events
        .iter()
        .position(|e| e == "svc:start:clashtui_mihomo")
        .expect("expected svc:start:clashtui_mihomo");
    assert!(stop_idx < start_idx, "stop must precede start: {events:?}");
    let download_indices: Vec<usize> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e.starts_with("download:").then_some(i))
        .collect();
    assert_eq!(download_indices.len(), 4, "events={events:?}");
    for idx in download_indices {
        assert!(
            idx < stop_idx,
            "downloads must finish before stop: {events:?}"
        );
        assert!(events[idx].ends_with("|svc=Running"));
    }

    // 4. Idempotent upgrade and UI-only upgrade (-NoCoreUpgrade -RulesDat no) skip service bounce
    h.clear_events();
    h.assert_ok(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-NoPrompt"],
        &[("MOCK_DL_VER", "v2"), ("MOCK_REQUIRE_PROXY", "1")],
    );
    assert!(!h.read_events().iter().any(|e| e.starts_with("svc:stop")));

    h.clear_events();
    h.assert_ok(
        &[
            "-Upgrade",
            "-NoCoreUpgrade",
            "-RulesDat",
            "no",
            "-ContribDir",
            h.contrib_arg(),
            "-NoPrompt",
        ],
        &[("MOCK_DL_VER", "v3"), ("MOCK_REQUIRE_PROXY", "1")],
    );
    assert_eq!(
        std::fs::read_to_string(&clashtui_exe).unwrap(),
        "clashtui-v3"
    );
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v2"
    );
    assert!(!h.read_events().iter().any(|e| e.starts_with("svc:stop")));

    // 5. -Upgrade -NoCoreUpgrade (default -RulesDat yes) bounces service to unlock geoip.metadb
    h.clear_events();
    h.assert_ok(
        &[
            "-Upgrade",
            "-NoCoreUpgrade",
            "-ContribDir",
            h.contrib_arg(),
            "-NoPrompt",
        ],
        &[
            ("MOCK_DL_VER", "v4"),
            ("MOCK_RULES_VER", "v4"),
            ("MOCK_REQUIRE_PROXY", "1"),
        ],
    );
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v2"
    );
    assert_eq!(
        std::fs::read_to_string(h.default_install.join("mihomo/config/geoip.metadb")).unwrap(),
        "rules-v4"
    );
    let rules_events = h.read_events();
    assert!(rules_events.contains(&"svc:stop:clashtui_mihomo".to_owned()));
    assert!(rules_events.contains(&"svc:start:clashtui_mihomo".to_owned()));

    // 6. Extra standalone lock after service stop restarts service in finally
    h.clear_events();
    let mihomo_exe = h.default_install.join("mihomo/mihomo.exe");
    let extra_holder = std::fs::OpenOptions::new()
        .read(true)
        .open(&mihomo_exe)
        .unwrap();
    h.assert_err(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-NoPrompt"],
        &[
            ("MOCK_DL_VER", "v5"),
            ("MOCK_REQUIRE_PROXY", "1"),
            ("MOCK_FAST_LOCK_TIMEOUT", "1"),
        ],
        "still in use after stopping service clashtui_mihomo",
    );
    drop(extra_holder);
    let recovery = h.read_events();
    assert!(recovery.contains(&"svc:stop:clashtui_mihomo".to_owned()));
    assert!(recovery.contains(&"svc:start:clashtui_mihomo".to_owned()));
    assert_eq!(h.service_state(), "Running");

    // 7. Stopped service stays Stopped across upgrade, and standalone core lock fails fast in preflight
    h.set_service_state("Stopped");
    let standalone_holder = std::fs::OpenOptions::new()
        .read(true)
        .open(&mihomo_exe)
        .unwrap();
    h.clear_events();
    h.assert_err(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-NoPrompt"],
        &[("MOCK_DL_VER", "v5")],
        "close running mihomo.exe and retry",
    );
    drop(standalone_holder);
    assert!(!h.event_log.exists());

    h.assert_ok(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-NoPrompt"],
        &[("MOCK_DL_VER", "v5")],
    );
    assert_eq!(h.service_state(), "Stopped");
    assert_eq!(std::fs::read_to_string(&mihomo_exe).unwrap(), "mihomo-v5");
}

#[test]
fn windows_installer_uninstalls_single_or_all_cores_and_preserves_configs() {
    let h = PsInstallerHarness::new("clashtui-ps-uninstall");

    h.assert_ok(
        &["-ContribDir", h.contrib_arg(), "-y"],
        &[("MOCK_DL_VER", "v1")],
    );
    assert!(h.default_install.join("bin/clashtui.exe").is_file());
    assert!(h.default_install.join("mihomo/mihomo.exe").is_file());
    assert!(h.default_install.join("sing-box/sing-box.exe").is_file());

    // Partial uninstall removes mihomo.exe while keeping sing-box.exe and clashtui.exe
    h.assert_ok(&["-u", "-Core", "mihomo", "-y"], &[]);
    assert!(!h.default_install.join("mihomo/mihomo.exe").exists());
    assert!(h.default_install.join("sing-box/sing-box.exe").is_file());
    assert!(h.default_install.join("bin/clashtui.exe").is_file());

    // Remaining core auto-detected on -u -y; removes sing-box.exe and clashtui.exe, preserves configs
    let uninst_out = h.assert_ok(&["-u", "-y"], &[]);
    assert!(uninst_out.contains("Detected installed core: sing-box"));
    assert!(!h.default_install.join("sing-box/sing-box.exe").exists());
    assert!(!h.default_install.join("bin/clashtui.exe").exists());
    assert!(h.cfg_dir.join("config.yaml").is_file());
    assert!(
        h.default_install
            .join("sing-box/config/config.json")
            .is_file()
    );
}

#[test]
fn windows_installer_stages_under_install_dir_skips_current_cores_and_rolls_back_displaced_exe() {
    let h = PsInstallerHarness::new("clashtui-ps-staging-ver");

    // 1. Install real PE mock cores at v0.9.0 and verify all downloads stage inside <InstallDir>\.staging
    h.clear_events();
    h.assert_ok(
        &["-ContribDir", h.contrib_arg(), "-NoPrompt"],
        &[
            ("MOCK_REAL_CORE_EXE", "1"),
            ("MOCK_RELEASE_TAG", "v0.9.0"),
            ("MOCK_DL_VER", "v0.9.0"),
            ("MOCK_LOG_DEST", "1"),
        ],
    );
    let expected_staging_prefix = format!("{}\\", h.default_install.join(".staging").display());
    let dest_events: Vec<String> = h
        .read_events()
        .into_iter()
        .filter_map(|e| e.strip_prefix("dest:").map(str::to_owned))
        .collect();
    assert!(!dest_events.is_empty(), "expected download dest events");
    for dst in &dest_events {
        assert!(
            dst.starts_with(&expected_staging_prefix),
            "expected download inside {expected_staging_prefix:?}, got {dst:?}"
        );
    }
    assert!(!h.default_install.join(".staging").exists());
    assert!(!h.default_install.join(".staging.lock").exists());

    // 2. Concurrent staging lock blocks overlapping installer runs
    std::fs::create_dir_all(&h.default_install).unwrap();
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        let _exclusive_lock = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .share_mode(0)
            .open(h.default_install.join(".staging.lock"))
            .unwrap();
        h.assert_err(
            &["-Upgrade", "-ContribDir", h.contrib_arg(), "-NoPrompt"],
            &[("MOCK_RELEASE_TAG", "v1.0.0"), ("MOCK_DL_VER", "v1.0.0")],
            "Another ClashTui install or upgrade is currently running",
        );
    }
    let _ = std::fs::remove_file(h.default_install.join(".staging.lock"));

    // 3. With service Running at v0.9.0, pre-stop rename-aside rolls back mihomo.exe.old -> mihomo.exe if stop fails
    h.set_service_state("Running");
    h.clear_events();
    h.assert_err(
        &[
            "-Upgrade",
            "-RulesDat",
            "no",
            "-ContribDir",
            h.contrib_arg(),
            "-NoPrompt",
        ],
        &[
            ("MOCK_REAL_CORE_EXE", "1"),
            ("MOCK_RELEASE_TAG", "v1.0.0"),
            ("MOCK_DL_VER", "v1.0.0"),
            ("MOCK_LOG_DISPLACED", "1"),
            ("MOCK_FAIL_STOP", "1"),
        ],
        "Simulated service stop failure",
    );
    assert!(
        h.read_events()
            .contains(&"displaced_before_stop:True".to_owned()),
        "running mihomo.exe should be displaced to .old before stopping service"
    );
    assert!(!h.default_install.join("mihomo/mihomo.exe.old").exists());
    let rolled_back_out = Command::new(h.default_install.join("mihomo/mihomo.exe"))
        .arg("-v")
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&rolled_back_out.stdout).contains("v0.9.0"),
        "expected mihomo.exe rolled back to v0.9.0, got {:?}",
        String::from_utf8_lossy(&rolled_back_out.stdout)
    );

    // 4. Upgrade v0.9.0 -> v1.0.0 succeeds via pre-stop rename-aside, bounces service, and cleans up .old
    h.clear_events();
    h.assert_ok(
        &[
            "-Upgrade",
            "-RulesDat",
            "no",
            "-ContribDir",
            h.contrib_arg(),
            "-NoPrompt",
        ],
        &[
            ("MOCK_REAL_CORE_EXE", "1"),
            ("MOCK_RELEASE_TAG", "v1.0.0"),
            ("MOCK_DL_VER", "v1.0.0"),
            ("MOCK_LOG_DISPLACED", "1"),
            ("MOCK_REQUIRE_PROXY", "1"),
        ],
    );
    let upg_events = h.read_events();
    assert!(upg_events.contains(&"displaced_before_stop:True".to_owned()));
    assert!(upg_events.contains(&"svc:stop:clashtui_mihomo".to_owned()));
    assert!(upg_events.contains(&"svc:start:clashtui_mihomo".to_owned()));
    assert!(!h.default_install.join("mihomo/mihomo.exe.old").exists());
    assert!(!h.default_install.join("sing-box/sing-box.exe.old").exists());
    assert!(!h.default_install.join(".staging").exists());
    assert!(!h.default_install.join(".staging.lock").exists());

    // 5. Re-running -Upgrade when mihomo (-v) and sing-box (version) already match v1.0.0
    //    skips core downloads/extractions completely, does not bounce the running service,
    //    and avoids duplicate Keep binary logs.
    h.clear_events();
    let skip_out = h.assert_ok(
        &[
            "-Upgrade",
            "-RulesDat",
            "no",
            "-ContribDir",
            h.contrib_arg(),
            "-NoPrompt",
        ],
        &[
            ("MOCK_REAL_CORE_EXE", "1"),
            ("MOCK_RELEASE_TAG", "v1.0.0"),
            ("MOCK_DL_VER", "v1.0.0"),
            ("MOCK_REQUIRE_PROXY", "1"),
        ],
    );
    assert!(skip_out.contains("Core mihomo is already up to date (v1.0.0)"));
    assert!(skip_out.contains("Core sing-box is already up to date (v1.0.0)"));
    assert!(
        !skip_out.contains("Keep binary:"),
        "expected no duplicate Keep binary log: {skip_out}"
    );
    let skip_events = h.read_events();
    assert!(
        !skip_events.iter().any(|e| e.contains("mihomo-windows-")),
        "mihomo zip should not be downloaded when version matches: {skip_events:?}"
    );
    assert!(
        !skip_events.iter().any(|e| e.contains("sing-box-")),
        "sing-box zip should not be downloaded when version matches: {skip_events:?}"
    );
    assert!(
        !skip_events.iter().any(|e| e.starts_with("svc:")),
        "running service should not restart when cores are already up to date: {skip_events:?}"
    );
}
