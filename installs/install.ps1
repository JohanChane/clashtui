<#
.SYNOPSIS
    ClashTui install script for Windows
.DESCRIPTION
    Downloads and installs clashtui binaries, core binaries (mihomo, sing-box),
    and default configuration files on Windows. Does NOT manage Windows services
    (use ClashTui's CoreSrvCtl for that).
    Without options, prompts interactively using the defaults below.
.PARAMETER InstallDir
    Installation directory for binaries (default: %LOCALAPPDATA%\ClashTui) [interactive]
.PARAMETER Core
    Core type to install: mihomo, sing-box, or all (default: all) [interactive]
.PARAMETER Templates
    Install templates for selected cores: yes or no (default: yes) [interactive]
.PARAMETER RulesDat
    Download mihomo GeoIP/GeoSite data: yes or no (default: yes) [interactive]
.PARAMETER ContribDir
    Use this local contrib directory (relative or absolute)
.PARAMETER Repo
    GitHub repository for clashtui and contrib (default: JohanChane/clashtui)
.PARAMETER Version
    Release tag for downloads (default: latest)
.PARAMETER Upgrade
    Overwrite existing ClashTui and core binaries
.PARAMETER NoPrompt
    Use defaults without asking (aliases: -Yes, -y)
.PARAMETER Help
    Show help message
.EXAMPLE
    .\installs\install.ps1
.EXAMPLE
    .\installs\install.ps1 -NoPrompt
.EXAMPLE
    .\installs\install.ps1 -Upgrade -NoPrompt
.EXAMPLE
    .\installs\install.ps1 -InstallDir "C:\Tools\ClashTui" -Version v0.3.2
.EXAMPLE
    .\installs\install.ps1 -Core mihomo -Templates yes -RulesDat no
.EXAMPLE
    .\installs\install.ps1 -ContribDir .\contrib -NoPrompt
#>

[CmdletBinding(PositionalBinding = $false)]
param(
    [string]$InstallDir = "",
    [ValidateSet("mihomo", "sing-box", "all")]
    [string]$Core = "all",
    [ValidateSet("yes", "no")]
    [string]$Templates = "yes",
    [ValidateSet("yes", "no")]
    [string]$RulesDat = "yes",
    [string]$ContribDir = "",
    [string]$Repo = "JohanChane/clashtui",
    [string]$Version = "latest",
    [switch]$Upgrade,
    [Alias("Yes", "y")]
    [switch]$NoPrompt,
    [Alias("h")]
    [switch]$Help,
    [Parameter(DontShow = $true, ValueFromRemainingArguments = $true)]
    [string[]]$RemainingArgs
)

$ErrorActionPreference = "Stop"

$script:BOUND_PARAMS = @{} + $PSBoundParameters
$script:SCRIPT_ROOT = $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    $localAppData = if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        $env:LOCALAPPDATA
    } else {
        Join-Path $env:USERPROFILE "AppData\Local"
    }
    $script:InstallDir = Join-Path $localAppData "ClashTui"
}

# --- Constants ---
$MIHOMO_UPSTREAM = "MetaCubeX/mihomo"
$SINGBOX_UPSTREAM = "SagerNet/sing-box"
$script:RELEASE_CACHE = @{}
$script:WORK_DIR = $null
$script:RELEASE_TAG = $null

# --- Logging ---
function Write-Info {
    param([string]$Message)
    Write-Host "[INFO] $Message" -ForegroundColor Green
}

function Write-Warn {
    param([string]$Message)
    Write-Host "[WARN] $Message" -ForegroundColor Yellow
}

function Write-ErrorLog {
    param([string]$Message)
    Write-Host "[ERROR] $Message" -ForegroundColor Red
}

