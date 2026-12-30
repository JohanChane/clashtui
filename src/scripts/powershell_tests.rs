use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

use crate::{
    command::{CommandSpec, Input, ProcessOutput, ProcessOutputMode},
    test_support::TempDir,
};

const HARNESS_PS1: &str = r#"
param(
    [string]$InstallerPath
)

$ForwardArgs = if ([string]::IsNullOrEmpty($env:MOCK_FORWARD_ARGS)) { @() } else { @($env:MOCK_FORWARD_ARGS -split "`n") }

$ErrorActionPreference = "Stop"
. $InstallerPath

Add-Type -AssemblyName System.IO.Compression.FileSystem

$script:MockInstallDir = $env:MOCK_DEFAULT_INSTALL_DIR
$script:MockConfigDir = $env:MOCK_CONFIG_DIR
$script:EventLog = $env:MOCK_EVENT_LOG
$script:StateFile = $env:MOCK_STATE_FILE
$script:ServiceLocks = @()

function Write-MockEvent([string]$Entry) {
    [System.IO.File]::AppendAllText($script:EventLog, "$Entry`n", (New-Object System.Text.UTF8Encoding $false))
}

function Open-SimulatedRuntimeLock([string]$Path) {
    # Matches Windows image / Go os.Open lock: readable for hashing, locked against overwrite/delete.
    [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
}

function Set-MockServiceLock([bool]$Locked) {
    foreach ($s in $script:ServiceLocks) {
        try { $s.Dispose() } catch { }
    }
    $script:ServiceLocks = @()
    if ($Locked) {
        foreach ($rel in @("mihomo\mihomo.exe", "mihomo\config\geoip.metadb")) {
            $p = Join-Path $script:MockInstallDir $rel
            if (Test-Path -LiteralPath $p -PathType Leaf) {
                $script:ServiceLocks += (Open-SimulatedRuntimeLock $p)
            }
        }
    }
}

$script:SvcStatus = if (Test-Path -LiteralPath $script:StateFile -PathType Leaf) {
    ([System.IO.File]::ReadAllText($script:StateFile)).Trim()
} else {
    "missing"
}
if ($script:SvcStatus -eq "Running") {
    Set-MockServiceLock $true
}

$extraLockStream = $null
if (-not [string]::IsNullOrWhiteSpace($env:MOCK_EXTRA_LOCK_PATH) -and (Test-Path -LiteralPath $env:MOCK_EXTRA_LOCK_PATH -PathType Leaf)) {
    $extraLockStream = Open-SimulatedRuntimeLock $env:MOCK_EXTRA_LOCK_PATH
}

function Get-DefaultInstallDir { $script:MockInstallDir }
function Get-ConfigDir { $script:MockConfigDir }
function Resolve-BinaryPath([string]$Name) { $null }

function Get-CoreServiceStatus([string]$ServiceName) {
    if ($ServiceName -eq "clashtui_mihomo") { return $script:SvcStatus }
    return "missing"
}

function Test-ServiceStartStopAccess([string]$ServiceName) {
    return ($env:MOCK_SVC_ACCESS -ne "denied")
}

function Wait-FileWritable([string]$FilePath, [string]$ServiceName) {
    $maxAttempts = if ($env:MOCK_FAST_LOCK_TIMEOUT -eq "1") { 2 } else { 50 }
    for ($i = 0; $i -lt $maxAttempts; $i++) {
        if (Test-FileLockFree $FilePath) { return }
        Start-Sleep -Milliseconds 20
    }
    throw "Target file is still in use after stopping service ${ServiceName}: $FilePath (close any standalone running process and retry)."
}

function Invoke-CoreServiceOperation(
    [ValidateSet("start", "stop")][string]$Operation,
    [string]$ServiceName,
    [string]$ServiceScript = "",
    [bool]$NoPrompt = $false
) {
    Write-MockEvent "svc:${Operation}:${ServiceName}"
    if ($ServiceName -ne "clashtui_mihomo") { return }
    if ($Operation -eq "stop") {
        Set-MockServiceLock $false
        $script:SvcStatus = "Stopped"
    } else {
        $script:SvcStatus = "Running"
        Set-MockServiceLock $true
    }
    [System.IO.File]::WriteAllText($script:StateFile, $script:SvcStatus, (New-Object System.Text.UTF8Encoding $false))
}

function Resolve-ReleaseTag([string]$RepoName, [string]$TargetVersion, [bool]$IncludePrerelease, [hashtable]$TagCache) {
    if ($env:MOCK_REQUIRE_PROXY -eq "1" -and $script:SvcStatus -ne "Running") {
        throw "Proxy service clashtui_mihomo is not running during Resolve-ReleaseTag"
    }
    if ($TargetVersion -ne "latest") { return $TargetVersion }
    return "v1.0.0"
}

function New-MockZip([string]$ZipPath, [string]$EntryName, [string]$Payload) {
    if (Test-Path -LiteralPath $ZipPath) { Remove-Item -LiteralPath $ZipPath -Force }
    $tmpDir = Join-Path ([IO.Path]::GetTempPath()) ("mock_zip_" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null
    try {
        [System.IO.File]::WriteAllText((Join-Path $tmpDir $EntryName), $Payload, (New-Object System.Text.UTF8Encoding $false))
        [System.IO.Compression.ZipFile]::CreateFromDirectory($tmpDir, $ZipPath)
    } finally {
        Remove-Item -LiteralPath $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

function Invoke-Download([string]$Uri, [string]$Destination) {
    Write-MockEvent "download:${Uri}|svc=$($script:SvcStatus)"
    if ($env:MOCK_REQUIRE_PROXY -eq "1" -and $script:SvcStatus -ne "Running") {
        throw "Proxy service clashtui_mihomo is not running during download: $Uri"
    }
    if ($env:MOCK_FAIL_DOWNLOAD -eq "1") {
        throw "Simulated network failure for $Uri"
    }
    $ver = if ($env:MOCK_DL_VER) { $env:MOCK_DL_VER } else { "v1" }
    $rulesVer = if ($env:MOCK_RULES_VER) { $env:MOCK_RULES_VER } else { $ver }
    if ($Uri -match "clashtui-windows-.*\.zip$") {
        New-MockZip $Destination "clashtui.exe" "clashtui-$ver"
    } elseif ($Uri -match "mihomo-windows-.*\.zip$") {
        New-MockZip $Destination "mihomo-windows-amd64.exe" "mihomo-$ver"
    } elseif ($Uri -match "sing-box-.*\.zip$") {
        New-MockZip $Destination "sing-box.exe" "sing-box-$ver"
    } else {
        [System.IO.File]::WriteAllText($Destination, "rules-$rulesVer", (New-Object System.Text.UTF8Encoding $false))
    }
}

try {
    $commonParams = [System.Management.Automation.PSCmdlet]::CommonParameters
    $paramMap = @{}
    foreach ($p in (Get-Command Invoke-Installer).Parameters.Values) {
        if ($p.Name -eq "RemainingArgs" -or ($commonParams -contains $p.Name)) { continue }
        $paramMap["-$($p.Name)"] = $p
        foreach ($alias in $p.Aliases) { $paramMap["-$alias"] = $p }
    }
    $splat = @{}
    $remaining = @()
    for ($i = 0; $i -lt $ForwardArgs.Count; $i++) {
        $tok = $ForwardArgs[$i]
        if ($paramMap.ContainsKey($tok)) {
            $meta = $paramMap[$tok]
            if ($meta.ParameterType -eq [switch]) {
                $splat[$meta.Name] = $true
            } else {
                if ($i + 1 -ge $ForwardArgs.Count) { throw "$tok requires a value" }
                $i++
                $splat[$meta.Name] = $ForwardArgs[$i]
            }
        } else {
            $remaining += $tok
        }
    }
    if ($remaining.Count -gt 0) { $splat["RemainingArgs"] = $remaining }
    Invoke-Installer @splat
} catch {
    Write-ErrorLog $_.Exception.Message
    exit 1
} finally {
    if ($null -ne $extraLockStream) {
        try { $extraLockStream.Dispose() } catch { }
    }
    Set-MockServiceLock $false
    [System.IO.File]::WriteAllText($script:StateFile, $script:SvcStatus, (New-Object System.Text.UTF8Encoding $false))
}
"#;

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

fn capture_mode() -> ProcessOutputMode {
    ProcessOutputMode::Capture {
        stdout_limit: 128 * 1024,
        stderr_limit: 128 * 1024,
        fail_on_stdout_overflow: false,
    }
}

fn combined_output(res: &ProcessOutput) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&res.captured.stdout),
        String::from_utf8_lossy(&res.captured.stderr)
    )
}

struct PsInstallerHarness {
    dir: TempDir,
    cancel: AtomicBool,
    installer: PathBuf,
    contrib: PathBuf,
    default_install: PathBuf,
    cfg_dir: PathBuf,
    event_log: PathBuf,
    state_file: PathBuf,
    harness: PathBuf,
    ps: PathBuf,
}

impl PsInstallerHarness {
    fn new(prefix: &str) -> Self {
        let dir = TempDir::new(prefix);
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let installer = manifest_dir.join("installs").join("install.ps1");
        let contrib = manifest_dir.join("contrib");
        let default_install = dir.join("LocalAppData").join("ClashTui");
        let cfg_dir = dir.join("AppData").join("clashtui");
        let event_log = dir.join("events.log");
        let state_file = dir.join("svc_state.txt");
        let harness = dir.join("harness.ps1");
        std::fs::write(&harness, HARNESS_PS1).unwrap();

        Self {
            dir,
            cancel: AtomicBool::new(false),
            installer,
            contrib,
            default_install,
            cfg_dir,
            event_log,
            state_file,
            harness,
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

    fn run(&self, args: &[&str], extra_envs: &[(&str, &str)]) -> ProcessOutput {
        let cmd_args: Vec<OsString> = vec![
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-File".into(),
            self.harness.as_os_str().to_os_string(),
            "-InstallerPath".into(),
            self.installer.as_os_str().to_os_string(),
        ];

        let overridden = |key: &OsString| -> bool {
            key.eq_ignore_ascii_case("PSModulePath")
                || extra_envs.iter().any(|(k, _)| key.eq_ignore_ascii_case(k))
        };
        let mut envs: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(k, _)| !overridden(k))
            .collect();
        envs.extend([
            // Strip PSModulePath so Windows PowerShell 5.1 never loads PowerShell 7 modules
            // (as on GitHub Actions windows-latest) and install.ps1 stays module-independent.
            ("PSModulePath".into(), "".into()),
            ("MOCK_FORWARD_ARGS".into(), args.join("\n").into()),
            (
                "MOCK_DEFAULT_INSTALL_DIR".into(),
                self.default_install.as_os_str().to_os_string(),
            ),
            (
                "MOCK_CONFIG_DIR".into(),
                self.cfg_dir.as_os_str().to_os_string(),
            ),
            (
                "MOCK_EVENT_LOG".into(),
                self.event_log.as_os_str().to_os_string(),
            ),
            (
                "MOCK_STATE_FILE".into(),
                self.state_file.as_os_str().to_os_string(),
            ),
        ]);
        for (k, v) in extra_envs {
            envs.push(((*k).into(), (*v).into()));
        }

        crate::command::run(
            CommandSpec {
                program: self.ps.as_os_str().to_os_string(),
                args: cmd_args,
                cwd: Some(self.dir.to_path_buf()),
                envs,
                stdin: Input::Closed,
                output: capture_mode(),
                timeout: Some(Duration::from_secs(20)),
                keep_children_on_success: false,
            },
            &self.cancel,
        )
        .unwrap()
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
    //    -Upgrade still blocks, while -ResetConfig backs up all 4 configs and rewrites defaults without downloading.
    std::fs::remove_dir_all(&other_active).unwrap();
    h.assert_err(
        &["-Upgrade", "-ContribDir", h.contrib_arg(), "-y"],
        &[("MOCK_DL_VER", "v3")],
        "Pass -InstallDir <PATH> explicitly",
    );

    h.clear_events();
    h.assert_ok(
        &["-ResetConfig", "-ContribDir", h.contrib_arg(), "-y"],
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
    assert!(
        std::fs::read_to_string(&config_yaml)
            .unwrap()
            .contains(&h.default_install.display().to_string())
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
