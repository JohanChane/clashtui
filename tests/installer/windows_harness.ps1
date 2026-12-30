param(
    [Parameter(Mandatory = $true)][string]$InstallerPath
)

[string[]]$ForwardArgs = @(if (-not [string]::IsNullOrEmpty($env:MOCK_FORWARD_ARGS)) { $env:MOCK_FORWARD_ARGS -split "`n" })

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
        if ($p.Name -eq "UnboundArgs" -or ($commonParams -contains $p.Name)) { continue }
        $paramMap["-$($p.Name)"] = $p
        foreach ($alias in $p.Aliases) { $paramMap["-$alias"] = $p }
    }
    $splat = @{}
    $remaining = New-Object System.Collections.Generic.List[string]
    for ($i = 0; $i -lt $ForwardArgs.Count; $i++) {
        $tok = [string]$ForwardArgs[$i]
        if ($paramMap.ContainsKey($tok)) {
            $meta = $paramMap[$tok]
            if ($meta.ParameterType -eq [switch]) {
                $splat[$meta.Name] = $true
            } else {
                if ($i + 1 -ge $ForwardArgs.Count) { throw "$tok requires a value" }
                $i++
                $splat[$meta.Name] = [string]$ForwardArgs[$i]
            }
        } else {
            $remaining.Add($tok)
        }
    }
    if ($remaining.Count -gt 0) { $splat["UnboundArgs"] = $remaining.ToArray() }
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