# --- Help ---
function Show-Help {
    @'
Usage: .\installs\install.ps1 [OPTIONS]

Install ClashTui, proxy cores (mihomo, sing-box), and default configs on Windows.
Does NOT manage Windows services (use ClashTui's CoreSrvCtl for that).
Without options, ask for choices using the defaults below.

  -Help, -h, --help          Show help
  -NoPrompt, -Yes, -y        Use defaults without asking
  -Upgrade                   Overwrite existing ClashTui and core binaries
  -ContribDir PATH           Use this contrib directory (relative or absolute)
  -Repo OWNER/REPO           Download repository (default: JohanChane/clashtui)
  -Version TAG               Release tag for downloads (default: latest)

  -InstallDir PATH           Install directory (default: %LOCALAPPDATA%\ClashTui) [interactive]
                             Must not be under Program Files
  -Core TYPE                 mihomo, sing-box, all (default: all) [interactive]
  -Templates yes|no          Install templates for selected cores (default: yes) [interactive]
  -RulesDat yes|no           Download mihomo GeoIP/GeoSite data (default: yes) [interactive]

Environment variables:
  CLASHTUI_CONFIG_DIR        Override config directory (default: %APPDATA%\clashtui)
  GITHUB_TOKEN               Optional GitHub token for release API requests

[interactive]: Prompt when applicable unless supplied or -NoPrompt is used.

Examples:
  .\installs\install.ps1                                     # Interactive install
  .\installs\install.ps1 -NoPrompt                           # Install with defaults
  .\installs\install.ps1 -Upgrade -NoPrompt                  # Upgrade existing binaries
  .\installs\install.ps1 -Version v0.3.2 -NoPrompt           # Install specific release tag
  .\installs\install.ps1 -InstallDir "C:\My Tools\ClashTui"  # Custom install directory
  .\installs\install.ps1 -ContribDir .\contrib               # Use local contrib resources
'@
}

function Test-HelpRequested {
    if ($Help) { return $true }
    if ($RemainingArgs) {
        foreach ($arg in $RemainingArgs) {
            if ($arg -in @("--help", "-h", "-help", "/?", "-?")) {
                return $true
            }
        }
    }
    return $false
}

# --- Interactive prompts ---
function Test-InteractiveTerminal {
    try {
        if ([Console]::IsInputRedirected) { return $false }
    } catch {
        return $false
    }
    return $true
}

function Read-PromptLine {
    param([string]$Prompt)

    if (-not (Test-InteractiveTerminal)) {
        Write-ErrorLog "Interactive mode requires a terminal. Use -NoPrompt to accept defaults."
        exit 1
    }

    try {
        $line = Read-Host $Prompt
    } catch {
        Write-ErrorLog "Interactive mode requires a terminal. Use -NoPrompt to accept defaults."
        exit 1
    }

    if ($null -eq $line) {
        Write-ErrorLog "Input ended before a choice was made"
        exit 1
    }
    return $line
}

function Read-Choice {
    param(
        [string]$Label,
        [string]$Default,
        [string[]]$Choices
    )

    $choicesDisplay = $Choices -join "/"
    $isYesNo = ($Choices.Count -eq 2 -and ($Choices -contains "yes") -and ($Choices -contains "no"))

    while ($true) {
        $answer = (Read-PromptLine "$Label ($choicesDisplay) [$Default]").Trim()
        if ([string]::IsNullOrEmpty($answer)) {
            $answer = $Default
        }
        $normalized = $answer.ToLowerInvariant()
        if ($isYesNo) {
            if ($normalized -eq "y") { $normalized = "yes" }
            elseif ($normalized -eq "n") { $normalized = "no" }
        }
        if ($Choices -contains $normalized) {
            return $normalized
        }
        Write-Warn "Choose one of: $choicesDisplay"
    }
}

function Read-InstallDir {
    param([string]$Default)

    while ($true) {
        $answer = (Read-PromptLine "Install directory [$Default]").Trim()
        if ([string]::IsNullOrEmpty($answer)) {
            $answer = $Default
        }
        $err = Get-InstallDirError $answer
        if (-not $err) {
            return $answer
        }
        Write-Warn $err
    }
}

function Resolve-Choices {
    if ($NoPrompt) { return }

    if (-not $BOUND_PARAMS.ContainsKey('InstallDir')) {
        $script:InstallDir = Read-InstallDir $InstallDir
    }
    if (-not $BOUND_PARAMS.ContainsKey('Core')) {
        $script:Core = Read-Choice "Cores" $Core @("all", "mihomo", "sing-box")
    }
    if (-not $BOUND_PARAMS.ContainsKey('Templates')) {
        $script:Templates = Read-Choice "Install templates" $Templates @("yes", "no")
    }
    if ($Core -ne "sing-box" -and -not $BOUND_PARAMS.ContainsKey('RulesDat')) {
        $script:RulesDat = Read-Choice "Download mihomo rules-dat" $RulesDat @("yes", "no")
    }
}

# --- Validation ---
function Get-InstallDirError {
    param([string]$Path)

    if ([string]::IsNullOrWhiteSpace($Path)) {
        return "InstallDir must not be empty"
    }

    # Normalize path for comparison
    $normalized = $null
    $resolved = Resolve-Path -LiteralPath $Path -ErrorAction SilentlyContinue
    if ($resolved) {
        $normalized = $resolved.ProviderPath
    } else {
        try {
            $normalized = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
        } catch {
            $normalized = $Path
        }
    }

    $restricted = @(
        [System.Environment]::GetFolderPath('ProgramFiles'),
        [System.Environment]::GetFolderPath('ProgramFilesX86')
    )

    $normalizedTrim = $normalized.TrimEnd('\', '/')
    foreach ($r in $restricted) {
        if ([string]::IsNullOrEmpty($r)) { continue }
        $rTrim = $r.TrimEnd('\', '/')
        if ($normalizedTrim.Equals($rTrim, [StringComparison]::OrdinalIgnoreCase) -or
            $normalizedTrim.StartsWith("$rTrim\", [StringComparison]::OrdinalIgnoreCase) -or
            $normalizedTrim.StartsWith("$rTrim/", [StringComparison]::OrdinalIgnoreCase)) {
            return "InstallDir must not be under a restricted directory: $r. Use a writable directory such as %LOCALAPPDATA%\ClashTui"
        }
    }

    return $null
}

function Test-ValidInstallDir {
    param([string]$Path)

    $err = Get-InstallDirError $Path
    if ($err) {
        Write-ErrorLog $err
        exit 1
    }

    # Check write permission
    try {
        $parent = Split-Path $Path -Parent
        if ($parent -and -not (Test-Path -LiteralPath $parent)) {
            New-Item -ItemType Directory -Path $parent -Force -ErrorAction Stop | Out-Null
        }
        $testFile = Join-Path $Path ".clashtui_write_test"
        New-Item -ItemType Directory -Path $Path -Force -ErrorAction Stop | Out-Null
        [System.IO.File]::WriteAllText($testFile, "test")
        Remove-Item -LiteralPath $testFile -Force -ErrorAction SilentlyContinue
    } catch {
        Write-ErrorLog "Cannot write to $Path. Run as Administrator or choose a different directory."
        exit 1
    }
}

# --- Detection ---
function Get-Architecture {
    $arch = [System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture
    switch ($arch) {
        'X64'  { return "amd64" }
        'Arm64' { return "arm64" }
        default { return "unsupported" }
    }
}

function Get-OS {
    if ([System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT) {
        return "windows"
    }
    return "unsupported"
}

function Get-GithubHeaders {
    $headers = @{}
    if (-not [string]::IsNullOrWhiteSpace($env:GITHUB_TOKEN)) {
        $headers["Authorization"] = "Bearer $($env:GITHUB_TOKEN)"
    }
    return $headers
}

function Get-GithubRelease {
    param(
        [string]$RepoName,
        [string]$TargetVersion = "latest"
    )

    $cacheKey = "${RepoName}@${TargetVersion}"
    if ($script:RELEASE_CACHE.ContainsKey($cacheKey)) {
        return $script:RELEASE_CACHE[$cacheKey]
    }

    $url = if ($TargetVersion -eq "latest") {
        "https://api.github.com/repos/${RepoName}/releases/latest"
    } else {
        "https://api.github.com/repos/${RepoName}/releases/tags/${TargetVersion}"
    }
    $headers = Get-GithubHeaders
    $response = if ($headers.Count -gt 0) {
        Invoke-RestMethod -Uri $url -Headers $headers -UseBasicParsing
    } else {
        Invoke-RestMethod -Uri $url -UseBasicParsing
    }
    $script:RELEASE_CACHE[$cacheKey] = $response
    return $response
}

function Resolve-ReleaseTag {
    if (-not [string]::IsNullOrWhiteSpace($script:RELEASE_TAG)) {
        return $script:RELEASE_TAG
    }
    if ($Version -ne "latest") {
        $script:RELEASE_TAG = $Version
        return $script:RELEASE_TAG
    }
    $release = Get-GithubRelease -RepoName $Repo -TargetVersion "latest"
    if ([string]::IsNullOrWhiteSpace($release.tag_name) -or $release.tag_name -notmatch '^[a-zA-Z0-9][a-zA-Z0-9._+-]*$') {
        Write-ErrorLog "Cannot determine latest release tag for $Repo"
        exit 1
    }
    $script:RELEASE_TAG = $release.tag_name
    return $script:RELEASE_TAG
}

# --- Resolve paths ---
function Resolve-LocalContribDir {
    param([string]$ExplicitDir)

    $directory = $null
    if ($BOUND_PARAMS.ContainsKey('ContribDir') -or -not [string]::IsNullOrEmpty($ExplicitDir)) {
        if ([string]::IsNullOrWhiteSpace($ExplicitDir)) {
            Write-ErrorLog "-ContribDir requires a non-empty path"
            exit 1
        }
        if (-not (Test-Path -LiteralPath $ExplicitDir -PathType Container)) {
            Write-ErrorLog "Cannot access contrib directory: $ExplicitDir"
            exit 1
        }
        $directory = (Resolve-Path -LiteralPath $ExplicitDir).ProviderPath
    } elseif (-not [string]::IsNullOrEmpty($SCRIPT_ROOT)) {
        $contribLocal = Join-Path $SCRIPT_ROOT "contrib"
        if (Test-Path -LiteralPath $contribLocal -PathType Container) {
            $directory = (Resolve-Path -LiteralPath $contribLocal).ProviderPath
        } else {
            $parentDir = Split-Path $SCRIPT_ROOT -Parent
            if (-not [string]::IsNullOrEmpty($parentDir)) {
                $contribParent = Join-Path $parentDir "contrib"
                if (Test-Path -LiteralPath $contribParent -PathType Container) {
                    $directory = (Resolve-Path -LiteralPath $contribParent).ProviderPath
                }
            }
        }
    }

    if ($directory) {
        foreach ($subdir in @("scripts", "default_configs", "templates")) {
            $subPath = Join-Path $directory $subdir
            if (-not (Test-Path -LiteralPath $subPath -PathType Container)) {
                Write-ErrorLog "Incomplete contrib resources: $directory (missing $subdir/)"
                exit 1
            }
        }
    }

    return $directory
}

function Test-ValidContrib {
    param(
        [string]$Directory,
        [string]$CoreType,
        [string]$InstallTemplates
    )

    $requiredFiles = @(
        "default_configs/default_keymap.yaml",
        "default_configs/default_theme.yaml",
        "default_configs/template_proxy_providers.yaml",
        "scripts/coresrvctrl/windows/service.ps1",
        "scripts/coresrvctrl/windows/sysproxy.ps1",
        "scripts/windows.json",
        "scripts/clipboard/copy.ps1",
        "scripts/files/open.ps1"
    )

    if ($CoreType -eq "mihomo" -or $CoreType -eq "all") {
        $requiredFiles += "default_configs/mihomo/core_override_config.yaml"
    }
    if ($CoreType -eq "sing-box" -or $CoreType -eq "all") {
        $requiredFiles += "default_configs/sing-box/core_override_config.json"
    }

    foreach ($rel in $requiredFiles) {
        $full = Join-Path $Directory $rel
        if (-not (Test-Path -LiteralPath $full -PathType Leaf) -or (Get-Item -LiteralPath $full).Length -le 0) {
            Write-ErrorLog "Missing contrib resource: $rel"
            exit 1
        }
    }

    if ($InstallTemplates -eq "yes") {
        if ($CoreType -eq "mihomo" -or $CoreType -eq "all") {
            $tplDir = Join-Path $Directory "templates/mihomo"
            if (-not (Test-Path -LiteralPath $tplDir -PathType Container)) {
                Write-ErrorLog "Missing contrib templates: mihomo"
                exit 1
            }
        }
        if ($CoreType -eq "sing-box" -or $CoreType -eq "all") {
            $tplDir = Join-Path $Directory "templates/sing-box"
            if (-not (Test-Path -LiteralPath $tplDir -PathType Container)) {
                Write-ErrorLog "Missing contrib templates: sing-box"
                exit 1
            }
        }
    }
}

function Prepare-ReleaseContrib {
    $tag = Resolve-ReleaseTag
    $tarCmd = Get-Command tar.exe -CommandType Application -ErrorAction SilentlyContinue
    if (-not $tarCmd) {
        $tarCmd = Get-Command tar -ErrorAction SilentlyContinue
    }
    if ($tarCmd) {
        $archivePath = Join-Path $script:WORK_DIR "contrib.tar.gz"
        $extractDir = Join-Path $script:WORK_DIR "resources"
        $archiveUrl = "https://github.com/${Repo}/releases/download/${tag}/contrib.tar.gz"
        try {
            Write-Info "Downloading contrib archive ($tag): $archiveUrl"
            Save-RemoteFile -Uri $archiveUrl -Destination $archivePath
            New-Item -ItemType Directory -Path $extractDir -Force | Out-Null
            & $tarCmd.Source -xzf $archivePath -C $extractDir
            if ($LASTEXITCODE -eq 0) {
                $extracted = Join-Path $extractDir "contrib"
                if (Test-Path -LiteralPath $extracted -PathType Container) {
                    Test-ValidContrib $extracted $Core $Templates
                    return $extracted
                }
            }
        } catch {
            Write-Warn "Could not download/extract contrib.tar.gz for $tag; falling back to tagged raw files."
        }
    }
    return $null
}

function Resolve-Paths {
    $resolvedInstall = Resolve-Path -LiteralPath $InstallDir -ErrorAction SilentlyContinue
    if ($resolvedInstall) {
        $script:InstallDir = $resolvedInstall.ProviderPath
    }

    $script:INSTALL_DIR = $InstallDir
    $script:INSTALL_DIR_MIHOMO = Join-Path $InstallDir "mihomo"
    $script:INSTALL_DIR_SINGBOX = Join-Path $InstallDir "sing-box"
    $script:MIHOMO_CONFIG_DIR = Join-Path $INSTALL_DIR_MIHOMO "config"
    $script:SINGBOX_CONFIG_DIR = Join-Path $INSTALL_DIR_SINGBOX "config"
    $script:INSTALL_BIN = Join-Path $InstallDir "bin"

    $script:CLASHTUI_CONFIG_DIR = if (-not [string]::IsNullOrWhiteSpace($env:CLASHTUI_CONFIG_DIR)) {
        $env:CLASHTUI_CONFIG_DIR
    } else {
        Join-Path $env:APPDATA "clashtui"
    }
    $script:MIHOMO_USER_CONFIG_DIR = Join-Path $CLASHTUI_CONFIG_DIR "mihomo"
    $script:SINGBOX_USER_CONFIG_DIR = Join-Path $CLASHTUI_CONFIG_DIR "sing-box"

    $localContrib = Resolve-LocalContribDir $ContribDir
    if ($localContrib) {
        $script:CONTRIB_SOURCE = "local"
        $script:CONTRIB_DIR = $localContrib
        Write-Info "Use local resources: $CONTRIB_DIR"
        Test-ValidContrib $CONTRIB_DIR $Core $Templates
    } else {
        $tag = Resolve-ReleaseTag
        $releaseContrib = Prepare-ReleaseContrib
        if ($releaseContrib) {
            $script:CONTRIB_SOURCE = "local"
            $script:CONTRIB_DIR = $releaseContrib
            Write-Info "Use release contrib ($tag): $CONTRIB_DIR"
        } else {
            $script:CONTRIB_SOURCE = "remote"
            $script:CONTRIB_DIR = $null
            $script:CONTRIB_URL_PREFIX = "https://raw.githubusercontent.com/${Repo}/${tag}/contrib"
        }
    }
}

# --- Helper: atomic file replace and remote download ---
function Move-FileReplacing {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Source,
        [Parameter(Mandatory = $true)]
        [string]$Destination
    )

    $srcPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Source)
    $destPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)

    # .NET Core / PowerShell 7+ supports File.Move(src, dst, overwrite), which
    # calls MoveFileExW(..., MOVEFILE_REPLACE_EXISTING) and can atomically replace
    # files with an active read-only data mapping (e.g. mihomo's geoip.metadb).
    $moveWithOverwrite = [System.IO.File].GetMethod('Move', [type[]]@([string], [string], [bool]))
    if ($null -ne $moveWithOverwrite) {
        [System.IO.File]::Move($srcPath, $destPath, $true)
        return
    }

    # Windows PowerShell 5.1 (.NET Framework) lacks the 3-arg File.Move overload,
    # and Move-Item -Force deletes the target first (which fails on mapped files).
    if (-not ('ClashTuiInstallerWin32File' -as [type])) {
        Add-Type -TypeDefinition @'
using System.Runtime.InteropServices;

public static class ClashTuiInstallerWin32File {
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern bool MoveFileEx(string lpExistingFileName, string lpNewFileName, int dwFlags);
}
'@
    }

    # MOVEFILE_REPLACE_EXISTING (0x1) | MOVEFILE_COPY_ALLOWED (0x2)
    if (-not [ClashTuiInstallerWin32File]::MoveFileEx($srcPath, $destPath, 3)) {
        $win32Error = [System.Runtime.InteropServices.Marshal]::GetLastWin32Error()
        throw (New-Object System.ComponentModel.Win32Exception($win32Error))
    }
}

function Test-FilesIdentical {
    param(
        [string]$PathA,
        [string]$PathB
    )
    if (-not (Test-Path -LiteralPath $PathA -PathType Leaf) -or -not (Test-Path -LiteralPath $PathB -PathType Leaf)) {
        return $false
    }
    $a = [System.IO.File]::ReadAllBytes($PathA)
    $b = [System.IO.File]::ReadAllBytes($PathB)
    if ($a.Length -ne $b.Length) { return $false }
    for ($i = 0; $i -lt $a.Length; $i++) {
        if ($a[$i] -ne $b[$i]) { return $false }
    }
    return $true
}

function Backup-File {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return }
    $i = 1
    while (Test-Path -LiteralPath "${Path}.bak.$i") { $i++ }
    Copy-Item -LiteralPath $Path -Destination "${Path}.bak.$i" -Force
    Write-Info "Backed up: $Path -> ${Path}.bak.$i"
}

function Publish-File {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Source,
        [Parameter(Mandatory = $true)]
        [string]$Destination,
        [switch]$Backup
    )

    $srcPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Source)
    $destPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
    $destDir = Split-Path -Path $destPath -Parent
    $destName = Split-Path -Path $destPath -Leaf
    if (-not [string]::IsNullOrEmpty($destDir) -and -not (Test-Path -LiteralPath $destDir)) {
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
    }

    if (Test-FilesIdentical -PathA $srcPath -PathB $destPath) {
        return
    }
    if ($Backup) {
        Backup-File $destPath
    }

    $tempPath = Join-Path $destDir (".{0}.tmp.{1}" -f $destName, [guid]::NewGuid().ToString("N"))
    try {
        Copy-Item -LiteralPath $srcPath -Destination $tempPath -Force
        Move-FileReplacing -Source $tempPath -Destination $destPath
    } finally {
        if (Test-Path -LiteralPath $tempPath) {
            Remove-Item -LiteralPath $tempPath -Force -ErrorAction SilentlyContinue
        }
    }
}

