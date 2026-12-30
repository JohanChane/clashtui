<#
.SYNOPSIS
    ClashTui install and uninstall script for Windows.
.DESCRIPTION
    Installs clashtui, proxy cores (mihomo, sing-box), and default configs on Windows,
    or uninstalls binaries and core services while preserving configs, backups, and logs.
#>

[CmdletBinding(PositionalBinding = $false)]
param(
    [string]$InstallDir = "",
    [ValidateSet("mihomo", "sing-box", "all")][string]$Core = "all",
    [ValidateSet("yes", "no")][string]$Templates = "yes",
    [ValidateSet("yes", "no")][string]$RulesDat = "yes",
    [string]$ContribDir = "",
    [string]$Repo = "JohanChane/clashtui",
    [string]$Version = "latest",
    [switch]$Prerelease,
    [switch]$Upgrade,
    [switch]$NoCoreUpgrade,
    [switch]$ResetConfig,
    [Alias("u")][switch]$Uninstall,
    [Alias("Yes", "y")][switch]$NoPrompt,
    [Alias("h")][switch]$Help,
    [Parameter(DontShow = $true, ValueFromRemainingArguments = $true)][string[]]$RemainingArgs
)

$ErrorActionPreference = "Stop"
$script:InstallerRoot = $PSScriptRoot

# --- Logging & Help ---
function Write-Info([string]$Message) { Write-Host "[INFO] $Message" -ForegroundColor Green }
function Write-Warn([string]$Message) { Write-Host "[WARN] $Message" -ForegroundColor Yellow }
function Write-ErrorLog([string]$Message) { Write-Host "[ERROR] $Message" -ForegroundColor Red }

function Show-Help {
    @'
Usage: .\installs\install.ps1 [OPTIONS]

Install or uninstall ClashTui, proxy cores (mihomo, sing-box), and default configs on Windows.
Installation does NOT register Windows services (use ClashTui's CoreSrvCtl for that).
Without options, ask for choices using the defaults below.

  -Help, -h, --help          Show help
  -NoPrompt, -Yes, -y        Use defaults without asking
  -Uninstall, -u             Stop/remove selected core services and binaries
  -Upgrade                   Overwrite existing ClashTui and core binaries
  -NoCoreUpgrade             Keep existing core binaries when using -Upgrade
  -ResetConfig               Reset existing config files to defaults (.bak.N)
  -Prerelease                Install latest ClashTui release including pre-releases
  -ContribDir PATH           Use this contrib directory (relative or absolute)
  -Repo OWNER/REPO           Download repository (default: JohanChane/clashtui)
  -Version TAG               Release tag for downloads (default: latest)

  -InstallDir PATH           Install directory (default: %LOCALAPPDATA%\ClashTui) [interactive]
                             Must not be under Program Files (preferably avoid spaces)
  -Core TYPE                 mihomo, sing-box, all (default: all) [interactive]
  -Templates yes|no          Install templates for selected cores (default: yes) [interactive]
  -RulesDat yes|no           Download mihomo GeoIP/GeoSite data (default: yes) [interactive]

Environment variables:
  CLASHTUI_CONFIG_DIR        Override config directory (default: %APPDATA%\clashtui)
  GITHUB_TOKEN               Optional GitHub token for release API requests

[interactive]: Prompt when applicable unless supplied or -NoPrompt is used.

Examples:
  # First-time install
  .\installs\install.ps1 -y                                              # Default install (%LOCALAPPDATA%\ClashTui)
  .\installs\install.ps1                                                 # Interactive install
  .\installs\install.ps1 -InstallDir "D:\Tools\ClashTui" -y              # Custom install directory
  .\installs\install.ps1 -Core sing-box -y                               # Install single core only
  .\installs\install.ps1 -ContribDir .\contrib -y                        # Install with local contrib resources

  # Upgrade (auto-detects installed cores, keeps configs by default)
  .\installs\install.ps1 -Upgrade -y                                     # Upgrade ClashTui and installed cores
  .\installs\install.ps1 -Upgrade -InstallDir "D:\Tools\ClashTui" -y     # Upgrade custom install directory
  .\installs\install.ps1 -Upgrade -NoCoreUpgrade -y                      # Upgrade ClashTui only
  .\installs\install.ps1 -Upgrade -Prerelease -y                         # Upgrade to latest pre-release
  .\installs\install.ps1 -Upgrade -ResetConfig -y                        # Upgrade and reset configs to defaults (.bak.N)
  .\installs\install.ps1 -Upgrade -ContribDir .\contrib -y               # Upgrade with local contrib resources

  # Maintenance
  .\installs\install.ps1 -ResetConfig -y                                 # Reset configs to defaults, keeping binaries (.bak.N)
  .\installs\install.ps1 -u -y                                           # Uninstall services and binaries
'@
}

# --- Pure helpers ---
function Get-DefaultInstallDir {
    $base = if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) { $env:LOCALAPPDATA } else { Join-Path $env:USERPROFILE "AppData\Local" }
    Join-Path $base "ClashTui"
}

function Get-ConfigDir {
    if (-not [string]::IsNullOrWhiteSpace($env:CLASHTUI_CONFIG_DIR)) { return $env:CLASHTUI_CONFIG_DIR }
    $base = if (-not [string]::IsNullOrWhiteSpace($env:APPDATA)) { $env:APPDATA } else { Join-Path $env:USERPROFILE "AppData\Roaming" }
    Join-Path $base "clashtui"
}

function Resolve-NormalizedPath([string]$Path) {
    $resolved = Resolve-Path -LiteralPath $Path -ErrorAction SilentlyContinue
    if ($resolved) { return $resolved.ProviderPath }
    try { return $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path) } catch { return $Path }
}

