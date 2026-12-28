param([Parameter(Position = 0)][string]$Command = 'install')
$ErrorActionPreference = 'Stop'

if ($Command -in @('-h', '--help', '-help', '/?', '-?')) {
    Write-Output 'Usage: .\tools\githook.ps1 [install]'
    exit 0
}
if ($Command -ne 'install') {
    [Console]::Error.WriteLine('Usage: .\tools\githook.ps1 [install]')
    exit 2
}

$repoDir = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
& git -C $repoDir config --local core.hooksPath .githooks
if ($LASTEXITCODE -ne 0 -or (& git -C $repoDir config --local --get core.hooksPath) -ne '.githooks') {
    throw 'Failed to configure core.hooksPath to .githooks'
}
Write-Output 'Local Git hooks path set to .githooks'