function Publish-TextFile {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Content,
        [Parameter(Mandatory = $true)]
        [string]$Destination,
        [switch]$Backup
    )

    $destPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
    $destDir = Split-Path -Path $destPath -Parent
    $destName = Split-Path -Path $destPath -Leaf
    if (-not [string]::IsNullOrEmpty($destDir) -and -not (Test-Path -LiteralPath $destDir)) {
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
    }

    $tempPath = Join-Path $destDir (".{0}.tmp.{1}" -f $destName, [guid]::NewGuid().ToString("N"))
    try {
        $utf8NoBom = New-Object System.Text.UTF8Encoding $false
        [System.IO.File]::WriteAllText($tempPath, $Content, $utf8NoBom)
        if (Test-FilesIdentical -PathA $tempPath -PathB $destPath) {
            return
        }
        if ($Backup) {
            Backup-File $destPath
        }
        Move-FileReplacing -Source $tempPath -Destination $destPath
    } finally {
        if (Test-Path -LiteralPath $tempPath) {
            Remove-Item -LiteralPath $tempPath -Force -ErrorAction SilentlyContinue
        }
    }
}

function Save-RemoteFile {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Uri,
        [Parameter(Mandatory = $true)]
        [string]$Destination
    )

    $destPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
    $destDir = Split-Path -Path $destPath -Parent
    $destName = Split-Path -Path $destPath -Leaf
    if (-not [string]::IsNullOrEmpty($destDir) -and -not (Test-Path -LiteralPath $destDir)) {
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
    }

    # Stage in the same directory so Move-FileReplacing stays on the same volume
    # and never truncates the existing file on download failure or mmap conflict.
    $tempPath = Join-Path $destDir (".{0}.tmp.{1}" -f $destName, [guid]::NewGuid().ToString("N"))
    try {
        try {
            Invoke-WebRequest -Uri $Uri -OutFile $tempPath -UseBasicParsing
        } catch {
            Write-ErrorLog "Failed to download: $Uri"
            throw
        }

        try {
            Move-FileReplacing -Source $tempPath -Destination $destPath
        } catch {
            Write-ErrorLog "Failed to replace $destPath (it may be in use by a running process). Stop the core service and retry."
            throw
        }
    } finally {
        if (Test-Path -LiteralPath $tempPath) {
            Remove-Item -LiteralPath $tempPath -Force -ErrorAction SilentlyContinue
        }
    }
}

