<#
.SYNOPSIS
    Configure local Git hooks for this repository.
.DESCRIPTION
    Sets the local Git config core.hooksPath to .githooks for this repository.
.PARAMETER Command
    Action to perform (supported: install).
.PARAMETER Help
    Show usage information.
.EXAMPLE
    .\tools\githook.ps1 install
#>

[CmdletBinding(PositionalBinding = $false)]
param(
    [Parameter(Position = 0)]
    [string]$Command,

    [Alias('h')]
    [switch]$Help,

    [Parameter(DontShow = $true, ValueFromRemainingArguments = $true)]
    [string[]]$RemainingArgs
)

$ErrorActionPreference = 'Stop'

$scriptName = $MyInvocation.InvocationName
if ([string]::IsNullOrWhiteSpace($scriptName) -or $scriptName -in @('&', '.')) {
    $scriptName = $MyInvocation.MyCommand.Path
}
if ([string]::IsNullOrWhiteSpace($scriptName)) {
    $scriptName = '.\tools\githook.ps1'
}

function Write-Usage {
    param([switch]$StdErr)

    $message = "Usage: $scriptName install"
    if ($StdErr) {
        [Console]::Error.WriteLine($message)
    } else {
        Write-Output $message
    }
}

$hasCommand = $PSBoundParameters.ContainsKey('Command')
$extraCount = if ($null -ne $RemainingArgs) { $RemainingArgs.Count } else { 0 }
$totalArgs = ([int]$hasCommand) + ([int]$Help.IsPresent) + $extraCount

if ($totalArgs -ne 1) {
    Write-Usage -StdErr
    exit 2
}

if ($Help) {
    Write-Usage
    exit 0
}

if ($extraCount -eq 1) {
    if ($RemainingArgs[0] -in @('--help', '-h', '-help', '/?', '-?')) {
        Write-Usage
        exit 0
    }

    Write-Usage -StdErr
    exit 2
}

switch ($Command) {
    'install' {
        if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
            [Console]::Error.WriteLine('git is not installed or not in PATH')
            exit 1
        }

        $repoDir = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
        & git -C $repoDir config --local core.hooksPath .githooks
        if ($LASTEXITCODE -ne 0) {
            exit $LASTEXITCODE
        }
        Write-Output 'Local Git hooks path set to .githooks'
    }
    { $_ -in @('--help', '-h', '-help', '/?', '-?') } {
        Write-Usage
        exit 0
    }
    default {
        Write-Usage -StdErr
        exit 2
    }
}