function Format-NormalizedWinPath([string]$Path) {
    ((Resolve-NormalizedPath $Path) -replace '/', '\').TrimEnd('\')
}

function Test-DirInPath([string]$Dir) {
    if ([string]::IsNullOrWhiteSpace($Dir) -or [string]::IsNullOrWhiteSpace($env:Path)) { return $false }
    $target = Format-NormalizedWinPath $Dir
    foreach ($raw in ($env:Path -split ';')) {
        $trimmed = $raw.Trim().Trim('"')
        if ([string]::IsNullOrWhiteSpace($trimmed)) { continue }
        $candidate = Format-NormalizedWinPath ([Environment]::ExpandEnvironmentVariables($trimmed))
        if ($candidate.Equals($target, [StringComparison]::OrdinalIgnoreCase)) { return $true }
    }
    return $false
}

function Test-ExistingInstallAt([string]$Dir) {
    if ([string]::IsNullOrWhiteSpace($Dir)) { return $false }
    try {
        return (
            (Test-Path -LiteralPath (Join-Path $Dir "bin\clashtui.exe") -PathType Leaf) -or
            (Test-Path -LiteralPath (Join-Path $Dir "mihomo\mihomo.exe") -PathType Leaf) -or
            (Test-Path -LiteralPath (Join-Path $Dir "sing-box\sing-box.exe") -PathType Leaf)
        )
    } catch {
        return $false
    }
}

function Get-InstalledCoresAt([string]$Dir) {
    $hasMihomo = Test-Path -LiteralPath (Join-Path $Dir "mihomo\mihomo.exe") -PathType Leaf
    $hasSingbox = Test-Path -LiteralPath (Join-Path $Dir "sing-box\sing-box.exe") -PathType Leaf
    if ($hasMihomo -and $hasSingbox) { return "all" }
    if ($hasMihomo) { return "mihomo" }
    if ($hasSingbox) { return "sing-box" }
    return $null
}

function Get-SelectedCores([string]$CoreType) { if ($CoreType -eq "all") { @("mihomo", "sing-box") } else { @($CoreType) } }
function Get-CoreExtension([string]$CoreName) { if ($CoreName -eq "mihomo") { "yaml" } else { "json" } }
function Get-ServiceName([string]$CoreName) {
    if ($CoreName -eq "mihomo") { "clashtui_mihomo" }
    elseif ($CoreName -eq "sing-box") { "clashtui_singbox" }
    else { throw "Unsupported core: $CoreName" }
}
function Format-YamlSingleQuoted([string]$Value) { "'" + ($Value -replace "'", "''") + "'" }

function ConvertFrom-YamlScalar([string]$RawValue) {
    $val = $RawValue.Trim()
    if ($val -match "^'((?:''|[^'])*)'(?:\s+#.*)?$") {
        return ($Matches[1] -replace "''", "'")
    }
    if ($val -match '^"((?:\\.|[^"\\])*)"(?:\s+#.*)?$') {
        return [regex]::Replace(
            $Matches[1],
            '\\(.)',
            [System.Text.RegularExpressions.MatchEvaluator]{
                param($m)
                switch ($m.Groups[1].Value) {
                    '\' { '\' }
                    '"' { '"' }
                    '/' { '/' }
                    't' { "`t" }
                    'n' { "`n" }
                    'r' { "`r" }
                    default { $m.Value }
                }
            }
        )
    }
    return ($val -replace '\s+#.*$', '').Trim()
}

function Test-ConfigYamlInstallDir([string]$ConfigDir, [string]$InstallDir) {
    $configYamlPath = Join-Path $ConfigDir "config.yaml"
    if (-not (Test-Path -LiteralPath $configYamlPath -PathType Leaf)) {
        return [pscustomobject]@{ Exists = $false; Matches = $true; ConflictPath = $null }
    }
    $target = Format-NormalizedWinPath $InstallDir
    $rawCfg = [System.IO.File]::ReadAllText($configYamlPath)
    $configuredPaths = @()
    $hasMatch = $false
    foreach ($line in ($rawCfg -split "`r?`n")) {
        if ($line -match '^\s*(?:#|$)') { continue }
        if ($line -notmatch '^\s*(config_dir|bin_path|config_path)\s*:\s*(.+?)\s*$') { continue }
        $key = $Matches[1]
        $pathStr = ConvertFrom-YamlScalar $Matches[2]
        if ([string]::IsNullOrWhiteSpace($pathStr) -or $pathStr -in @('~', 'null', 'Null', 'NULL')) { continue }
        try {
            $isRooted = [IO.Path]::IsPathRooted($pathStr)
            if ($key -eq 'bin_path' -and -not $isRooted -and $pathStr -notmatch '[\\/]') { continue }
            $full = if ($isRooted) { $pathStr } else { Join-Path $ConfigDir $pathStr }
            $norm = Format-NormalizedWinPath $full
        } catch {
            $norm = ($pathStr -replace '/', '\').TrimEnd('\')
        }
        $configuredPaths += $norm
        if ($norm.Equals($target, [StringComparison]::OrdinalIgnoreCase) -or
            $norm.StartsWith("$target\", [StringComparison]::OrdinalIgnoreCase)) {
            $hasMatch = $true
        }
    }
    if ($configuredPaths.Count -eq 0) {
        $defaultTarget = Format-NormalizedWinPath (Get-DefaultInstallDir)
        $matchesDefault = $target.Equals($defaultTarget, [StringComparison]::OrdinalIgnoreCase)
        $conflict = if ($matchesDefault) { $null } else { $defaultTarget }
        return [pscustomobject]@{ Exists = $true; Matches = $matchesDefault; ConflictPath = $conflict }
    }
    if ($hasMatch) {
        return [pscustomobject]@{ Exists = $true; Matches = $true; ConflictPath = $null }
    }
    $first = $configuredPaths[0]
    $hint = if ($first -match '^(.*?)\\(?:mihomo|sing-box)(?:\\|$)' -and -not [string]::IsNullOrWhiteSpace($Matches[1])) {
        $Matches[1]
    } else {
        $first
    }
    return [pscustomobject]@{ Exists = $true; Matches = $false; ConflictPath = $hint }
}

function Get-InstallDirError([string]$Path) {
    if ([string]::IsNullOrWhiteSpace($Path)) { return "InstallDir must not be empty" }
    $trimmed = (Resolve-NormalizedPath $Path).TrimEnd('\', '/')
    foreach ($dir in @([System.Environment]::GetFolderPath('ProgramFiles'), [System.Environment]::GetFolderPath('ProgramFilesX86'))) {
        if ([string]::IsNullOrEmpty($dir)) { continue }
        $r = $dir.TrimEnd('\', '/')
        if ($trimmed.Equals($r, [StringComparison]::OrdinalIgnoreCase) -or
            $trimmed.StartsWith("$r\", [StringComparison]::OrdinalIgnoreCase) -or
            $trimmed.StartsWith("$r/", [StringComparison]::OrdinalIgnoreCase)) {
            return "InstallDir must not be under a restricted directory: $dir. Use a writable directory such as %LOCALAPPDATA%\ClashTui"
        }
    }
    return $null
}

function Get-HostArch {
    try {
        switch ([System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()) {
            'X64'   { return "amd64" }
            'Arm64' { return "arm64" }
        }
    } catch { }
    switch ($env:PROCESSOR_ARCHITECTURE) {
        'AMD64' { return "amd64" }
        'ARM64' { return "arm64" }
    }
    return "unsupported"
}

function Test-Administrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        (New-Object Security.Principal.WindowsPrincipal($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    } finally { $identity.Dispose() }
}

# --- Interactive prompts ---
function Read-PromptLine([string]$Prompt) {
    try {
        if ([Console]::IsInputRedirected) { throw "non-interactive" }
        $line = Read-Host $Prompt
    } catch {
        throw "Interactive mode requires a terminal. Use -NoPrompt to accept defaults."
    }
    if ($null -eq $line) { throw "Input ended before a choice was made" }
    return $line
}

function Read-Choice([string]$Label, [string]$Default, [string[]]$Choices) {
    $display = $Choices -join "/"
    $isYesNo = ($Choices.Count -eq 2 -and ($Choices -contains "yes") -and ($Choices -contains "no"))
    while ($true) {
        $answer = (Read-PromptLine "$Label ($display) [$Default]").Trim()
        if ([string]::IsNullOrEmpty($answer)) { $answer = $Default }
        $normalized = $answer.ToLowerInvariant()
        if ($isYesNo -and $normalized -eq "y") { $normalized = "yes" }
        elseif ($isYesNo -and $normalized -eq "n") { $normalized = "no" }
        if ($Choices -contains $normalized) { return $normalized }
        Write-Warn "Choose one of: $display"
    }
}

function Read-InstallDir([string]$Default) {
    while ($true) {
        $answer = (Read-PromptLine "Install directory [$Default]").Trim()
        if ([string]::IsNullOrEmpty($answer)) { $answer = $Default }
        $err = Get-InstallDirError $answer
        if (-not $err) { return $answer }
        Write-Warn $err
    }
}

function Test-IsMaintenanceMode([pscustomobject]$Opts) {
    ($Opts.Action -eq "uninstall") -or [bool]$Opts.Upgrade -or [bool]$Opts.ResetConfig
}

function Test-CanReuseDefaultInstallDir([pscustomobject]$Opts, [pscustomobject]$CfgCheck) {
    if ($CfgCheck.Matches) { return $true }
    if ($Opts.ResetConfig -and (Test-ExistingInstallAt $Opts.InstallDir) -and -not (Test-ExistingInstallAt $CfgCheck.ConflictPath)) {
        return $true
    }
    return $false
}

function Resolve-ExistingInstallDir([pscustomobject]$Opts) {
    if ($Opts.InstallDirSet -or -not (Test-IsMaintenanceMode $Opts) -or -not (Test-ExistingInstallAt $Opts.InstallDir)) { return }
    $cfgCheck = Test-ConfigYamlInstallDir $Opts.ConfigDir $Opts.InstallDir
    if (Test-CanReuseDefaultInstallDir $Opts $cfgCheck) {
        $Opts.InstallDirSet = $true
    }
}

function Resolve-ExistingCores([pscustomobject]$Opts) {
    if ($Opts.CoreSet -or -not (Test-IsMaintenanceMode $Opts)) { return }
    $detected = Get-InstalledCoresAt $Opts.InstallDir
    if (-not $detected) { return }
    if ($detected -ne "all") {
        $Opts.Core = $detected
        $Opts.CoreSet = $true
        Write-Info "Detected installed core: $detected"
    } elseif ($Opts.Action -ne "uninstall") {
        $Opts.Core = "all"
        $Opts.CoreSet = $true
    }
}

function Resolve-Choices([pscustomobject]$Opts) {
    Resolve-ExistingInstallDir $Opts
    if (-not $Opts.NoPrompt -and -not $Opts.InstallDirSet) {
        $Opts.InstallDir = Read-InstallDir $Opts.InstallDir
    }
    Resolve-ExistingCores $Opts
    if ($Opts.NoPrompt) { return $true }
    if (-not $Opts.CoreSet) { $Opts.Core = Read-Choice "Cores" $Opts.Core @("all", "mihomo", "sing-box") }
    if ($Opts.Action -eq "uninstall") {
        return ((Read-Choice "Uninstall $($Opts.Core) in $($Opts.InstallDir)?" "no" @("yes", "no")) -eq "yes")
    }
    if (-not (Test-IsMaintenanceMode $Opts)) {
        if (-not $Opts.TemplatesSet) { $Opts.Templates = Read-Choice "Install templates" $Opts.Templates @("yes", "no") }
        if ($Opts.Core -ne "sing-box" -and -not $Opts.RulesDatSet) {
            $Opts.RulesDat = Read-Choice "Download mihomo rules-dat" $Opts.RulesDat @("yes", "no")
        }
    }
    return $true
}

# --- Environment & Preflight ---
function Resolve-SystemTar {
    if (-not [string]::IsNullOrWhiteSpace($env:SystemRoot)) {
        $sysTar = Join-Path $env:SystemRoot "System32\tar.exe"
        if (Test-Path -LiteralPath $sysTar -PathType Leaf) {
            return [pscustomobject]@{ Path = $sysTar; ForceLocal = $false }
        }
    }
    $cmd = Get-Command tar.exe -CommandType Application -ErrorAction SilentlyContinue
    if ($cmd) { return [pscustomobject]@{ Path = $cmd.Source; ForceLocal = $true } }
    return $null
}

function Resolve-LocalContribDir([string]$ExplicitDir, [bool]$ExplicitBound, [string]$ScriptRoot, [string]$Version, [bool]$Prerelease) {
    $dir = $null
    if ($ExplicitBound -or -not [string]::IsNullOrEmpty($ExplicitDir)) {
        if ([string]::IsNullOrWhiteSpace($ExplicitDir)) { throw "-ContribDir requires a non-empty path" }
        if (-not (Test-Path -LiteralPath $ExplicitDir -PathType Container)) { throw "Cannot access contrib directory: $ExplicitDir" }
        $dir = (Resolve-Path -LiteralPath $ExplicitDir).ProviderPath
    } elseif ($Version -eq "latest" -and -not $Prerelease -and -not [string]::IsNullOrEmpty($ScriptRoot)) {
        $same = Join-Path $ScriptRoot "contrib"
        $parent = Split-Path $ScriptRoot -Parent
        if (Test-Path -LiteralPath $same -PathType Container) { $dir = (Resolve-Path -LiteralPath $same).ProviderPath }
        elseif ($parent -and (Test-Path -LiteralPath (Join-Path $parent "contrib") -PathType Container)) {
            $dir = (Resolve-Path -LiteralPath (Join-Path $parent "contrib")).ProviderPath
        }
    }
    if ($dir) {
        foreach ($sub in @("scripts", "default_configs", "templates")) {
            if (-not (Test-Path -LiteralPath (Join-Path $dir $sub) -PathType Container)) {
                throw "Incomplete contrib resources: $dir (missing $sub/)"
            }
        }
    }
    return $dir
}

function Test-ValidContrib([string]$Directory, [string]$CoreType, [string]$InstallTemplates) {
    $required = @(
        "default_configs/template_proxy_providers.yaml", "scripts/coresrvctrl/windows/service.ps1",
        "scripts/coresrvctrl/windows/sysproxy.ps1", "scripts/windows.json",
        "scripts/clipboard/copy.ps1", "scripts/files/open.ps1"
    )
    foreach ($core in @(Get-SelectedCores $CoreType)) {
        $required += "default_configs/$core/core_override_config.$(Get-CoreExtension $core)"
    }
    foreach ($rel in $required) {
        $full = Join-Path $Directory $rel
        if (-not (Test-Path -LiteralPath $full -PathType Leaf) -or (Get-Item -LiteralPath $full).Length -le 0) {
            throw "Missing contrib resource: $rel"
        }
    }
    if ($InstallTemplates -eq "yes") {
        foreach ($core in @(Get-SelectedCores $CoreType)) {
            if (-not (Test-Path -LiteralPath (Join-Path $Directory "templates/$core") -PathType Container)) {
                throw "Missing contrib templates: $core"
            }
        }
    }
}

function Test-Win32Error($Exception, [int]$Code) {
    $cause = $Exception
    while ($null -ne $cause) {
        if ($cause -is [ComponentModel.Win32Exception] -and $cause.NativeErrorCode -eq $Code) { return $true }
        $cause = $cause.InnerException
    }
    return $false
}

function Get-CoreServiceStatus([string]$ServiceName) {
    Add-Type -AssemblyName System.ServiceProcess
    $service = New-Object System.ServiceProcess.ServiceController($ServiceName)
    try {
        $service.Refresh()
        return [string]$service.get_Status()
    } catch {
        if (Test-Win32Error $_.Exception 1060) { return "missing" }
        throw
    } finally { $service.Dispose() }
}

function Test-ServiceStartStopAccess([string]$ServiceName) {
    if (Test-Administrator) { return $true }
    if (-not ('ClashTuiScmAccess' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ClashTuiScmAccess {
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr OpenSCManagerW(string machine, string db, uint access);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr OpenServiceW(IntPtr scm, string name, uint access);
    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseServiceHandle(IntPtr h);

    public static int ProbeStartStop(string serviceName) {
        IntPtr scm = OpenSCManagerW(null, null, 0x0001);
        if (scm == IntPtr.Zero) return Marshal.GetLastWin32Error();
        try {
            IntPtr svc = OpenServiceW(scm, serviceName, 0x0030);
            if (svc == IntPtr.Zero) return Marshal.GetLastWin32Error();
            CloseServiceHandle(svc);
            return 0;
        } finally {
            CloseServiceHandle(scm);
        }
    }
}
'@
    }
    return ([ClashTuiScmAccess]::ProbeStartStop($ServiceName) -eq 0)
}

function Wait-CoreServiceNativeStatus([string]$ServiceName, [string]$ExpectedStatus) {
    for ($i = 0; $i -lt 100; $i++) {
        if ((Get-CoreServiceStatus $ServiceName) -eq $ExpectedStatus) { return }
        Start-Sleep -Milliseconds 100
    }
    throw "Service $ServiceName did not reach $ExpectedStatus in time."
}

function Invoke-CoreServiceOperation(
    [ValidateSet("start", "stop")][string]$Operation,
    [string]$ServiceName,
    [string]$ServiceScript = "",
    [bool]$NoPrompt = $false
) {
    Add-Type -AssemblyName System.ServiceProcess
    try {
        $service = New-Object System.ServiceProcess.ServiceController($ServiceName)
        try {
            $service.Refresh()
            $status = [string]$service.get_Status()
            if ($Operation -eq "stop") {
                if ($status -eq "StartPending") {
                    Wait-CoreServiceNativeStatus $ServiceName "Running"
                    $service.Refresh()
                    $status = [string]$service.get_Status()
                }
                if ($status -notin @("Stopped", "StopPending")) {
                    $service.Stop()
                }
            } else {
                if ($status -eq "StopPending") {
                    Wait-CoreServiceNativeStatus $ServiceName "Stopped"
                    $service.Refresh()
                    $status = [string]$service.get_Status()
                }
                if ($status -eq "Stopped") {
                    $service.Start()
                } elseif ($status -eq "Paused") {
                    $service.Continue()
                }
            }
        } finally {
            $service.Dispose()
        }
        $expected = if ($Operation -eq "stop") { "Stopped" } else { "Running" }
        Wait-CoreServiceNativeStatus $ServiceName $expected
        return
    } catch {
        if (-not (Test-Administrator) -and (Test-Win32Error $_.Exception 5)) {
            if ($NoPrompt) {
                throw "Service $ServiceName requires Administrator privileges to $Operation; run PowerShell as Administrator to use -NoPrompt."
            }
            if ($ServiceScript -and (Test-Path -LiteralPath $ServiceScript -PathType Leaf)) {
                Invoke-ServiceScript $ServiceScript $Operation $ServiceName
                return
            }
        }
        throw
    }
}

function Invoke-ServiceScript([string]$ScriptPath, [string]$Operation, [string]$ServiceName) {
    $shell = Join-Path $PSHOME "powershell.exe"
    if (-not (Test-Path -LiteralPath $shell)) { $shell = Join-Path $PSHOME "pwsh.exe" }
    & $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $ScriptPath -Operation $Operation -ServiceName $ServiceName
    if ($LASTEXITCODE -ne 0) { throw "Failed to $Operation service $ServiceName (exit code $LASTEXITCODE)." }
}

function Test-FileLockFree([string]$FilePath) {
    if (-not (Test-Path -LiteralPath $FilePath -PathType Leaf)) { return $true }
    try {
        $stream = [System.IO.File]::Open($FilePath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
        $stream.Dispose()
        return $true
    } catch [System.IO.FileNotFoundException], [System.IO.DirectoryNotFoundException] {
        return $true
    } catch {
        return $false
    }
}

function Assert-FileWritable([string]$FilePath, [string]$ProcessName, [string]$Label = "Target binary") {
    if (-not (Test-FileLockFree $FilePath)) {
        throw "$Label is in use: $FilePath (close running $ProcessName and retry)."
    }
}

function Wait-FileWritable([string]$FilePath, [string]$ServiceName) {
    for ($i = 0; $i -lt 50; $i++) {
        if (Test-FileLockFree $FilePath) { return }
        Start-Sleep -Milliseconds 100
    }
    throw "Target file is still in use after stopping service ${ServiceName}: $FilePath (close any standalone running process and retry)."
}

function Get-CoreUpgradeTargets([pscustomobject]$Opts, [string]$CoreName) {
    $targets = @()
    if (-not $Opts.NoCoreUpgrade) {
        $coreExe = Join-Path $Opts.InstallDir "$CoreName\${CoreName}.exe"
        if (Test-Path -LiteralPath $coreExe -PathType Leaf) {
            $targets += [pscustomobject]@{ Path = $coreExe; Label = "Target binary" }
        }
    }
    if ($CoreName -eq "mihomo" -and $Opts.RulesDat -eq "yes") {
        foreach ($ruleName in @("geoip.metadb", "GeoSite.dat")) {
            $rulePath = Join-Path $Opts.InstallDir "mihomo\config\$ruleName"
            if (Test-Path -LiteralPath $rulePath -PathType Leaf) {
                $targets += [pscustomobject]@{ Path = $rulePath; Label = "Target file" }
            }
        }
    }
    return $targets
}

function Invoke-Preflight([pscustomobject]$Opts) {
    if ([System.Environment]::OSVersion.Platform -ne [System.PlatformID]::Win32NT) {
        throw "This script is for Windows only. Use installs/install on Linux/macOS."
    }
    $arch = Get-HostArch
    if ($arch -eq "unsupported") { throw "Unsupported Windows architecture (expected amd64 or arm64)." }
    $dirErr = Get-InstallDirError $Opts.InstallDir
    if ($dirErr) { throw $dirErr }
    if ((Test-IsMaintenanceMode $Opts) -and -not [bool]$Opts.InstallDirExplicit) {
        $cfgCheck = Test-ConfigYamlInstallDir $Opts.ConfigDir $Opts.InstallDir
        if ($cfgCheck.Exists -and -not (Test-CanReuseDefaultInstallDir $Opts $cfgCheck)) {
            $configYamlPath = Join-Path $Opts.ConfigDir "config.yaml"
            throw "Existing config '$configYamlPath' points to '$($cfgCheck.ConflictPath)', not '$($Opts.InstallDir)'. Pass -InstallDir <PATH> explicitly."
        }
    }
    if ($Opts.Action -eq "uninstall") { return [pscustomobject]@{ Arch = $arch; LocalContrib = $null; Tar = $null } }

    try {
        New-Item -ItemType Directory -Path $Opts.InstallDir -Force -ErrorAction Stop | Out-Null
        $probe = Join-Path $Opts.InstallDir ".clashtui_write_test"
        $probeStream = [System.IO.File]::Open($probe, [System.IO.FileMode]::OpenOrCreate, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::ReadWrite)
        $probeStream.Dispose()
        Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
    } catch {
        throw "Cannot write to $($Opts.InstallDir). Run as Administrator or choose a different directory."
    }

    $localContrib = Resolve-LocalContribDir $Opts.ContribDir $Opts.ContribDirSet $Opts.ScriptRoot $Opts.Version $Opts.Prerelease
    $tar = $null
    if (-not $localContrib) {
        $tar = Resolve-SystemTar
        if (-not $tar) {
            throw "tar.exe not found; Windows 10 1803+ built-in tar.exe is required to extract contrib.tar.gz, or specify -ContribDir."
        }
    }

    if ($Opts.Upgrade -or ($Opts.Version -ne "latest") -or $Opts.Prerelease) {
        Assert-FileWritable (Join-Path $Opts.InstallDir "bin\clashtui.exe") "clashtui.exe"
    }
    if ($Opts.Upgrade) {
        foreach ($core in @(Get-SelectedCores $Opts.Core)) {
            $targets = @(Get-CoreUpgradeTargets $Opts $core)
            if ($targets.Count -eq 0) { continue }
            $serviceName = Get-ServiceName $core
            $svcStatus = Get-CoreServiceStatus $serviceName
            if ($svcStatus -notin @("missing", "Stopped")) {
                # Keep active core service running during Phase 1 downloads so proxy access works.
                if ($Opts.NoPrompt -and -not (Test-ServiceStartStopAccess $serviceName)) {
                    throw "Service $serviceName is currently $svcStatus and requires Administrator privileges to restart; run PowerShell as Administrator to use -NoPrompt."
                }
            } else {
                foreach ($t in $targets) {
                    Assert-FileWritable $t.Path "${core}.exe" $t.Label
                }
            }
        }
    }
    return [pscustomobject]@{ Arch = $arch; LocalContrib = $localContrib; Tar = $tar }
}

# --- Downloads & Release resolution ---
function Invoke-Download([string]$Uri, [string]$Destination) {
    $ProgressPreference = "SilentlyContinue"
    Write-Info "Download: $Uri"
    try { Invoke-WebRequest -Uri $Uri -OutFile $Destination -UseBasicParsing }
    catch { throw "Failed to download ${Uri}: $($_.Exception.Message)" }
}

function Resolve-ReleaseTag([string]$RepoName, [string]$TargetVersion, [bool]$IncludePrerelease, [hashtable]$TagCache) {
    if ($TargetVersion -ne "latest") { return $TargetVersion }
    $cacheKey = if ($IncludePrerelease) { "${RepoName}@prerelease" } else { "${RepoName}@latest" }
    if ($TagCache.ContainsKey($cacheKey)) { return $TagCache[$cacheKey] }

    $url = if ($IncludePrerelease) { "https://api.github.com/repos/${RepoName}/releases?per_page=1" } else { "https://api.github.com/repos/${RepoName}/releases/latest" }
    $headers = @{}
    if (-not [string]::IsNullOrWhiteSpace($env:GITHUB_TOKEN)) { $headers["Authorization"] = "Bearer $($env:GITHUB_TOKEN)" }
    $response = if ($headers.Count -gt 0) { Invoke-RestMethod -Uri $url -Headers $headers -UseBasicParsing } else { Invoke-RestMethod -Uri $url -UseBasicParsing }
    $release = if ($IncludePrerelease) { @($response) | Select-Object -First 1 } else { $response }
    $tag = if ($null -ne $release) { [string]$release.tag_name } else { "" }
    if ([string]::IsNullOrWhiteSpace($tag) -or $tag -notmatch '^[a-zA-Z0-9][a-zA-Z0-9._+-]*$') {
        throw "Cannot determine release tag for $RepoName"
    }
    $TagCache[$cacheKey] = $tag
    return $tag
}

function Resolve-BinaryPath([string]$Name) {
    $cmd = Get-Command "${Name}.exe" -CommandType Application -ErrorAction SilentlyContinue
    if (-not $cmd) { return $null }
    if (Get-Command scoop -ErrorAction SilentlyContinue) {
        try {
            $real = & scoop which $Name 2>$null | Select-Object -First 1
            if ($real -and (Test-Path -LiteralPath $real.Trim() -PathType Leaf)) { return $real.Trim() }
        } catch { }
    }
    return $cmd.Source
}

function Prepare-Contrib([pscustomobject]$Opts, [pscustomobject]$Preflight, [string]$WorkDir, [hashtable]$TagCache) {
    if ($Preflight.LocalContrib) {
        Write-Info "Use local resources: $($Preflight.LocalContrib)"
        Test-ValidContrib $Preflight.LocalContrib $Opts.Core $Opts.Templates
        return $Preflight.LocalContrib
    }
    $tag = Resolve-ReleaseTag $Opts.Repo $Opts.Version $Opts.Prerelease $TagCache
    $archive = Join-Path $WorkDir "contrib.tar.gz"
    $extractDir = Join-Path $WorkDir "resources"
    Invoke-Download "https://github.com/$($Opts.Repo)/releases/download/$tag/contrib.tar.gz" $archive
    New-Item -ItemType Directory -Path $extractDir -Force | Out-Null
    if ($Preflight.Tar.ForceLocal) { & $Preflight.Tar.Path --force-local -xzf $archive -C $extractDir | Out-Null }
    else { & $Preflight.Tar.Path -xzf $archive -C $extractDir | Out-Null }
    if ($LASTEXITCODE -ne 0) { throw "Failed to extract contrib.tar.gz (exit code $LASTEXITCODE)" }
    $contribDir = Join-Path $extractDir "contrib"
    if (-not (Test-Path -LiteralPath $contribDir -PathType Container)) { throw "Extracted contrib.tar.gz did not contain contrib/" }
    Test-ValidContrib $contribDir $Opts.Core $Opts.Templates
    Write-Info "Use release contrib ($tag): $contribDir"
    return $contribDir
}

function Expand-BinaryFromZip([string]$ZipPath, [string]$Name, [string]$DestinationPath, [string]$AssetLabel = "") {
    $src = Resolve-NormalizedPath $ZipPath
    $dst = Resolve-NormalizedPath $DestinationPath
    $label = if (-not [string]::IsNullOrWhiteSpace($AssetLabel)) { $AssetLabel } else { Split-Path -Path $src -Leaf }
    $dstDir = Split-Path -Path $dst -Parent
    if ($dstDir -and -not (Test-Path -LiteralPath $dstDir)) {
        New-Item -ItemType Directory -Path $dstDir -Force | Out-Null
    }
    if (Test-Path -LiteralPath $dst) {
        Remove-Item -LiteralPath $dst -Force
    }
    Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
    $archive = [System.IO.Compression.ZipFile]::OpenRead($src)
    try {
        $entry = $archive.Entries | Where-Object {
            $_.Length -gt 0 -and
            $_.FullName -notmatch '[\\/]$' -and
            ([System.IO.Path]::GetFileName($_.FullName) -like "${Name}*.exe")
        } | Select-Object -First 1
        if (-not $entry) {
            throw "Could not find ${Name}.exe in $label"
        }
        $inStream = $entry.Open()
        try {
            $outStream = [System.IO.File]::Open($dst, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
            try {
                $inStream.CopyTo($outStream)
            } finally {
                $outStream.Dispose()
            }
        } finally {
            $inStream.Dispose()
        }
    } finally {
        $archive.Dispose()
    }
}

function Parse-CoreVersionOutput([string]$CoreName, [string]$Output) {
    if ([string]::IsNullOrWhiteSpace($Output)) { return $null }
    $firstLine = ($Output -split "`r?`n" | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | Select-Object -First 1)
    if ([string]::IsNullOrWhiteSpace($firstLine)) { return $null }
    $tokens = @($firstLine.Trim() -split '\s+')
    if ($CoreName -eq "mihomo") {
        if ($tokens.Count -ge 3 -and $tokens[0] -eq "Mihomo") { return $tokens[2] }
    } elseif ($CoreName -eq "sing-box") {
        if ($tokens.Count -ge 3 -and $tokens[0] -eq "sing-box" -and $tokens[1] -eq "version") { return $tokens[2] }
    }
    return $null
}

function Get-InstalledCoreVersion([string]$CoreName, [string]$ExePath) {
    if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) { return $null }
    $arg = if ($CoreName -eq "mihomo") { "-v" } elseif ($CoreName -eq "sing-box") { "version" } else { return $null }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $ExePath
    $psi.Arguments = $arg
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    try {
        $proc = [System.Diagnostics.Process]::Start($psi)
    } catch {
        return $null
    }
    try {
        $outTask = $proc.StandardOutput.ReadToEndAsync()
        $errTask = $proc.StandardError.ReadToEndAsync()
        if (-not $proc.WaitForExit(5000)) {
            try { $proc.Kill() } catch { }
            return $null
        }
        $proc.WaitForExit()
        if ($proc.ExitCode -ne 0) { return $null }
        $null = $errTask.Result
        return Parse-CoreVersionOutput $CoreName $outTask.Result
    } catch {
        return $null
    } finally {
        $proc.Dispose()
    }
}

function Test-VersionTagMatch([string]$InstalledVersion, [string]$ReleaseTag) {
    if ([string]::IsNullOrWhiteSpace($InstalledVersion) -or [string]::IsNullOrWhiteSpace($ReleaseTag)) { return $false }
    $a = $InstalledVersion.Trim().TrimStart('v', 'V')
    $b = $ReleaseTag.Trim().TrimStart('v', 'V')
    if ([string]::IsNullOrWhiteSpace($a) -or [string]::IsNullOrWhiteSpace($b)) { return $false }
    return [string]::Equals($a, $b, [StringComparison]::Ordinal)
}

function Prepare-Binary([string]$Name, [string]$DestExe, [pscustomobject]$Opts, [string]$Arch, [string]$WorkDir, [hashtable]$TagCache) {
    $forceDownload = if ($Name -eq "clashtui") { $Opts.Upgrade -or ($Opts.Version -ne "latest") -or $Opts.Prerelease } else { $Opts.Upgrade -and -not $Opts.NoCoreUpgrade }
    if (-not $forceDownload) {
        if (Test-Path -LiteralPath $DestExe -PathType Leaf) { return $DestExe }
        $existing = Resolve-BinaryPath $Name
        if ($existing) { Write-Info "Found $Name in PATH: $existing"; return $existing }
    }
    switch ($Name) {
        "clashtui" {
            $upstream = $Opts.Repo
            $tag = Resolve-ReleaseTag $upstream $Opts.Version $Opts.Prerelease $TagCache
            $asset = "clashtui-windows-${Arch}-${tag}.zip"
        }
        "mihomo" {
            $upstream = "MetaCubeX/mihomo"
            $tag = Resolve-ReleaseTag $upstream "latest" $false $TagCache
            $asset = if ($Arch -eq "amd64") { "mihomo-windows-amd64-v1-${tag}.zip" } else { "mihomo-windows-arm64-${tag}.zip" }
        }
        "sing-box" {
            $upstream = "SagerNet/sing-box"
            $tag = Resolve-ReleaseTag $upstream "latest" $false $TagCache
            $asset = "sing-box-$($tag.TrimStart('v'))-windows-${Arch}.zip"
        }
        default { throw "Unsupported binary: $Name" }
    }
    if ($Name -in @("mihomo", "sing-box") -and (Test-Path -LiteralPath $DestExe -PathType Leaf)) {
        $installedVer = Get-InstalledCoreVersion $Name $DestExe
        if (Test-VersionTagMatch $installedVer $tag) {
            Write-Info "Core $Name is already up to date ($tag): $DestExe"
            return $DestExe
        }
    }
    $stageDir = Join-Path $WorkDir "stage_$Name"
    $zipPath = Join-Path $stageDir "${Name}.zip"
    $staged = Join-Path $WorkDir "${Name}.exe"
    New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
    Invoke-Download "https://github.com/${upstream}/releases/download/${tag}/${asset}" $zipPath
    Expand-BinaryFromZip $zipPath $Name $staged $asset
    return $staged
}

# --- File publishing ---
function Get-Sha256Hex([string]$FilePath) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $share = [System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete
        $stream = [System.IO.File]::Open($FilePath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, $share)
        try {
            return [System.BitConverter]::ToString($sha.ComputeHash($stream)).Replace("-", "")
        } finally {
            $stream.Dispose()
        }
    } finally {
        $sha.Dispose()
    }
}

function Test-FilesIdentical([string]$PathA, [string]$PathB) {
    if (-not (Test-Path -LiteralPath $PathA -PathType Leaf) -or -not (Test-Path -LiteralPath $PathB -PathType Leaf)) { return $false }
    if ((Get-Item -LiteralPath $PathA).Length -ne (Get-Item -LiteralPath $PathB).Length) { return $false }
    try {
        return (Get-Sha256Hex $PathA) -eq (Get-Sha256Hex $PathB)
    } catch [System.IO.IOException], [System.UnauthorizedAccessException] {
        return $false
    }
}

function Publish-File {
    param([Parameter(Mandatory = $true)][string]$Source, [Parameter(Mandatory = $true)][string]$Destination, [switch]$Backup)
    $srcPath = Resolve-NormalizedPath $Source
    $destPath = Resolve-NormalizedPath $Destination
    $destDir = Split-Path -Path $destPath -Parent
    $destName = Split-Path -Path $destPath -Leaf
    if (Test-Path -LiteralPath $destPath -PathType Container) {
        throw "Refusing to replace directory: $destPath"
    }
    if ($destDir -and -not (Test-Path -LiteralPath $destDir)) { New-Item -ItemType Directory -Path $destDir -Force | Out-Null }
    if (Test-FilesIdentical $srcPath $destPath) { return }
    if ($Backup -and (Test-Path -LiteralPath $destPath -PathType Leaf)) {
        $i = 1; while (Test-Path -LiteralPath "${destPath}.bak.$i") { $i++ }
        Copy-Item -LiteralPath $destPath -Destination "${destPath}.bak.$i" -Force
        Write-Info "Backed up: $destPath -> ${destPath}.bak.$i"
    }
    $tempPath = Join-Path $destDir ".${destName}.tmp"
    try {
        Copy-Item -LiteralPath $srcPath -Destination $tempPath -Force
        for ($attempt = 1; ; $attempt++) {
            try {
                Move-Item -LiteralPath $tempPath -Destination $destPath -Force -ErrorAction Stop
                break
            } catch [System.IO.IOException], [System.UnauthorizedAccessException] {
                if ($attempt -ge 10) { throw }
                Start-Sleep -Milliseconds 100
            }
        }
    } finally {
        if (Test-Path -LiteralPath $tempPath) { Remove-Item -LiteralPath $tempPath -Force -ErrorAction SilentlyContinue }
    }
}

function Try-ReplaceCoreBinaryPreStop([string]$Source, [string]$Destination, [string]$DisplacedPath) {
    $srcPath = Resolve-NormalizedPath $Source
    $destPath = Resolve-NormalizedPath $Destination
    $oldPath = Resolve-NormalizedPath $DisplacedPath
    $destDir = Split-Path -Path $destPath -Parent
    $destName = Split-Path -Path $destPath -Leaf
    if (Test-Path -LiteralPath $oldPath) {
        if (Test-Path -LiteralPath $oldPath -PathType Container) { return $false }
        try { Remove-Item -LiteralPath $oldPath -Force -ErrorAction Stop }
        catch { return $false }
    }
    $tempPath = Join-Path $destDir ".${destName}.tmp"
    try {
        Copy-Item -LiteralPath $srcPath -Destination $tempPath -Force -ErrorAction Stop
        try {
            Move-Item -LiteralPath $destPath -Destination $oldPath -Force -ErrorAction Stop
        } catch {
            return $false
        }
        try {
            Move-Item -LiteralPath $tempPath -Destination $destPath -Force -ErrorAction Stop
            return $true
        } catch {
            try { Move-Item -LiteralPath $oldPath -Destination $destPath -Force -ErrorAction Stop } catch { }
            return $false
        }
    } catch {
        return $false
    } finally {
        if (Test-Path -LiteralPath $tempPath) {
            Remove-Item -LiteralPath $tempPath -Force -ErrorAction SilentlyContinue
        }
    }
}

function Restore-DisplacedBinary([string]$TargetPath, [string]$DisplacedPath) {
    if (-not (Test-Path -LiteralPath $DisplacedPath -PathType Leaf)) { return }
    try {
        if (Test-Path -LiteralPath $TargetPath -PathType Leaf) {
            Remove-Item -LiteralPath $TargetPath -Force -ErrorAction Stop
        }
        Move-Item -LiteralPath $DisplacedPath -Destination $TargetPath -Force -ErrorAction Stop
    } catch {
        Write-Warn "Failed to roll back displaced binary ${DisplacedPath} -> ${TargetPath}: $($_.Exception.Message)"
    }
}

function Publish-ConfigFile {
    param(
        [Parameter(Mandatory = $true)][string]$Source,
        [Parameter(Mandatory = $true)][string]$Destination,
        [bool]$ResetConfig = $false
    )
    $destPath = Resolve-NormalizedPath $Destination
    if (-not $ResetConfig -and (Test-Path -LiteralPath $destPath)) {
        if (Test-Path -LiteralPath $destPath -PathType Container) {
            throw "Expected config file, found directory: $destPath"
        }
        Write-Info "Keep config: $destPath"
        return
    }
    Publish-File -Source $Source -Destination $destPath -Backup
}

function Seed-File([string]$Source, [string]$Destination) {
    if (-not (Test-Path -LiteralPath $Destination)) {
        Publish-File -Source $Source -Destination $Destination
    }
}

function Install-Binary([string]$Source, [string]$Destination, [switch]$LogInstalled, [switch]$SuppressKeepLog) {
    if ([string]::Equals($Source, $Destination, [StringComparison]::OrdinalIgnoreCase)) {
        if (-not $SuppressKeepLog) { Write-Info "Keep binary: $Destination" }
    } else {
        Publish-File -Source $Source -Destination $Destination
        if ($LogInstalled) { Write-Info "Installed: $Destination" }
    }
}

function Render-ConfigYaml([string]$InstallDir) {
    $mihomoDir = Join-Path $InstallDir "mihomo"
    $mihomoCfg = Join-Path $mihomoDir "config"
    $singboxDir = Join-Path $InstallDir "sing-box"
    $singboxCfg = Join-Path $singboxDir "config"
    @(
        "mihomo:"
        "  core:"
        "    config_dir: $(Format-YamlSingleQuoted $mihomoCfg)"
        "    bin_path: $(Format-YamlSingleQuoted (Join-Path $mihomoDir 'mihomo.exe'))"
        "    config_path: $(Format-YamlSingleQuoted (Join-Path $mihomoCfg 'config.yaml'))"
        "  core_service:"
        "    service_name: clashtui_mihomo"
        "sing-box:"
        "  core:"
        "    config_dir: $(Format-YamlSingleQuoted $singboxCfg)"
        "    bin_path: $(Format-YamlSingleQuoted (Join-Path $singboxDir 'sing-box.exe'))"
        "    config_path: $(Format-YamlSingleQuoted (Join-Path $singboxCfg 'config.json'))"
        "  core_service:"
        "    service_name: clashtui_singbox"
        "timeout: null"
    ) -join "`n"
}

# --- Install & Uninstall ---
function Install-UserConfig([string]$ContribDir, [string]$StagedConfig, [pscustomobject]$Opts) {
    $builtinScripts = @(
        "scripts/coresrvctrl/windows/service.ps1",
        "scripts/coresrvctrl/windows/sysproxy.ps1",
        "scripts/clipboard/copy.ps1",
        "scripts/files/open.ps1"
    )
    foreach ($rel in $builtinScripts) {
        Publish-File -Source (Join-Path $ContribDir $rel) -Destination (Join-Path $Opts.ConfigDir $rel) -Backup
    }
    Publish-ConfigFile -Source (Join-Path $ContribDir "scripts/windows.json") -Destination (Join-Path $Opts.ConfigDir "scripts.json") -ResetConfig ([bool]$Opts.ResetConfig)
    Publish-ConfigFile -Source $StagedConfig -Destination (Join-Path $Opts.ConfigDir "config.yaml") -ResetConfig ([bool]$Opts.ResetConfig)
}

function Install-CoreConfig([string]$CoreName, [string]$ContribDir, [pscustomobject]$Opts) {
    $ext = Get-CoreExtension $CoreName
    $overrideSrc = Join-Path $ContribDir "default_configs/$CoreName/core_override_config.$ext"
    $coreCfgDir = Join-Path $Opts.InstallDir "$CoreName\config"
    $userCoreDir = Join-Path $Opts.ConfigDir $CoreName
    New-Item -ItemType Directory -Path (Join-Path $userCoreDir "profiles") -Force | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $userCoreDir "templates") -Force | Out-Null

    Publish-ConfigFile -Source $overrideSrc -Destination (Join-Path $coreCfgDir "config.$ext") -ResetConfig ([bool]$Opts.ResetConfig)
    Publish-ConfigFile -Source $overrideSrc -Destination (Join-Path $userCoreDir "core_override_config.$ext") -ResetConfig ([bool]$Opts.ResetConfig)
    Seed-File (Join-Path $ContribDir "default_configs/template_proxy_providers.yaml") (Join-Path $userCoreDir "template_proxy_providers.yaml")
    if ($Opts.Templates -eq "yes") {
        foreach ($file in @(Get-ChildItem -LiteralPath (Join-Path $ContribDir "templates/$CoreName") -File)) {
            Seed-File $file.FullName (Join-Path $userCoreDir "templates\$($file.Name)")
        }
    }
}

function Install-CoreRuntime([string]$CoreName, [string]$StagedBin, [string]$WorkDir, [string]$ServiceScript, [pscustomobject]$Opts) {
    $coreDest = Resolve-NormalizedPath (Join-Path $Opts.InstallDir "$CoreName\${CoreName}.exe")
    $coreOld = "${coreDest}.old"
    $coreCfgDir = Join-Path $Opts.InstallDir "$CoreName\config"
    $keepCoreBin = [string]::Equals((Resolve-NormalizedPath $StagedBin), $coreDest, [StringComparison]::OrdinalIgnoreCase)
    $coreExists = Test-Path -LiteralPath $coreDest -PathType Leaf
    $coreChanged = (-not $keepCoreBin) -and ((-not $coreExists) -or (-not (Test-FilesIdentical $StagedBin $coreDest)))

    $lockedRuleTargets = @()
    $ruleWrites = @()
    $keptRules = @()
    if ($CoreName -eq "mihomo" -and $Opts.RulesDat -eq "yes") {
        foreach ($ruleFile in @("geoip.metadb", "GeoSite.dat")) {
            $stagedRule = Join-Path $WorkDir $ruleFile
            $destRule = Join-Path $coreCfgDir $ruleFile
            if (Test-Path -LiteralPath $stagedRule -PathType Leaf) {
                $ruleWrites += [pscustomobject]@{ Staged = $stagedRule; Dest = $destRule }
                if ((Test-Path -LiteralPath $destRule -PathType Leaf) -and -not (Test-FilesIdentical $stagedRule $destRule)) {
                    $lockedRuleTargets += $destRule
                }
            } else {
                $keptRules += $destRule
            }
        }
    }

    $needsServiceBounce = ($coreChanged -and $coreExists) -or ($lockedRuleTargets.Count -gt 0)
    $serviceName = Get-ServiceName $CoreName
    $svcStatus = if ($needsServiceBounce) { Get-CoreServiceStatus $serviceName } else { "missing" }
    $shouldStop = $svcStatus -notin @("missing", "Stopped")
    $shouldRestart = $svcStatus -notin @("missing", "Stopped", "StopPending")
    $serviceStopped = $false
    $displacedPreStop = $false
    $publishFailed = $false
    try {
        if ($coreChanged -and $coreExists) {
            $displacedPreStop = Try-ReplaceCoreBinaryPreStop $StagedBin $coreDest $coreOld
        }
        if ($shouldStop) {
            Write-Info "Stopping service: $serviceName"
            Invoke-CoreServiceOperation -Operation "stop" -ServiceName $serviceName -ServiceScript $ServiceScript -NoPrompt ([bool]$Opts.NoPrompt)
            $serviceStopped = $true
            if ($displacedPreStop) {
                Wait-FileWritable $coreOld $serviceName
            } elseif ($coreChanged -and $coreExists) {
                Wait-FileWritable $coreDest $serviceName
            }
            foreach ($lockedPath in $lockedRuleTargets) {
                Wait-FileWritable $lockedPath $serviceName
            }
        }
        if ($displacedPreStop) {
            Write-Info "Installed: $coreDest"
        } else {
            $alreadyLoggedUpToDate = $keepCoreBin -and $Opts.Upgrade -and (-not $Opts.NoCoreUpgrade)
            Install-Binary $StagedBin $coreDest -LogInstalled -SuppressKeepLog:$alreadyLoggedUpToDate
        }
        foreach ($rw in $ruleWrites) {
            Publish-File -Source $rw.Staged -Destination $rw.Dest
        }
        if ($displacedPreStop -and (Test-Path -LiteralPath $coreOld -PathType Leaf)) {
            Remove-Item -LiteralPath $coreOld -Force -ErrorAction SilentlyContinue
        }
    } catch {
        $publishFailed = $true
        if ($displacedPreStop) {
            Restore-DisplacedBinary $coreDest $coreOld
        }
        throw
    } finally {
        if ($serviceStopped -and $shouldRestart) {
            Write-Info "Starting service: $serviceName"
            try {
                Invoke-CoreServiceOperation -Operation "start" -ServiceName $serviceName -ServiceScript $ServiceScript -NoPrompt ([bool]$Opts.NoPrompt)
            } catch {
                if (-not $publishFailed) { throw }
                Write-Warn "Failed to restart service $serviceName after error: $($_.Exception.Message)"
            }
        }
    }
    foreach ($keptRule in $keptRules) {
        Write-Info "Keep rules-dat: $keptRule"
    }
}

function Write-InstallSummary([string]$ClashtuiDest, [pscustomobject]$Opts) {
    $configYamlDest = Join-Path $Opts.ConfigDir "config.yaml"
    if (-not $Opts.ResetConfig -and (Test-Path -LiteralPath $configYamlDest -PathType Leaf)) {
        $cfgCheck = Test-ConfigYamlInstallDir $Opts.ConfigDir $Opts.InstallDir
        if (-not $cfgCheck.Matches) {
            $escapedDir = $Opts.InstallDir -replace "'", "''"
            $resetHint = if ($Opts.InstallDirExplicit -or (Test-ExistingInstallAt $cfgCheck.ConflictPath)) {
                "-InstallDir '$escapedDir' -ResetConfig"
            } else {
                "-ResetConfig"
            }
            Write-Warn "Kept existing $configYamlDest (pass $resetHint to rewrite paths for $($Opts.InstallDir))"
        }
    }
    Write-Info "Installed: $ClashtuiDest"
    Write-Info "Config: $($Opts.ConfigDir)"
    $binDir = Join-Path $Opts.InstallDir "bin"
    if (-not (Test-DirInPath $binDir)) {
        $escapedBin = $binDir -replace "'", "''"
        Write-Info "Add '$binDir' to user PATH to run clashtui directly (run in PowerShell):"
        Write-Info "  `$b = '$escapedBin'; `$p = [Environment]::GetEnvironmentVariable('Path', 'User'); if ((`$p -split ';') -notcontains `$b) { [Environment]::SetEnvironmentVariable('Path', `"`$(if (`$p) { `"`$(`$p.TrimEnd(';'));`" })`$b`", 'User') }; `$env:Path += `";`$b`""
    }
    $anyServiceInstalled = $false
    $anyServiceRunning = $false
    foreach ($c in @("mihomo", "sing-box")) {
        try {
            $st = Get-CoreServiceStatus (Get-ServiceName $c)
            if ($st -ne "missing") { $anyServiceInstalled = $true }
            if ($st -eq "Running") { $anyServiceRunning = $true }
        } catch { }
    }
    if (-not $anyServiceInstalled) {
        Write-Info "Open CoreSrvCtl in ClashTui to install and start one core service (via nssm)."
    } elseif (-not $anyServiceRunning) {
        Write-Info "Open CoreSrvCtl in ClashTui to start one core service."
    }
}

function Install-Project([pscustomobject]$Opts, [pscustomobject]$Preflight, [string]$WorkDir) {
    $tagCache = @{}
    $cores = @(Get-SelectedCores $Opts.Core)

    # Phase 1: prepare and validate everything in $WorkDir before mutating target paths.
    $contribDir = Prepare-Contrib $Opts $Preflight $WorkDir $tagCache
    $binaries = @{}
    $clashtuiDest = Join-Path $Opts.InstallDir "bin\clashtui.exe"
    $binaries["clashtui"] = Prepare-Binary "clashtui" $clashtuiDest $Opts $Preflight.Arch $WorkDir $tagCache
    foreach ($core in $cores) {
        $binaries[$core] = Prepare-Binary $core (Join-Path $Opts.InstallDir "$core\${core}.exe") $Opts $Preflight.Arch $WorkDir $tagCache
    }
    if ($Opts.Core -ne "sing-box" -and $Opts.RulesDat -eq "yes") {
        $mihomoCfgDir = Join-Path $Opts.InstallDir "mihomo\config"
        foreach ($pair in @(@("geoip.metadb", "geoip.metadb"), @("geosite.dat", "GeoSite.dat"))) {
            $existingRule = Join-Path $mihomoCfgDir $pair[1]
            if ($Opts.Upgrade -or -not (Test-Path -LiteralPath $existingRule -PathType Leaf) -or (Get-Item -LiteralPath $existingRule).Length -le 0) {
                Invoke-Download "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/$($pair[0])" (Join-Path $WorkDir $pair[1])
            }
        }
    }
    $stagedConfig = Join-Path $WorkDir "config.yaml"
    [System.IO.File]::WriteAllText($stagedConfig, (Render-ConfigYaml $Opts.InstallDir) + "`n", (New-Object System.Text.UTF8Encoding $false))

    # Phase 2: publish prepared files into $InstallDir and $ConfigDir.
    Install-Binary $binaries["clashtui"] $clashtuiDest
    Install-UserConfig $contribDir $stagedConfig $Opts
    $serviceScriptSrc = Join-Path $contribDir "scripts\coresrvctrl\windows\service.ps1"
    foreach ($core in $cores) {
        Install-CoreConfig $core $contribDir $Opts
        Install-CoreRuntime $core $binaries[$core] $WorkDir $serviceScriptSrc $Opts
    }
    Write-InstallSummary $clashtuiDest $Opts
}

function Remove-CoreService([string]$ServiceName, [pscustomobject]$Opts) {
    $status = Get-CoreServiceStatus $ServiceName
    if ($status -eq "missing") { return }
    $isAdmin = Test-Administrator
    if ($Opts.NoPrompt -and -not $isAdmin) {
        throw "Service $ServiceName is installed; run PowerShell as Administrator to use -Uninstall -NoPrompt"
    }
    $serviceScript = Join-Path $Opts.ConfigDir "scripts\coresrvctrl\windows\service.ps1"
    if (Test-Path -LiteralPath $serviceScript -PathType Leaf) {
        Write-Info "Removing service via service.ps1: $ServiceName"
        Invoke-ServiceScript $serviceScript "uninstall" $ServiceName
        return
    }
    if (-not $isAdmin) {
        throw "Service $ServiceName is installed and $serviceScript was not found; run PowerShell as Administrator to remove it."
    }
    if ($status -ne "Stopped") {
        Write-Info "Stopping service: $ServiceName"
        Invoke-CoreServiceOperation -Operation "stop" -ServiceName $ServiceName -NoPrompt ([bool]$Opts.NoPrompt)
    }
    $nssm = Get-Command nssm.exe -CommandType Application -ErrorAction SilentlyContinue
    if ($nssm) {
        & $nssm.Source remove $ServiceName confirm
        if ($LASTEXITCODE -ne 0) { throw "nssm remove $ServiceName failed (exit code $LASTEXITCODE)" }
    } else {
        & sc.exe delete $ServiceName
        if ($LASTEXITCODE -ne 0) { throw "sc.exe delete $ServiceName failed (exit code $LASTEXITCODE)" }
    }
}

function Uninstall-Project([pscustomobject]$Opts) {
    $cores = @(Get-SelectedCores $Opts.Core)
    foreach ($core in $cores) { Remove-CoreService (Get-ServiceName $core) $Opts }
    foreach ($core in $cores) {
        $coreExe = Join-Path $Opts.InstallDir "$core\${core}.exe"
        if (Test-Path -LiteralPath $coreExe -PathType Leaf) {
            Remove-Item -LiteralPath $coreExe -Force
            Write-Info "Removed: $coreExe"
        }
        $coreOld = "${coreExe}.old"
        if (Test-Path -LiteralPath $coreOld -PathType Leaf) {
            Remove-Item -LiteralPath $coreOld -Force -ErrorAction SilentlyContinue
        }
    }
    $mihomoLeft = Test-Path -LiteralPath (Join-Path $Opts.InstallDir "mihomo\mihomo.exe") -PathType Leaf
    $singboxLeft = Test-Path -LiteralPath (Join-Path $Opts.InstallDir "sing-box\sing-box.exe") -PathType Leaf
    if ($Opts.Core -eq "all" -or (-not $mihomoLeft -and -not $singboxLeft)) {
        $clashtuiExe = Join-Path $Opts.InstallDir "bin\clashtui.exe"
        if (Test-Path -LiteralPath $clashtuiExe -PathType Leaf) {
            Remove-Item -LiteralPath $clashtuiExe -Force
            Write-Info "Removed: $clashtuiExe"
        }
        foreach ($stagingRel in @(".staging", ".staging.lock")) {
            $stagingPath = Join-Path $Opts.InstallDir $stagingRel
            if (Test-Path -LiteralPath $stagingPath) {
                Remove-Item -LiteralPath $stagingPath -Recurse -Force -ErrorAction SilentlyContinue
            }
        }
    }
    Write-Info "Uninstalled $($Opts.Core) in $($Opts.InstallDir); configs, backups, and logs are preserved."
}

function Enter-InstallStaging([string]$InstallDir) {
    $lockPath = Join-Path $InstallDir ".staging.lock"
    $workDir = Join-Path $InstallDir ".staging"
    try {
        $lockStream = [System.IO.File]::Open(
            $lockPath,
            [System.IO.FileMode]::OpenOrCreate,
            [System.IO.FileAccess]::ReadWrite,
            [System.IO.FileShare]::None
        )
    } catch {
        throw "Another ClashTui install or upgrade is currently running in $InstallDir (could not lock $lockPath)."
    }
    try {
        if (Test-Path -LiteralPath $workDir) {
            Remove-Item -LiteralPath $workDir -Recurse -Force -ErrorAction Stop
        }
        New-Item -ItemType Directory -Path $workDir -Force -ErrorAction Stop | Out-Null
    } catch {
        $lockStream.Dispose()
        Remove-Item -LiteralPath $lockPath -Force -ErrorAction SilentlyContinue
        throw
    }
    return [pscustomobject]@{
        WorkDir    = $workDir
        LockPath   = $lockPath
        LockStream = $lockStream
    }
}

function Exit-InstallStaging([pscustomobject]$Staging) {
    if ($null -eq $Staging) { return }
    if ($Staging.WorkDir -and (Test-Path -LiteralPath $Staging.WorkDir)) {
        Remove-Item -LiteralPath $Staging.WorkDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($null -ne $Staging.LockStream) {
        try { $Staging.LockStream.Dispose() } catch { }
    }
    if ($Staging.LockPath -and (Test-Path -LiteralPath $Staging.LockPath)) {
        Remove-Item -LiteralPath $Staging.LockPath -Force -ErrorAction SilentlyContinue
    }
}

# --- Entrypoint ---
function Assert-ValidOptions([pscustomobject]$Opts, [string[]]$ExtraArgs) {
    if ($ExtraArgs -and $ExtraArgs.Count -gt 0) { throw "Unknown option: $($ExtraArgs[0]) (use -Help or --help for usage)" }
    if ($Opts.Repo -notmatch '^[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+$') { throw "Invalid -Repo: expected OWNER/REPO" }
    if ($Opts.Version -notmatch '^[a-zA-Z0-9][a-zA-Z0-9._+-]*$') { throw "Invalid -Version: expected a release tag or latest" }
    if ($Opts.Prerelease -and $Opts.Version -ne "latest") { throw "Cannot combine -Prerelease with -Version" }
    if ($Opts.NoCoreUpgrade -and -not $Opts.Upgrade) { throw "-NoCoreUpgrade requires -Upgrade" }
    if ($Opts.ResetConfig -and $Opts.Action -eq "uninstall") { throw "Cannot combine -ResetConfig with -Uninstall" }
    if ($Opts.InstallDirExplicit) {
        $err = Get-InstallDirError $Opts.InstallDir
        if ($err) { throw $err }
    }
    if ($Opts.Action -eq "install" -and $Opts.ContribDirSet) {
        $null = Resolve-LocalContribDir $Opts.ContribDir $true $Opts.ScriptRoot $Opts.Version $Opts.Prerelease
    }
}

function Invoke-Installer {
    [CmdletBinding(PositionalBinding = $false)]
    param(
        [string]$InstallDir = "",
        [ValidateSet("mihomo", "sing-box", "all")][string]$Core = "all",
        [ValidateSet("yes", "no")][string]$Templates = "yes",
        [ValidateSet("yes", "no")][string]$RulesDat = "yes",
        [string]$ContribDir = "",
        [string]$Repo = "JohanChane/clashtui",
        [string]$Version = "latest",
        [switch]$Prerelease,
        [switch]$Upgrade,
        [switch]$NoCoreUpgrade,
        [switch]$ResetConfig,
        [Alias("u")][switch]$Uninstall,
        [Alias("Yes", "y")][switch]$NoPrompt,
        [Alias("h")][switch]$Help,
        [Parameter(DontShow = $true)][string[]]$UnboundArgs = @()
    )

    if ($Help.IsPresent -or ($UnboundArgs -and ($UnboundArgs | Where-Object { $_ -in @("--help", "-h", "-help", "/?", "-?") }))) {
        Show-Help
        return
    }
    $opts = [pscustomobject]@{
        Action             = if ($Uninstall.IsPresent) { "uninstall" } else { "install" }
        InstallDir         = if ($PSBoundParameters.ContainsKey('InstallDir')) { $InstallDir } else { Get-DefaultInstallDir }
        InstallDirExplicit = $PSBoundParameters.ContainsKey('InstallDir')
        InstallDirSet      = $PSBoundParameters.ContainsKey('InstallDir')
        ConfigDir          = Get-ConfigDir
        Core               = $Core.ToLowerInvariant()
        CoreSet            = $PSBoundParameters.ContainsKey('Core')
        Templates          = $Templates.ToLowerInvariant()
        TemplatesSet       = $PSBoundParameters.ContainsKey('Templates')
        RulesDat           = $RulesDat.ToLowerInvariant()
        RulesDatSet        = $PSBoundParameters.ContainsKey('RulesDat')
        Repo               = $Repo
        Version            = $Version
        Prerelease         = $Prerelease.IsPresent
        Upgrade            = $Upgrade.IsPresent
        NoCoreUpgrade      = $NoCoreUpgrade.IsPresent
        ResetConfig        = $ResetConfig.IsPresent
        NoPrompt           = $NoPrompt.IsPresent
        ContribDir         = $ContribDir
        ContribDirSet      = $PSBoundParameters.ContainsKey('ContribDir')
        ScriptRoot         = $script:InstallerRoot
    }
    try {
        try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }
        Assert-ValidOptions $opts $UnboundArgs
        if (-not (Resolve-Choices $opts)) { return }
        $opts.InstallDir = Resolve-NormalizedPath $opts.InstallDir
        $preflight = Invoke-Preflight $opts
        if ($opts.Action -eq "uninstall") {
            Uninstall-Project $opts
            return
        }
        $staging = Enter-InstallStaging $opts.InstallDir
        try { Install-Project $opts $preflight $staging.WorkDir }
        finally { Exit-InstallStaging $staging }
    } catch {
        Write-ErrorLog $_.Exception.Message
        exit 1
    }
}

if ($MyInvocation.InvocationName -ne '.') {
    $forward = @{} + $PSBoundParameters
    [void]$forward.Remove('RemainingArgs')
    if ($null -ne $RemainingArgs -and $RemainingArgs.Count -gt 0) {
        $forward['UnboundArgs'] = [string[]]@($RemainingArgs)
    }
    Invoke-Installer @forward
}