# --- Helper: copy contrib (local or remote) ---
function Copy-Contrib {
    param(
        [string]$RelativePath,
        [string]$Destination,
        [switch]$Backup
    )

    if ($CONTRIB_SOURCE -eq "local") {
        $src = Join-Path $CONTRIB_DIR $RelativePath
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
            Write-ErrorLog "Missing contrib resource: $RelativePath (in $CONTRIB_DIR)"
            exit 1
        }
        Publish-File -Source $src -Destination $Destination -Backup:$Backup
        return
    }

    $stageFile = Join-Path $script:WORK_DIR ("remote_" + [guid]::NewGuid().ToString("N"))
    try {
        $remoteUrl = "${CONTRIB_URL_PREFIX}/${RelativePath}"
        Save-RemoteFile -Uri $remoteUrl -Destination $stageFile
        Publish-File -Source $stageFile -Destination $Destination -Backup:$Backup
    } finally {
        if (Test-Path -LiteralPath $stageFile) {
            Remove-Item -LiteralPath $stageFile -Force -ErrorAction SilentlyContinue
        }
    }
}

function Get-CommandPath {
    param([string]$Name)
    $cmd = Get-Command $Name -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    return $null
}

function Resolve-BinaryPath {
    param([string]$Name)
    $source = Get-CommandPath $Name
    if (-not $source) { return $null }
    $real = & scoop which $Name 2>$null | Select-Object -First 1
    if ($real -and (Test-Path $real.Trim())) {
        return $real.Trim()
    }
    return $source
}

