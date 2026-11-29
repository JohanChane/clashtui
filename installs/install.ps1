<#
.SYNOPSIS
    ClashTui install script for Windows
.DESCRIPTION
    Downloads and installs clashtui binaries, core binaries (mihomo, sing-box),
    and default configuration files on Windows. Does NOT manage Windows services
    (use ClashTui's CoreSrvCtl for that).
    Without options, prompts interactively using the defaults below.
.PARAMETER InstallDir
    Installation directory for binaries (default: D:\ClashTui) [interactive]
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
.PARAMETER Branch
    Branch for remote contrib resources (default: main)
.PARAMETER NoPrompt
    Use defaults without asking (aliases: -Yes, -y)
.PARAMETER Help
    Show help message
.EXAMPLE
    .\installs\install.ps1
.EXAMPLE
    .\installs\install.ps1 -NoPrompt
.EXAMPLE
    .\installs\install.ps1 -InstallDir "D:\MyTools\ClashTui"
.EXAMPLE
    .\installs\install.ps1 -Core mihomo -Templates yes -RulesDat no
.EXAMPLE
    .\installs\install.ps1 -ContribDir .\contrib -NoPrompt
#>

[CmdletBinding(PositionalBinding = $false)]
param(
    [string]$InstallDir = "D:\ClashTui",
    [ValidateSet("mihomo", "sing-box", "all")]
    [string]$Core = "all",
    [ValidateSet("yes", "no")]
    [string]$Templates = "yes",
    [ValidateSet("yes", "no")]
    [string]$RulesDat = "yes",
    [string]$ContribDir = "",
    [string]$Repo = "JohanChane/clashtui",
    [string]$Branch = "main",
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

# --- Constants ---
$MIHOMO_UPSTREAM = "MetaCubeX/mihomo"
$SINGBOX_UPSTREAM = "SagerNet/sing-box"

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
  -ContribDir PATH           Use this contrib directory (relative or absolute)
  -Repo OWNER/REPO           Download repository (default: JohanChane/clashtui)
  -Branch NAME               Branch for remote contrib resources (default: main)

  -InstallDir PATH           Install directory (default: D:\ClashTui) [interactive]
                             Must not contain spaces or be under Program Files
  -Core TYPE                 mihomo, sing-box, all (default: all) [interactive]
  -Templates yes|no          Install templates for selected cores (default: yes) [interactive]
  -RulesDat yes|no           Download mihomo GeoIP/GeoSite data (default: yes) [interactive]

[interactive]: Prompt when applicable unless supplied or -NoPrompt is used.

Examples:
  .\installs\install.ps1                                     # Interactive install
  .\installs\install.ps1 -NoPrompt                           # Install with defaults
  .\installs\install.ps1 -InstallDir "D:\MyTools\ClashTui"   # Custom install directory
  .\installs\install.ps1 -Core mihomo -NoPrompt              # Install mihomo only with defaults
  .\installs\install.ps1 -ContribDir .\contrib               # Use local contrib resources

  # Remote install
  iex "& {$(irm https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/installs/install.ps1)} -Core mihomo"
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

    if ($Path -match '\s') {
        return "InstallDir must not contain spaces: $Path"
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

    if ($normalized -match '\s') {
        return "InstallDir must not contain spaces: $normalized"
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
            return "InstallDir must not be under a restricted directory: $r. Use a non-system directory like D:\ClashTui"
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
        "scripts/coresrvctrl/windows/service.ps1",
        "scripts/coresrvctrl/windows/sysproxy.ps1",
        "scripts/coresrvctrl/windows/system.json",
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

    $script:CLASHTUI_CONFIG_DIR = Join-Path $env:APPDATA "clashtui"
    $script:MIHOMO_USER_CONFIG_DIR = Join-Path $CLASHTUI_CONFIG_DIR "mihomo"
    $script:SINGBOX_USER_CONFIG_DIR = Join-Path $CLASHTUI_CONFIG_DIR "sing-box"

    $localContrib = Resolve-LocalContribDir $ContribDir
    if ($localContrib) {
        $script:CONTRIB_SOURCE = "local"
        $script:CONTRIB_DIR = $localContrib
        Write-Info "Use local resources: $CONTRIB_DIR"
        Test-ValidContrib $CONTRIB_DIR $Core $Templates
    } else {
        $script:CONTRIB_SOURCE = "remote"
        $script:CONTRIB_DIR = $null
    }

    $script:CONTRIB_URL_PREFIX = "https://raw.githubusercontent.com/${Repo}/refs/heads/${Branch}/contrib"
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
        [string]$Destination
    )

    if ($CONTRIB_SOURCE -eq "local") {
        $src = Join-Path $CONTRIB_DIR $RelativePath
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
            Write-ErrorLog "Missing contrib resource: $RelativePath (in $CONTRIB_DIR)"
            exit 1
        }
        Copy-Item -LiteralPath $src -Destination $Destination -Force
        return
    }

    $remoteUrl = "${CONTRIB_URL_PREFIX}/${RelativePath}"
    Save-RemoteFile -Uri $remoteUrl -Destination $Destination
}

# --- Backup ---
function Backup-Dir {
    param([string]$Path)
    if (-not (Test-Path $Path)) { return }
    $i = 1
    while (Test-Path "${Path}_$i") { $i++ }
    Copy-Item -Recurse $Path "${Path}_$i"
    Write-Info "Backed up directory: $Path -> ${Path}_$i"
}

function Backup-File {
    param([string]$Path)
    if (-not (Test-Path $Path)) { return }
    $i = 1
    while (Test-Path "${Path}_$i") { $i++ }
    Move-Item $Path "${Path}_$i" -Force
    Write-Info "Backed up: $Path -> ${Path}_$i"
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

# --- Binary download ---
function Get-LatestGithubRelease {
    param([string]$Repo)
    $url = "https://api.github.com/repos/${Repo}/releases/latest"
    $response = Invoke-RestMethod -Uri $url -UseBasicParsing
    return $response
}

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

function Install-Mihomo {
    $destDir = $INSTALL_DIR_MIHOMO
    $destExe = Join-Path $destDir "mihomo.exe"
    Write-Info "Installing mihomo..."

    # Already installed at destination — skip
    if (Test-Path $destExe) {
        Write-Info "mihomo already exists at $destExe, skipping"
        return
    }

    # Found in PATH — copy
    $existing = Resolve-BinaryPath "mihomo.exe"
    if ($existing) {
        Write-Info "Found mihomo in PATH: $existing, copying..."
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
        Copy-Item $existing $destExe -Force
        Write-Info "Copied mihomo to: $destExe"
        return
    }

    # Not found — download
    $arch = Get-Architecture
    $os = Get-OS

    if ($arch -eq "unsupported" -or $os -eq "unsupported") {
        Write-ErrorLog "Unsupported architecture or OS"
        exit 1
    }

    $release = Get-LatestGithubRelease $MIHOMO_UPSTREAM
    $version = $release.tag_name
    $assetUrl = Find-AssetUrl $release @(
        "*windows*amd64*compatible*",
        "*windows*amd64*",
        "*windows*x86_64*"
    )

    if (-not $assetUrl) {
        Write-ErrorLog "Could not find mihomo release asset for Windows amd64"
        exit 1
    }

    Write-Info "Detected: OS=$os, Arch=$arch, Version=$version"
    Write-Info "Downloading: $assetUrl"

    $tempDir = Join-Path $env:TEMP "clashtui_mihomo_$(Get-Random)"
    New-Item -ItemType Directory -Path $tempDir -Force | Out-Null
    $zipPath = Join-Path $tempDir "mihomo.zip"

    try {
        Invoke-WebRequest -Uri $assetUrl -OutFile $zipPath -UseBasicParsing
        Expand-Archive -Path $zipPath -DestinationPath $tempDir -Force

        $binary = Get-ChildItem -Path $tempDir -Recurse -Filter "*mihomo*.exe" -Name | Select-Object -First 1
        if (-not $binary) {
            Write-ErrorLog "Could not find mihomo.exe in the downloaded archive"
            exit 1
        }
        $binaryPath = Join-Path $tempDir $binary

        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
        Copy-Item $binaryPath $destExe -Force
        Write-Info "Successfully installed mihomo to: $destExe"
    } finally {
        Remove-Item $tempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

function Install-SingBox {
    $destDir = $INSTALL_DIR_SINGBOX
    $destExe = Join-Path $destDir "sing-box.exe"
    Write-Info "Installing sing-box..."

    # Already installed at destination — skip
    if (Test-Path $destExe) {
        Write-Info "sing-box already exists at $destExe, skipping"
        return
    }

    # Found in PATH — copy
    $existing = Resolve-BinaryPath "sing-box.exe"
    if ($existing) {
        Write-Info "Found sing-box in PATH: $existing, copying..."
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
        Copy-Item $existing $destExe -Force
        Write-Info "Copied sing-box to: $destExe"
        return
    }

    # Not found — download
    $arch = Get-Architecture
    $os = Get-OS

    if ($arch -eq "unsupported" -or $os -eq "unsupported") {
        Write-ErrorLog "Unsupported architecture or OS"
        exit 1
    }

    $release = Get-LatestGithubRelease $SINGBOX_UPSTREAM
    $version = $release.tag_name
    $assetUrl = Find-AssetUrl $release @(
        "*windows*amd64*",
        "*windows*x86_64*"
    )

    if (-not $assetUrl) {
        Write-ErrorLog "Could not find sing-box release asset for Windows amd64"
        exit 1
    }

    Write-Info "Detected: OS=$os, Arch=$arch, Version=$version"
    Write-Info "Downloading: $assetUrl"

    $tempDir = Join-Path $env:TEMP "clashtui_singbox_$(Get-Random)"
    New-Item -ItemType Directory -Path $tempDir -Force | Out-Null
    $zipPath = Join-Path $tempDir "sing-box.zip"

    try {
        Invoke-WebRequest -Uri $assetUrl -OutFile $zipPath -UseBasicParsing
        Expand-Archive -Path $zipPath -DestinationPath $tempDir -Force

        $binary = Get-ChildItem -Path $tempDir -Recurse -Filter "*sing-box*.exe" -Name | Select-Object -First 1
        if (-not $binary) {
            Write-ErrorLog "Could not find sing-box.exe in the downloaded archive"
            exit 1
        }
        $binaryPath = Join-Path $tempDir $binary

        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
        Copy-Item $binaryPath $destExe -Force
        Write-Info "Successfully installed sing-box to: $destExe"
    } finally {
        Remove-Item $tempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

function Install-ClashTui {
    param([string]$CoreType)
    $destDir = $INSTALL_BIN
    $destExe = Join-Path $destDir "clashtui.exe"
    Write-Info "Installing clashtui..."

    # Already installed at destination — skip
    if (Test-Path $destExe) {
        Write-Info "clashtui already exists at $destExe, skipping"
        New-ClashTuiConfig $CoreType
        return
    }

    # Found in PATH — copy
    $existing = Resolve-BinaryPath "clashtui.exe"
    if ($existing) {
        Write-Info "Found clashtui in PATH: $existing, copying..."
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
        Copy-Item $existing $destExe -Force
        Write-Info "Copied clashtui to: $destExe"
        New-ClashTuiConfig $CoreType
        return
    }

    # Not found — download
    $arch = Get-Architecture
    $os = Get-OS

    if ($arch -eq "unsupported" -or $os -eq "unsupported") {
        Write-ErrorLog "Unsupported architecture or OS"
        exit 1
    }

    $release = Get-LatestGithubRelease $Repo
    $version = $release.tag_name
    $assetUrl = Find-AssetUrl $release @("*windows*amd64*", "*windows*x86_64*")

    if (-not $assetUrl) {
        Write-ErrorLog "Could not find clashtui release asset for Windows amd64"
        exit 1
    }

    Write-Info "Detected: OS=$os, Arch=$arch, Version=$version"
    Write-Info "Downloading: $assetUrl"

    $tempDir = Join-Path $env:TEMP "clashtui_$(Get-Random)"
    New-Item -ItemType Directory -Path $tempDir -Force | Out-Null
    $zipPath = Join-Path $tempDir "clashtui.zip"

    try {
        Invoke-WebRequest -Uri $assetUrl -OutFile $zipPath -UseBasicParsing
        Expand-Archive -Path $zipPath -DestinationPath $tempDir -Force

        $binary = Get-ChildItem -Path $tempDir -Recurse -Filter "*clashtui*.exe" -Name | Select-Object -First 1
        if (-not $binary) {
            Write-ErrorLog "Could not find clashtui.exe in the downloaded archive"
            exit 1
        }
        $binaryPath = Join-Path $tempDir $binary

        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
        Copy-Item $binaryPath $destExe -Force
        Write-Info "Successfully installed clashtui to: $destExe"
    } finally {
        Remove-Item $tempDir -Recurse -Force -ErrorAction SilentlyContinue
    }

    New-ClashTuiConfig $CoreType
}

# --- Service commands: Windows uses the system-scope NSSM template ---
function New-ServiceScripts {
    $stage = Join-Path $CLASHTUI_CONFIG_DIR (".service-scripts." + [guid]::NewGuid())
    $target = Join-Path $CLASHTUI_CONFIG_DIR "scripts/coresrvctrl/windows"
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    try {
        # Download all inputs before publishing the configuration.
        Copy-Contrib "scripts/coresrvctrl/windows/service.ps1" (Join-Path $stage "service.ps1")
        Copy-Contrib "scripts/coresrvctrl/windows/sysproxy.ps1" (Join-Path $stage "sysproxy.ps1")
        Copy-Contrib "scripts/coresrvctrl/windows/system.json" (Join-Path $stage "scripts.json")
        Copy-Contrib "scripts/clipboard/copy.ps1" (Join-Path $stage "copy.ps1")
        Copy-Contrib "scripts/files/open.ps1" (Join-Path $stage "open.ps1")
        New-Item -ItemType Directory -Path $target -Force | Out-Null
        $filesDir = Join-Path $CLASHTUI_CONFIG_DIR "scripts/files"
        New-Item -ItemType Directory -Path $filesDir -Force | Out-Null
        $clipboardDir = Join-Path $CLASHTUI_CONFIG_DIR "scripts/clipboard"
        New-Item -ItemType Directory -Path $clipboardDir -Force | Out-Null
        Move-Item (Join-Path $stage "service.ps1") (Join-Path $target "service.ps1") -Force
        Move-Item (Join-Path $stage "sysproxy.ps1") (Join-Path $target "sysproxy.ps1") -Force
        Move-Item (Join-Path $stage "copy.ps1") (Join-Path $clipboardDir "copy.ps1") -Force
        Move-Item (Join-Path $stage "open.ps1") (Join-Path $filesDir "open.ps1") -Force
        Move-Item (Join-Path $stage "scripts.json") (Join-Path $CLASHTUI_CONFIG_DIR "scripts.json") -Force
    } finally {
        Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
    Write-Info "Service scripts installed: $CLASHTUI_CONFIG_DIR/scripts.json (windows/system)"
}

# --- Config generation ---
function New-ClashTuiConfig {
    param([string]$CoreType)
    Write-Info "Creating clashtui config..."

    Backup-Dir $CLASHTUI_CONFIG_DIR
    New-Item -ItemType Directory -Path $CLASHTUI_CONFIG_DIR -Force | Out-Null

    # Copy default configs
    Copy-Contrib "default_configs/default_keymap.yaml" (Join-Path $CLASHTUI_CONFIG_DIR "default_keymap.yaml")
    Copy-Contrib "default_configs/default_theme.yaml" (Join-Path $CLASHTUI_CONFIG_DIR "default_theme.yaml")
    Write-Info "Copied default configs to: $CLASHTUI_CONFIG_DIR"

    # Generate config.yaml
    $configPath = Join-Path $CLASHTUI_CONFIG_DIR "config.yaml"

    $mihomoBinDir = ($INSTALL_DIR_MIHOMO -replace '\\', '/')
    $singboxBinDir = ($INSTALL_DIR_SINGBOX -replace '\\', '/')
    $mihomoCfgDir = ($MIHOMO_CONFIG_DIR -replace '\\', '/')
    $singboxCfgDir = ($SINGBOX_CONFIG_DIR -replace '\\', '/')

    $configContent = @"
mihomo:
  core:
    config_dir: ${mihomoCfgDir}
    bin_path: ${mihomoBinDir}/mihomo.exe
    config_path: ${mihomoCfgDir}/config.yaml
  core_service:
    service_name: clashtui_mihomo
singbox:
  core:
    bin_path: ${singboxBinDir}/sing-box.exe
    config_dir: ${singboxCfgDir}
    config_path: ${singboxCfgDir}/config.json
  core_service:
    service_name: clashtui_singbox
timeout:
"@

    $utf8NoBom = New-Object System.Text.UTF8Encoding $false
    [System.IO.File]::WriteAllText($configPath, $configContent, $utf8NoBom)
    Write-Info "Config written to: $configPath"
    New-ServiceScripts

    # Create directories and template_proxy_providers.yaml
    $tppContent = @'
# Define proxy-provider subscription URLs here, organized by group.
# In templates use ${PPG.<group>} to reference all providers in a group,
# or ${PPG.<group>.<provider>} for a specific one.
#
# Format:
#   <group-name>:
#     <provider-name>: "<subscription-url>"
#
# Clashtui's built-in templates only use the group level
# (e.g. ${PPG.pvd}, not ${PPG.pvd.pvd0}). Provider names
# (pvd0, pvd1, ...) are freely defined by the user.
#
# Example (following clashtui convention):
#   pvd:
#     pvd0: "https://example.com/sub1.yaml"
#     pvd1: "https://example.com/sub2.yaml"
'@

    if ($CoreType -eq "mihomo" -or $CoreType -eq "all") {
        New-Item -ItemType Directory -Path $MIHOMO_USER_CONFIG_DIR -Force | Out-Null
        New-Item -ItemType Directory -Path (Join-Path $MIHOMO_USER_CONFIG_DIR "profiles") -Force | Out-Null
        New-Item -ItemType Directory -Path (Join-Path $MIHOMO_USER_CONFIG_DIR "templates") -Force | Out-Null

        $tppPath = Join-Path $MIHOMO_USER_CONFIG_DIR "template_proxy_providers.yaml"
        if (-not (Test-Path $tppPath)) {
            [System.IO.File]::WriteAllText($tppPath, $tppContent, $utf8NoBom)
        }
    }

    if ($CoreType -eq "sing-box" -or $CoreType -eq "all") {
        New-Item -ItemType Directory -Path $SINGBOX_USER_CONFIG_DIR -Force | Out-Null
        New-Item -ItemType Directory -Path (Join-Path $SINGBOX_USER_CONFIG_DIR "profiles") -Force | Out-Null
        New-Item -ItemType Directory -Path (Join-Path $SINGBOX_USER_CONFIG_DIR "templates") -Force | Out-Null

        $tppPath = Join-Path $SINGBOX_USER_CONFIG_DIR "template_proxy_providers.yaml"
        if (-not (Test-Path $tppPath)) {
            [System.IO.File]::WriteAllText($tppPath, $tppContent, $utf8NoBom)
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
        Backup-File (Join-Path $MIHOMO_CONFIG_DIR "config.yaml")
        Copy-Contrib $cfgSrc (Join-Path $MIHOMO_CONFIG_DIR "config.yaml")
        Write-Info "Mihomo core config written to: $MIHOMO_CONFIG_DIR/config.yaml"

        New-Item -ItemType Directory -Path $MIHOMO_USER_CONFIG_DIR -Force | Out-Null
        Copy-Contrib $cfgSrc (Join-Path $MIHOMO_USER_CONFIG_DIR "core_override_config.yaml")
        Write-Info "Mihomo core override written to: $MIHOMO_USER_CONFIG_DIR/core_override_config.yaml"
    }

    if ($CoreType -eq "sing-box" -or $CoreType -eq "all") {
        New-Item -ItemType Directory -Path $SINGBOX_CONFIG_DIR -Force | Out-Null

        $cfgSrc = "default_configs/sing-box/core_override_config.json"
        Backup-File (Join-Path $SINGBOX_CONFIG_DIR "config.json")
        Copy-Contrib $cfgSrc (Join-Path $SINGBOX_CONFIG_DIR "config.json")
        Write-Info "Sing-box core config written to: $SINGBOX_CONFIG_DIR/config.json"

        New-Item -ItemType Directory -Path $SINGBOX_USER_CONFIG_DIR -Force | Out-Null
        Copy-Contrib $cfgSrc (Join-Path $SINGBOX_USER_CONFIG_DIR "core_override_config.json")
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
            Copy-Item -LiteralPath $file.FullName -Destination (Join-Path $destDir $file.Name) -Force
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
    if ([string]::IsNullOrWhiteSpace($Branch)) {
        Write-ErrorLog "Invalid -Branch: must not be empty"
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
    Resolve-Paths

    Write-Info "Install directory: $InstallDir"
    Write-Info "Core type: $Core"
    Write-Info "Templates: $Templates"
    if ($Core -ne "sing-box") {
        Write-Info "Rules-dat: $RulesDat"
    }
    if ($CONTRIB_SOURCE -ne "local") {
        Write-Info "Repo: $Repo"
        Write-Info "Branch: $Branch"
    }

    # Create necessary directories
    if ($Core -eq "mihomo" -or $Core -eq "all") {
        New-Item -ItemType Directory -Path $MIHOMO_CONFIG_DIR -Force | Out-Null
    }
    if ($Core -eq "sing-box" -or $Core -eq "all") {
        New-Item -ItemType Directory -Path $SINGBOX_CONFIG_DIR -Force | Out-Null
    }
    New-Item -ItemType Directory -Path $CLASHTUI_CONFIG_DIR -Force | Out-Null

    # Install cores
    switch ($Core) {
        "mihomo"   { Install-Mihomo }
        "sing-box" { Install-SingBox }
        "all"      { Install-Mihomo; Install-SingBox }
    }

    # Install clashtui (binary + config)
    Install-ClashTui $Core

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
}

# Only execute Main when run directly (not dot-sourced)
if ($MyInvocation.InvocationName -ne '.') {
    Main
}
