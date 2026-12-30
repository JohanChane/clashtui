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

#[test]
fn windows_installer_upgrades_with_running_core_service_and_preserves_configs() {
    let dir = TempDir::new("clashtui-ps-installer");
    let cancel = AtomicBool::new(false);
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let installer = manifest_dir.join("installs").join("install.ps1");
    let contrib = manifest_dir.join("contrib");

    let default_install = dir.join("LocalAppData").join("ClashTui");
    let cfg_dir = dir.join("AppData").join("clashtui");
    let event_log = dir.join("events.log");
    let state_file = dir.join("svc_state.txt");
    let harness = dir.join("harness.ps1");

    let harness_body = r#"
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

$opts = [pscustomobject]@{
    Action          = "install"
    InstallDir      = Get-DefaultInstallDir
    InstallDirBound = $false
    ConfigDir       = Get-ConfigDir
    Core            = "all"
    Templates       = "yes"
    RulesDat        = "yes"
    Repo            = "JohanChane/clashtui"
    Version         = "latest"
    Prerelease      = $false
    Upgrade         = $false
    NoCoreUpgrade   = $false
    ResetConfig     = $false
    NoPrompt        = $false
    ContribDir      = ""
    ContribDirBound = $false
    ScriptRoot      = (Split-Path -Parent $InstallerPath)
}
$bound = @{}
$helpFlag = $false
$extra = @()

for ($i = 0; $i -lt $ForwardArgs.Count; $i++) {
    switch ($ForwardArgs[$i]) {
        "-Help" { $helpFlag = $true }
        "-Uninstall" { $opts.Action = "uninstall" }
        "-Upgrade" { $opts.Upgrade = $true }
        "-NoCoreUpgrade" { $opts.NoCoreUpgrade = $true }
        "-ResetConfig" { $opts.ResetConfig = $true }
        "-Prerelease" { $opts.Prerelease = $true }
        "-NoPrompt" { $opts.NoPrompt = $true }
        "-InstallDir" { $i++; $opts.InstallDir = $ForwardArgs[$i]; $opts.InstallDirBound = $true; $bound['InstallDir'] = $opts.InstallDir }
        "-Core" { $i++; $opts.Core = $ForwardArgs[$i].ToLowerInvariant(); $bound['Core'] = $opts.Core }
        "-Templates" { $i++; $opts.Templates = $ForwardArgs[$i].ToLowerInvariant(); $bound['Templates'] = $opts.Templates }
        "-RulesDat" { $i++; $opts.RulesDat = $ForwardArgs[$i].ToLowerInvariant(); $bound['RulesDat'] = $opts.RulesDat }
        "-ContribDir" { $i++; $opts.ContribDir = $ForwardArgs[$i]; $opts.ContribDirBound = $true; $bound['ContribDir'] = $opts.ContribDir }
        default { $extra += $ForwardArgs[$i] }
    }
}

try {
    Main $opts $bound $helpFlag $extra
} finally {
    if ($null -ne $extraLockStream) {
        try { $extraLockStream.Dispose() } catch { }
    }
    Set-MockServiceLock $false
    [System.IO.File]::WriteAllText($script:StateFile, $script:SvcStatus, (New-Object System.Text.UTF8Encoding $false))
}
"#;
    std::fs::write(&harness, harness_body).unwrap();

    let ps = powershell_program();
    let run_ps = |args: &[&str], extra_envs: &[(&str, &str)]| -> ProcessOutput {
        let cmd_args: Vec<OsString> = vec![
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-File".into(),
            harness.as_os_str().to_os_string(),
            "-InstallerPath".into(),
            installer.as_os_str().to_os_string(),
        ];

        let mut envs: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("PSModulePath"))
            .collect();
        envs.extend([
            // Strip PSModulePath so Windows PowerShell 5.1 never loads PowerShell 7 modules
            // (as on GitHub Actions windows-latest) and install.ps1 stays module-independent.
            ("PSModulePath".into(), "".into()),
            ("MOCK_FORWARD_ARGS".into(), args.join("\n").into()),
            (
                "MOCK_DEFAULT_INSTALL_DIR".into(),
                default_install.as_os_str().to_os_string(),
            ),
            ("MOCK_CONFIG_DIR".into(), cfg_dir.as_os_str().to_os_string()),
            (
                "MOCK_EVENT_LOG".into(),
                event_log.as_os_str().to_os_string(),
            ),
            (
                "MOCK_STATE_FILE".into(),
                state_file.as_os_str().to_os_string(),
            ),
        ]);
        for (k, v) in extra_envs {
            envs.push(((*k).into(), (*v).into()));
        }

        crate::command::run(
            CommandSpec {
                program: ps.as_os_str().to_os_string(),
                args: cmd_args,
                cwd: Some(dir.to_path_buf()),
                envs,
                stdin: Input::Closed,
                output: capture_mode(),
                timeout: Some(Duration::from_secs(20)),
                keep_children_on_success: false,
            },
            &cancel,
        )
        .unwrap()
    };

    let combined_out = |res: &ProcessOutput| -> String {
        format!(
            "{}{}",
            String::from_utf8_lossy(&res.captured.stdout),
            String::from_utf8_lossy(&res.captured.stderr)
        )
    };

    let contrib_str = contrib.to_str().unwrap();

    // 1. Initial install (mihomo only)
    let init = run_ps(
        &["-Core", "mihomo", "-ContribDir", contrib_str, "-NoPrompt"],
        &[("MOCK_DL_VER", "v1")],
    );
    assert_eq!(
        init.status.code(),
        Some(0),
        "initial install failed: {}",
        combined_out(&init)
    );
    assert_eq!(
        std::fs::read_to_string(default_install.join("bin/clashtui.exe")).unwrap(),
        "clashtui-v1"
    );
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v1"
    );
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/config/geoip.metadb")).unwrap(),
        "rules-v1"
    );
    assert!(!default_install.join("sing-box/sing-box.exe").exists());

    // Customize user config and built-in script to verify preservation & backup
    let custom_cfg_yaml =
        std::fs::read_to_string(cfg_dir.join("config.yaml")).unwrap() + "# user-comment\n";
    let custom_scripts = "{\"custom\": true}\n";
    std::fs::write(cfg_dir.join("config.yaml"), &custom_cfg_yaml).unwrap();
    std::fs::write(cfg_dir.join("scripts.json"), custom_scripts).unwrap();
    std::fs::write(
        cfg_dir.join("scripts/clipboard/copy.ps1"),
        "# custom copy tweak\n",
    )
    .unwrap();

    // Simulate clashtui_mihomo running as the user's active proxy
    std::fs::write(&state_file, "Running").unwrap();

    // 2. Download failure in Phase 1 must never stop the running core service
    let _ = std::fs::remove_file(&event_log);
    let dl_fail = run_ps(
        &["-Upgrade", "-ContribDir", contrib_str, "-NoPrompt"],
        &[
            ("MOCK_DL_VER", "v2"),
            ("MOCK_REQUIRE_PROXY", "1"),
            ("MOCK_FAIL_DOWNLOAD", "1"),
        ],
    );
    assert_ne!(dl_fail.status.code(), Some(0));
    let fail_events = std::fs::read_to_string(&event_log).unwrap();
    assert!(!fail_events.contains("svc:stop"));
    assert_eq!(std::fs::read_to_string(&state_file).unwrap(), "Running");
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v1"
    );

    // 3. Preflight rejects -NoPrompt when running service lacks start/stop permission
    let _ = std::fs::remove_file(&event_log);
    let denied = run_ps(
        &["-Upgrade", "-ContribDir", contrib_str, "-NoPrompt"],
        &[("MOCK_DL_VER", "v2"), ("MOCK_SVC_ACCESS", "denied")],
    );
    assert_ne!(denied.status.code(), Some(0));
    assert!(
        combined_out(&denied).contains("requires Administrator privileges to restart"),
        "unexpected output: {}",
        combined_out(&denied)
    );
    assert!(
        !event_log.exists(),
        "preflight must fail before downloading"
    );

    // 4. Preflight rejects locked clashtui.exe before downloading while keeping service running
    let clashtui_exe = default_install.join("bin/clashtui.exe");
    let locked_ui = run_ps(
        &["-Upgrade", "-ContribDir", contrib_str, "-NoPrompt"],
        &[
            ("MOCK_DL_VER", "v2"),
            ("MOCK_EXTRA_LOCK_PATH", clashtui_exe.to_str().unwrap()),
        ],
    );
    assert_ne!(locked_ui.status.code(), Some(0));
    assert!(combined_out(&locked_ui).contains("close running clashtui.exe and retry"));
    assert!(!event_log.exists());
    assert_eq!(std::fs::read_to_string(&state_file).unwrap(), "Running");

    // 5. Full upgrade while clashtui_mihomo is Running (and required for downloads!):
    //    downloads all assets while Running, then stops service, replaces locked files, restarts service.
    let _ = std::fs::remove_file(&event_log);
    let upg = run_ps(
        &["-Upgrade", "-ContribDir", contrib_str, "-NoPrompt"],
        &[("MOCK_DL_VER", "v2"), ("MOCK_REQUIRE_PROXY", "1")],
    );
    assert_eq!(
        upg.status.code(),
        Some(0),
        "upgrade with running service failed: {}",
        combined_out(&upg)
    );
    assert_eq!(std::fs::read_to_string(&state_file).unwrap(), "Running");
    assert_eq!(
        std::fs::read_to_string(default_install.join("bin/clashtui.exe")).unwrap(),
        "clashtui-v2"
    );
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v2"
    );
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/config/geoip.metadb")).unwrap(),
        "rules-v2"
    );
    assert_eq!(
        std::fs::read_to_string(cfg_dir.join("config.yaml")).unwrap(),
        custom_cfg_yaml
    );
    assert_eq!(
        std::fs::read_to_string(cfg_dir.join("scripts.json")).unwrap(),
        custom_scripts
    );
    assert!(cfg_dir.join("scripts/clipboard/copy.ps1.bak.1").is_file());

    let events: Vec<String> = std::fs::read_to_string(&event_log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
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
    assert_eq!(
        download_indices.len(),
        4,
        "expected clashtui, mihomo, geoip, geosite downloads: {events:?}"
    );
    for idx in download_indices {
        assert!(
            idx < stop_idx,
            "every download must complete before stopping proxy service: {events:?}"
        );
        assert!(events[idx].ends_with("|svc=Running"));
    }

    // 6. Idempotent upgrade when core binary and rules-dat are already identical skips service bounce
    let _ = std::fs::remove_file(&event_log);
    let upg_same = run_ps(
        &["-Upgrade", "-ContribDir", contrib_str, "-NoPrompt"],
        &[("MOCK_DL_VER", "v2"), ("MOCK_REQUIRE_PROXY", "1")],
    );
    assert_eq!(upg_same.status.code(), Some(0));
    let same_events = std::fs::read_to_string(&event_log).unwrap();
    assert!(
        !same_events.contains("svc:stop"),
        "identical files must not bounce running service: {same_events}"
    );

    // 7. -Upgrade -NoCoreUpgrade -RulesDat no updates clashtui.exe without touching running service
    let _ = std::fs::remove_file(&event_log);
    let upg_ui_only = run_ps(
        &[
            "-Upgrade",
            "-NoCoreUpgrade",
            "-RulesDat",
            "no",
            "-ContribDir",
            contrib_str,
            "-NoPrompt",
        ],
        &[("MOCK_DL_VER", "v3"), ("MOCK_REQUIRE_PROXY", "1")],
    );
    assert_eq!(upg_ui_only.status.code(), Some(0));
    assert_eq!(
        std::fs::read_to_string(default_install.join("bin/clashtui.exe")).unwrap(),
        "clashtui-v3"
    );
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v2"
    );
    assert!(
        !std::fs::read_to_string(&event_log)
            .unwrap()
            .contains("svc:stop")
    );

    // 8. -Upgrade -NoCoreUpgrade (default -RulesDat yes) stops/restarts running service to unlock geoip.metadb
    let _ = std::fs::remove_file(&event_log);
    let upg_rules_only = run_ps(
        &[
            "-Upgrade",
            "-NoCoreUpgrade",
            "-ContribDir",
            contrib_str,
            "-NoPrompt",
        ],
        &[
            ("MOCK_DL_VER", "v4"),
            ("MOCK_RULES_VER", "v4"),
            ("MOCK_REQUIRE_PROXY", "1"),
        ],
    );
    assert_eq!(
        upg_rules_only.status.code(),
        Some(0),
        "rules-only upgrade failed: {}",
        combined_out(&upg_rules_only)
    );
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v2"
    );
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/config/geoip.metadb")).unwrap(),
        "rules-v4"
    );
    let rules_events = std::fs::read_to_string(&event_log).unwrap();
    assert!(rules_events.contains("svc:stop:clashtui_mihomo"));
    assert!(rules_events.contains("svc:start:clashtui_mihomo"));

    // 9. If an extra standalone lock prevents replacement after stopping service, finally restarts service
    let _ = std::fs::remove_file(&event_log);
    let mihomo_exe = default_install.join("mihomo/mihomo.exe");
    let extra_holder = std::fs::OpenOptions::new()
        .read(true)
        .open(&mihomo_exe)
        .unwrap();
    let publish_fail = run_ps(
        &["-Upgrade", "-ContribDir", contrib_str, "-NoPrompt"],
        &[
            ("MOCK_DL_VER", "v5"),
            ("MOCK_REQUIRE_PROXY", "1"),
            ("MOCK_FAST_LOCK_TIMEOUT", "1"),
        ],
    );
    drop(extra_holder);
    assert_ne!(publish_fail.status.code(), Some(0));
    assert!(
        combined_out(&publish_fail).contains("still in use after stopping service clashtui_mihomo"),
        "unexpected output: {}",
        combined_out(&publish_fail)
    );
    let recovery_events = std::fs::read_to_string(&event_log).unwrap();
    assert!(recovery_events.contains("svc:stop:clashtui_mihomo"));
    assert!(
        recovery_events.contains("svc:start:clashtui_mihomo"),
        "service must be restarted on publish failure: {recovery_events}"
    );
    assert_eq!(std::fs::read_to_string(&state_file).unwrap(), "Running");

    // 10. Stopped service stays Stopped across upgrade, and standalone core lock fails fast in preflight
    std::fs::write(&state_file, "Stopped").unwrap();
    let standalone_holder = std::fs::OpenOptions::new()
        .read(true)
        .open(&mihomo_exe)
        .unwrap();
    let _ = std::fs::remove_file(&event_log);
    let standalone_locked = run_ps(
        &["-Upgrade", "-ContribDir", contrib_str, "-NoPrompt"],
        &[("MOCK_DL_VER", "v5")],
    );
    drop(standalone_holder);
    assert_ne!(standalone_locked.status.code(), Some(0));
    assert!(combined_out(&standalone_locked).contains("close running mihomo.exe and retry"));
    assert!(!event_log.exists());

    let upg_stopped = run_ps(
        &["-Upgrade", "-ContribDir", contrib_str, "-NoPrompt"],
        &[("MOCK_DL_VER", "v5")],
    );
    assert_eq!(upg_stopped.status.code(), Some(0));
    assert_eq!(std::fs::read_to_string(&state_file).unwrap(), "Stopped");
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v5"
    );

    // 11. Stale/mismatched config.yaml pointing to a non-existent directory blocks -Upgrade without
    //     -InstallDir, while -ResetConfig reuses the existing default install and rewrites config.yaml.
    let stale_dir = dir.join("RemovedOldInstall");
    let stale_cfg = format!(
        "mihomo:\n  core:\n    config_dir: '{}'\n    bin_path: '{}'\n    config_path: '{}'\n  core_service:\n    service_name: clashtui_mihomo\ntimeout: 9\n",
        stale_dir.join("mihomo/config").display(),
        stale_dir.join("mihomo/mihomo.exe").display(),
        stale_dir.join("mihomo/config/config.yaml").display(),
    );
    std::fs::write(cfg_dir.join("config.yaml"), &stale_cfg).unwrap();
    let upg_conflict = run_ps(
        &["-Upgrade", "-ContribDir", contrib_str, "-NoPrompt"],
        &[("MOCK_DL_VER", "v5")],
    );
    assert_ne!(upg_conflict.status.code(), Some(0));
    assert!(combined_out(&upg_conflict).contains("Pass -InstallDir <PATH> explicitly"));

    let _ = std::fs::remove_file(&event_log);
    let reset_stale = run_ps(
        &["-ResetConfig", "-ContribDir", contrib_str, "-NoPrompt"],
        &[("MOCK_DL_VER", "v6")],
    );
    assert_eq!(
        reset_stale.status.code(),
        Some(0),
        "reset stale config failed: {}",
        combined_out(&reset_stale)
    );
    assert!(
        !event_log.exists(),
        "-ResetConfig must not re-download binaries"
    );
    assert_eq!(
        std::fs::read_to_string(default_install.join("mihomo/mihomo.exe")).unwrap(),
        "mihomo-v5"
    );
    assert!(
        std::fs::read_to_string(cfg_dir.join("config.yaml"))
            .unwrap()
            .contains(&default_install.display().to_string())
    );
}