function Format-YamlSingleQuoted {
    param([string]$Value)
    return "'" + ($Value -replace "'", "''") + "'"
}

# --- Binary download ---
function Find-AssetUrl {
    param(
        [object]$Release,
        [string[]]$NamePatterns
    )
    foreach ($pattern in $NamePatterns) {
        foreach ($asset in $Release.assets) {
            if ($asset.name -like $pattern) {
                return $asset.browser_download_url
            }
        }
    }
    return $null
}

function Install-Binary {
    param(
        [string]$Name,
        [string]$DestDir,
        [string]$UpstreamRepo,
        [string]$TargetVersion = "latest",
        [bool]$PreferCompatible = $false,
        [bool]$ForceUpgrade = $false
    )

    $exeName = "${Name}.exe"
    $destExe = Join-Path $DestDir $exeName
    Write-Info "Installing ${Name}..."

    if (-not $ForceUpgrade -and (Test-Path -LiteralPath $destExe)) {
        Write-Info "$Name already exists at $destExe, skipping (use -Upgrade to replace)"
        return
    }

    if (-not $ForceUpgrade) {
        $existing = Resolve-BinaryPath $exeName
        if ($existing) {
            Write-Info "Found $Name in PATH: $existing, copying..."
            New-Item -ItemType Directory -Path $DestDir -Force | Out-Null
            Publish-File -Source $existing -Destination $destExe
            Write-Info "Copied $Name to: $destExe"
            return
        }
    }

    $arch = Get-Architecture
    $os = Get-OS
    if ($arch -eq "unsupported" -or $os -eq "unsupported") {
        Write-ErrorLog "Unsupported architecture or OS"
        exit 1
    }

    $patterns = if ($arch -eq "amd64") {
        if ($PreferCompatible) {
            @("*windows*amd64*compatible*", "*windows*amd64*", "*windows*x86_64*")
        } else {
            @("*windows*amd64*", "*windows*x86_64*")
        }
    } else {
        @("*windows*arm64*", "*windows*aarch64*")
    }

    $release = Get-GithubRelease -RepoName $UpstreamRepo -TargetVersion $TargetVersion
    $tag = $release.tag_name
    $assetUrl = Find-AssetUrl $release $patterns
    if (-not $assetUrl) {
        Write-ErrorLog "Could not find $Name release asset for Windows $arch ($TargetVersion)"
        exit 1
    }

    Write-Info "Detected: OS=$os, Arch=$arch, Version=$tag"
    Write-Info "Downloading: $assetUrl"

    $tempDir = Join-Path $script:WORK_DIR ("bin_${Name}_" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $tempDir -Force | Out-Null
    $zipPath = Join-Path $tempDir "${Name}.zip"

    try {
        Invoke-WebRequest -Uri $assetUrl -OutFile $zipPath -UseBasicParsing
        Expand-Archive -Path $zipPath -DestinationPath $tempDir -Force

        $binary = Get-ChildItem -Path $tempDir -Recurse -Filter "*${Name}*.exe" -Name | Select-Object -First 1
        if (-not $binary) {
            Write-ErrorLog "Could not find $exeName in the downloaded archive"
            exit 1
        }
        New-Item -ItemType Directory -Path $DestDir -Force | Out-Null
        Publish-File -Source (Join-Path $tempDir $binary) -Destination $destExe
        Write-Info "Successfully installed $Name to: $destExe"
    } finally {
        Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# --- Service commands: Windows uses scripts/windows.json ---
function New-ServiceScripts {
    $stage = Join-Path $CLASHTUI_CONFIG_DIR (".service-scripts." + [guid]::NewGuid())
    $target = Join-Path $CLASHTUI_CONFIG_DIR "scripts/coresrvctrl/windows"
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    try {
        # Download all inputs before publishing the configuration.
        Copy-Contrib "scripts/coresrvctrl/windows/service.ps1" (Join-Path $stage "service.ps1")
        Copy-Contrib "scripts/coresrvctrl/windows/sysproxy.ps1" (Join-Path $stage "sysproxy.ps1")
        Copy-Contrib "scripts/windows.json" (Join-Path $stage "scripts.json")
        Copy-Contrib "scripts/clipboard/copy.ps1" (Join-Path $stage "copy.ps1")
        Copy-Contrib "scripts/files/open.ps1" (Join-Path $stage "open.ps1")

        Publish-File -Source (Join-Path $stage "service.ps1") -Destination (Join-Path $target "service.ps1")
        Publish-File -Source (Join-Path $stage "sysproxy.ps1") -Destination (Join-Path $target "sysproxy.ps1")
        Publish-File -Source (Join-Path $stage "copy.ps1") -Destination (Join-Path $CLASHTUI_CONFIG_DIR "scripts/clipboard/copy.ps1")
        Publish-File -Source (Join-Path $stage "open.ps1") -Destination (Join-Path $CLASHTUI_CONFIG_DIR "scripts/files/open.ps1")
        Publish-File -Source (Join-Path $stage "scripts.json") -Destination (Join-Path $CLASHTUI_CONFIG_DIR "scripts.json") -Backup
    } finally {
        Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
    Write-Info "Service scripts installed: $CLASHTUI_CONFIG_DIR/scripts.json (windows)"
}

# --- Config generation ---
function New-ClashTuiConfig {
    param([string]$CoreType)
    Write-Info "Creating clashtui config..."

    New-Item -ItemType Directory -Path $CLASHTUI_CONFIG_DIR -Force | Out-Null

    # Copy default configs
    Copy-Contrib "default_configs/default_keymap.yaml" (Join-Path $CLASHTUI_CONFIG_DIR "default_keymap.yaml")
    Copy-Contrib "default_configs/default_theme.yaml" (Join-Path $CLASHTUI_CONFIG_DIR "default_theme.yaml")
    Write-Info "Copied default configs to: $CLASHTUI_CONFIG_DIR"

    # Generate config.yaml
    $configPath = Join-Path $CLASHTUI_CONFIG_DIR "config.yaml"
    $mihomoBin = Format-YamlSingleQuoted (Join-Path $INSTALL_DIR_MIHOMO "mihomo.exe")
    $mihomoCfgDir = Format-YamlSingleQuoted $MIHOMO_CONFIG_DIR
    $mihomoCfgPath = Format-YamlSingleQuoted (Join-Path $MIHOMO_CONFIG_DIR "config.yaml")
    $singboxBin = Format-YamlSingleQuoted (Join-Path $INSTALL_DIR_SINGBOX "sing-box.exe")
    $singboxCfgDir = Format-YamlSingleQuoted $SINGBOX_CONFIG_DIR
    $singboxCfgPath = Format-YamlSingleQuoted (Join-Path $SINGBOX_CONFIG_DIR "config.json")

    $configContent = @"
mihomo:
  core:
    config_dir: ${mihomoCfgDir}
    bin_path: ${mihomoBin}
    config_path: ${mihomoCfgPath}
  core_service:
    service_name: clashtui_mihomo
singbox:
  core:
    bin_path: ${singboxBin}
    config_dir: ${singboxCfgDir}
    config_path: ${singboxCfgPath}
  core_service:
    service_name: clashtui_singbox
timeout:
"@

    Publish-TextFile -Content $configContent -Destination $configPath -Backup
    Write-Info "Config written to: $configPath"
    New-ServiceScripts

    # Create directories and template_proxy_providers.yaml
    $userDirs = @()
    if ($CoreType -eq "mihomo" -or $CoreType -eq "all") { $userDirs += $MIHOMO_USER_CONFIG_DIR }
    if ($CoreType -eq "sing-box" -or $CoreType -eq "all") { $userDirs += $SINGBOX_USER_CONFIG_DIR }
    foreach ($dir in $userDirs) {
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
        New-Item -ItemType Directory -Path (Join-Path $dir "profiles") -Force | Out-Null
        New-Item -ItemType Directory -Path (Join-Path $dir "templates") -Force | Out-Null

        $tppPath = Join-Path $dir "template_proxy_providers.yaml"
        if (-not (Test-Path -LiteralPath $tppPath)) {
            Copy-Contrib "default_configs/template_proxy_providers.yaml" $tppPath
        }
    }
}

# --- Core config creation ---
function New-CoreConfigs {
    param([string]$CoreType)
    Write-Info "Creating core config files..."

    if ($CoreType -eq "mihomo" -or $CoreType -eq "all") {
        New-Item -ItemType Directory -Path $MIHOMO_CONFIG_DIR -Force | Out-Null

        $cfgSrc = "default_configs/mihomo/core_override_config.yaml"
        Copy-Contrib $cfgSrc (Join-Path $MIHOMO_CONFIG_DIR "config.yaml") -Backup
        Write-Info "Mihomo core config written to: $MIHOMO_CONFIG_DIR/config.yaml"

        New-Item -ItemType Directory -Path $MIHOMO_USER_CONFIG_DIR -Force | Out-Null
        Copy-Contrib $cfgSrc (Join-Path $MIHOMO_USER_CONFIG_DIR "core_override_config.yaml") -Backup
        Write-Info "Mihomo core override written to: $MIHOMO_USER_CONFIG_DIR/core_override_config.yaml"
    }

    if ($CoreType -eq "sing-box" -or $CoreType -eq "all") {
        New-Item -ItemType Directory -Path $SINGBOX_CONFIG_DIR -Force | Out-Null

        $cfgSrc = "default_configs/sing-box/core_override_config.json"
        Copy-Contrib $cfgSrc (Join-Path $SINGBOX_CONFIG_DIR "config.json") -Backup
        Write-Info "Sing-box core config written to: $SINGBOX_CONFIG_DIR/config.json"

        New-Item -ItemType Directory -Path $SINGBOX_USER_CONFIG_DIR -Force | Out-Null
        Copy-Contrib $cfgSrc (Join-Path $SINGBOX_USER_CONFIG_DIR "core_override_config.json") -Backup
        Write-Info "Sing-box core override written to: $SINGBOX_USER_CONFIG_DIR/core_override_config.json"
    }
}

# --- Optional downloads ---
function Install-CoreTemplates {
    param([string]$CoreName)

    $destDir = if ($CoreName -eq "mihomo") {
        Join-Path $MIHOMO_USER_CONFIG_DIR "templates"
    } else {
        Join-Path $SINGBOX_USER_CONFIG_DIR "templates"
    }
    New-Item -ItemType Directory -Path $destDir -Force | Out-Null

    if ($CONTRIB_SOURCE -eq "local") {
        $srcDir = Join-Path $CONTRIB_DIR "templates/$CoreName"
        $files = @(Get-ChildItem -LiteralPath $srcDir -File)
        foreach ($file in $files) {
            Publish-File -Source $file.FullName -Destination (Join-Path $destDir $file.Name)
        }
        return
    }

    $remoteTemplates = if ($CoreName -eq "mihomo") {
        @(
            "common_tpl.yaml",
            "generic_tpl.yaml",
            "generic_tpl_with_all.yaml",
            "generic_tpl_with_filter.yaml",
            "generic_tpl_with_ruleset.yaml"
        )
    } else {
        @(
            "v1.12-tun_common_tpl.json",
            "v1.12-tun_bypass.json"
        )
    }

    foreach ($tpl in $remoteTemplates) {
        Copy-Contrib "templates/$CoreName/$tpl" (Join-Path $destDir $tpl)
    }
}

function Invoke-OptionalDownloads {
    if ($Core -eq "mihomo" -or $Core -eq "all") {
        if ($Templates -eq "yes") {
            Write-Info "Installing mihomo templates..."
            Install-CoreTemplates "mihomo"
        }

        if ($RulesDat -eq "yes") {
            Write-Info "Downloading rules-dat..."
            Save-RemoteFile -Uri "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.metadb" -Destination (Join-Path $MIHOMO_CONFIG_DIR "geoip.metadb")
            Save-RemoteFile -Uri "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat" -Destination (Join-Path $MIHOMO_CONFIG_DIR "GeoSite.dat")
        }
    }

    if ($Core -eq "sing-box" -or $Core -eq "all") {
        if ($Templates -eq "yes") {
            Write-Info "Installing sing-box templates..."
            Install-CoreTemplates "sing-box"
        }
    }
}

# --- Main ---
function Main {
    if (Test-HelpRequested) {
        Show-Help
        return
    }

    if ($RemainingArgs -and $RemainingArgs.Count -gt 0) {
        Write-ErrorLog "Unknown option: $($RemainingArgs[0]) (use -Help or --help for usage)"
        exit 1
    }

    if ((Get-OS) -ne "windows") {
        Write-ErrorLog "This script is for Windows only. Use the bash install script for Linux/macOS."
        exit 1
    }

    $script:Core = $Core.ToLowerInvariant()
    $script:Templates = $Templates.ToLowerInvariant()
    $script:RulesDat = $RulesDat.ToLowerInvariant()

    if ($Repo -notmatch '^[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+$') {
        Write-ErrorLog "Invalid -Repo: expected OWNER/REPO"
        exit 1
    }
    if ($Version -notmatch '^[a-zA-Z0-9][a-zA-Z0-9._+-]*$') {
        Write-ErrorLog "Invalid -Version: expected a release tag or latest"
        exit 1
    }

    if ($BOUND_PARAMS.ContainsKey('ContribDir')) {
        $null = Resolve-LocalContribDir $ContribDir
    }
    if ($BOUND_PARAMS.ContainsKey('InstallDir')) {
        $dirErr = Get-InstallDirError $InstallDir
        if ($dirErr) {
            Write-ErrorLog $dirErr
            exit 1
        }
    }

    Resolve-Choices
    Test-ValidInstallDir $InstallDir

    $script:WORK_DIR = Join-Path $env:TEMP ("clashtui_install_" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $script:WORK_DIR -Force | Out-Null

    try {
        Resolve-Paths

        Write-Info "Install directory: $InstallDir"
        Write-Info "Core type: $Core"
        Write-Info "Templates: $Templates"
        if ($Core -ne "sing-box") {
            Write-Info "Rules-dat: $RulesDat"
        }
        if ($CONTRIB_SOURCE -ne "local" -or $script:RELEASE_TAG) {
            Write-Info "Repo: $Repo"
            Write-Info "Version: $Version"
        }

        # Create necessary directories
        if ($Core -eq "mihomo" -or $Core -eq "all") {
            New-Item -ItemType Directory -Path $MIHOMO_CONFIG_DIR -Force | Out-Null
        }
        if ($Core -eq "sing-box" -or $Core -eq "all") {
            New-Item -ItemType Directory -Path $SINGBOX_CONFIG_DIR -Force | Out-Null
        }
        New-Item -ItemType Directory -Path $CLASHTUI_CONFIG_DIR -Force | Out-Null

        $upgradeCores = $Upgrade.IsPresent
        $upgradeClashTui = $Upgrade.IsPresent -or ($Version -ne "latest")

        # Install cores
        if ($Core -eq "mihomo" -or $Core -eq "all") {
            Install-Binary -Name "mihomo" -DestDir $INSTALL_DIR_MIHOMO -UpstreamRepo $MIHOMO_UPSTREAM -PreferCompatible $true -ForceUpgrade $upgradeCores
        }
        if ($Core -eq "sing-box" -or $Core -eq "all") {
            Install-Binary -Name "sing-box" -DestDir $INSTALL_DIR_SINGBOX -UpstreamRepo $SINGBOX_UPSTREAM -ForceUpgrade $upgradeCores
        }

        # Install clashtui (binary + config)
        Install-Binary -Name "clashtui" -DestDir $INSTALL_BIN -UpstreamRepo $Repo -TargetVersion $Version -ForceUpgrade $upgradeClashTui
        New-ClashTuiConfig $Core

        # Create core configs
        New-CoreConfigs $Core

        # Optional downloads
        Invoke-OptionalDownloads

        Write-Info "Installed cores: $Core"
        Write-Info "Clashtui binary: $INSTALL_BIN/clashtui.exe"
        Write-Info "Clashtui config: $CLASHTUI_CONFIG_DIR"
        Write-Info "Service commands: $CLASHTUI_CONFIG_DIR/scripts.json"
        Write-Info "Core configs written to core config directories"
        Write-Info "Install directory: $InstallDir"
        Write-Info "Use ClashTui's CoreSrvCtl to manage core services (install/start/stop via nssm)."
    } finally {
        if ($script:WORK_DIR -and (Test-Path -LiteralPath $script:WORK_DIR)) {
            Remove-Item -LiteralPath $script:WORK_DIR -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

# Only execute Main when run directly (not dot-sourced)
if ($MyInvocation.InvocationName -ne '.') {
    Main
}
