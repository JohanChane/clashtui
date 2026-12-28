param(
    [ValidateSet('start','stop','restart','reload','status','enable-autostart','disable-autostart','install','uninstall')]
    [string]$Operation,
    [string]$ServiceName,
    [ValidateSet('mihomo','sing-box')][string]$CoreType,
    [string]$CoreBin,
    [string]$ConfigDir,
    [string]$ConfigPath,
    [string]$ManagedJob = $env:CLASHTUI_PROCESS_JOB,
    [string]$CallerSid = '',
    [string]$ErrorLog = '',
    [switch]$Elevated
)

# Windows PowerShell 5.1: keep the script BOM, but never emit one on stdout.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$OutputEncoding = [Console]::OutputEncoding

# Service rights granted to the installing user SID: CC|LC|SW|RP|WP|LO|CR|RC
# (allows status queries and start/stop/reload without UAC; excludes DC/SD/WD/WO).
$script:ServiceControlAccessMask = 0x000201BD
$script:ServiceStartStopMask = 0x00000030

function ConvertTo-NativeArgument([AllowEmptyString()][string]$Value) {
    # Quote for CommandLineToArgvW/CRT, including quotes and trailing backslashes.
    '"' + [regex]::Replace([regex]::Replace($Value, '(\\*)"', '$1$1\"'), '(\\+)$', '$1$1') + '"'
}

function Test-Administrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        $principal = New-Object Security.Principal.WindowsPrincipal($identity)
        $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    } finally { $identity.Dispose() }
}

function Get-CurrentUserSid {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try { return $identity.User.Value }
    finally { $identity.Dispose() }
}

function Resolve-CallerSid {
    if (-not [string]::IsNullOrWhiteSpace($CallerSid)) { return $CallerSid }
    return Get-CurrentUserSid
}

function Test-Win32Error($Exception, [int]$Code) {
    $cause = $Exception
    while ($null -ne $cause) {
        if ($cause -is [ComponentModel.Win32Exception] -and $cause.NativeErrorCode -eq $Code) { return $true }
        $cause = $cause.InnerException
    }
    return $false
}

function Join-ManagedJob([string]$Name) {
    if ([string]::IsNullOrEmpty($Name)) { return }
    if (-not ('ClashTuiManagedJob' -as [type])) {
        Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ClashTuiManagedJob {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern IntPtr OpenJobObject(uint access, bool inherit, string name);
    [DllImport("kernel32.dll")]
    public static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool IsProcessInJob(IntPtr process, IntPtr job, out bool member);
    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool CloseHandle(IntPtr handle);
}
'@
    }
    # Open the existing caller-owned Job; never recreate it after cancellation.
    $handle = [ClashTuiManagedJob]::OpenJobObject(5, $false, $Name) # ASSIGN_PROCESS | QUERY
    if ($handle -eq [IntPtr]::Zero) {
        throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error(), 'Cannot join command job; caller ended or access was denied')
    }
    try {
        $member = $false
        $current = [ClashTuiManagedJob]::GetCurrentProcess()
        if (-not [ClashTuiManagedJob]::IsProcessInJob($current, $handle, [ref]$member)) {
            throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error(), 'Cannot query elevated command Job membership')
        }
        if (-not $member -and -not [ClashTuiManagedJob]::AssignProcessToJobObject($handle, $current)) {
            throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error(), 'Cannot attach elevated command to its caller job')
        }
    } finally {
        # Do not keep the Job alive after clashtui exits. If its last owner has
        # already gone, closing this handle kills this process before any writes.
        if (-not [ClashTuiManagedJob]::CloseHandle($handle)) { throw 'Cannot close command Job handle' }
    }
}

function Initialize-ServiceSecurityType {
    if ('ClashTuiServiceSecurity' -as [type]) { return }
    Add-Type @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class ClashTuiServiceSecurity {
    private const uint SC_MANAGER_CONNECT = 0x0001;
    private const uint READ_CONTROL = 0x00020000;
    private const uint WRITE_DAC = 0x00040000;
    private const uint DACL_SECURITY_INFORMATION = 0x00000004;

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr OpenSCManagerW(string machineName, string databaseName, uint desiredAccess);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr OpenServiceW(IntPtr scManager, string serviceName, uint desiredAccess);

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool QueryServiceObjectSecurity(IntPtr service, uint securityInformation, byte[] securityDescriptor, uint bufSize, out uint bytesNeeded);

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetServiceObjectSecurity(IntPtr service, uint securityInformation, byte[] securityDescriptor);

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseServiceHandle(IntPtr handle);

    public static byte[] ReadDaclDescriptor(string serviceName) {
        IntPtr scm = OpenSCManagerW(null, null, SC_MANAGER_CONNECT);
        if (scm == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
        try {
            IntPtr svc = OpenServiceW(scm, serviceName, READ_CONTROL);
            if (svc == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
            try {
                uint needed = 0;
                byte[] empty = new byte[0];
                QueryServiceObjectSecurity(svc, DACL_SECURITY_INFORMATION, empty, 0, out needed);
                int err = Marshal.GetLastWin32Error();
                if (err != 122 || needed == 0) throw new Win32Exception(err);
                byte[] buf = new byte[needed];
                if (!QueryServiceObjectSecurity(svc, DACL_SECURITY_INFORMATION, buf, needed, out needed)) {
                    throw new Win32Exception(Marshal.GetLastWin32Error());
                }
                return buf;
            } finally {
                CloseServiceHandle(svc);
            }
        } finally {
            CloseServiceHandle(scm);
        }
    }

    public static void WriteDaclDescriptor(string serviceName, byte[] securityDescriptor) {
        IntPtr scm = OpenSCManagerW(null, null, SC_MANAGER_CONNECT);
        if (scm == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
        try {
            IntPtr svc = OpenServiceW(scm, serviceName, WRITE_DAC);
            if (svc == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
            try {
                if (!SetServiceObjectSecurity(svc, DACL_SECURITY_INFORMATION, securityDescriptor)) {
                    throw new Win32Exception(Marshal.GetLastWin32Error());
                }
            } finally {
                CloseServiceHandle(svc);
            }
        } finally {
            CloseServiceHandle(scm);
        }
    }
}
'@
}

function Test-CoreServiceControlGranted([string]$Name, [string]$Sid) {
    if ([string]::IsNullOrEmpty($Sid)) { return $false }
    Initialize-ServiceSecurityType
    $targetSid = New-Object Security.Principal.SecurityIdentifier($Sid)
    try {
        $bytes = [ClashTuiServiceSecurity]::ReadDaclDescriptor($Name)
    } catch {
        if ((Test-Win32Error $_.Exception 5) -or (Test-Win32Error $_.Exception 1060)) { return $false }
        throw
    }
    $sd = New-Object Security.AccessControl.CommonSecurityDescriptor($false, $false, $bytes, 0)
    if ($null -eq $sd.DiscretionaryAcl) { return $true }
    $allowed = 0
    foreach ($ace in $sd.DiscretionaryAcl) {
        $common = $ace -as [Security.AccessControl.CommonAce]
        if ($null -eq $common -or $common.SecurityIdentifier.Value -ne $targetSid.Value) { continue }
        if ($common.AceQualifier -eq [Security.AccessControl.AceQualifier]::AccessDenied -and (($common.AccessMask -band $script:ServiceStartStopMask) -ne 0)) {
            return $false
        }
        if ($common.AceQualifier -eq [Security.AccessControl.AceQualifier]::AccessAllowed) {
            $allowed = $allowed -bor $common.AccessMask
        }
    }
    return (($allowed -band $script:ServiceStartStopMask) -eq $script:ServiceStartStopMask)
}

function Grant-CoreServiceControl([string]$Name, [string]$Sid) {
    if ([string]::IsNullOrEmpty($Sid)) { throw 'Caller SID is required to grant service control permissions' }
    Initialize-ServiceSecurityType
    $targetSid = New-Object Security.Principal.SecurityIdentifier($Sid)
    $bytes = [ClashTuiServiceSecurity]::ReadDaclDescriptor($Name)
    $sd = New-Object Security.AccessControl.CommonSecurityDescriptor($false, $false, $bytes, 0)
    if ($null -eq $sd.DiscretionaryAcl) {
        throw "Service has a null DACL: $Name"
    }
    $sd.DiscretionaryAcl.AddAccess(
        [Security.AccessControl.AccessControlType]::Allow,
        $targetSid,
        $script:ServiceControlAccessMask,
        [Security.AccessControl.InheritanceFlags]::None,
        [Security.AccessControl.PropagationFlags]::None
    )
    $out = New-Object byte[] $sd.BinaryLength
    $sd.GetBinaryForm($out, 0)
    [ClashTuiServiceSecurity]::WriteDaclDescriptor($Name, $out)
}

function Get-CoreServiceStatus([string]$Name) {
    # SCM distinguishes a missing service (1060) from access/query failures.
    # Call get_Status() directly: PowerShell swallows property-getter exceptions
    # on $service.Status and returns $null instead of entering catch.
    Add-Type -AssemblyName System.ServiceProcess
    $service = New-Object System.ServiceProcess.ServiceController($Name)
    try {
        $service.Refresh()
        return [string]$service.get_Status()
    } catch {
        if (Test-Win32Error $_.Exception 1060) { return 'missing' }
        throw
    } finally { $service.Dispose() }
}

function Get-CoreServiceState([string]$Name) {
    switch (Get-CoreServiceStatus $Name) {
        'Running' { return 'active' }
        'missing' { return 'missing' }
        { $_ -in 'Stopped','Paused','StartPending','StopPending','ContinuePending','PausePending' } { return 'inactive' }
        default { throw "Unrecognized service state: $_" }
    }
}

function Invoke-Nssm([string[]]$Arguments) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = (Get-Command nssm.exe -CommandType Application -ErrorAction Stop).Source
    $info.Arguments = ($Arguments | ForEach-Object { ConvertTo-NativeArgument $_ }) -join ' '
    $info.UseShellExecute = $false
    # Inherit the terminal; diagnostics stay visible and no pipe can deadlock.
    $process = [Diagnostics.Process]::Start($info)
    try {
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw "nssm $($Arguments[0]) failed ($($process.ExitCode))" }
    } finally { $process.Dispose() }
}

function Wait-CoreServiceState([string]$Name, [string]$Expected) {
    $nativeExpected = if ($Expected -eq 'active') { 'Running' } else { 'Stopped' }
    for ($attempt = 0; $attempt -lt 100; $attempt++) {
        if ((Get-CoreServiceStatus $Name) -eq $nativeExpected) { return }
        Start-Sleep -Milliseconds 100
    }
    throw "Service did not become ${Expected}: $Name"
}

function Test-ServiceArguments {
    if ([string]::IsNullOrWhiteSpace($Operation)) { throw 'Operation is required' }
    if ([string]::IsNullOrWhiteSpace($ServiceName) -or $ServiceName -match '[/\\\x00-\x1f]' -or $ServiceName.StartsWith('-')) {
        throw 'Invalid service name'
    }
    if (-not [string]::IsNullOrEmpty($CallerSid)) {
        try { $null = New-Object Security.Principal.SecurityIdentifier($CallerSid) }
        catch { throw 'Invalid caller SID' }
    }
}

function Initialize-ServiceContext {
    if ($Elevated) {
        if (-not (Test-Administrator)) { throw 'Administrator privileges were not granted' }
        Join-ManagedJob $ManagedJob
    }
}

function Test-OperationComplete([string]$State, [string]$TargetSid = '') {
    switch ($Operation) {
        'start' { return $State -eq 'active' }
        'stop' { return ($State -eq 'missing') -or ((Get-CoreServiceStatus $ServiceName) -eq 'Stopped') }
        'reload' { return $State -eq 'inactive' }
        'uninstall' { return $State -eq 'missing' }
        'install' { return ($State -ne 'missing') -and (Test-CoreServiceControlGranted $ServiceName $TargetSid) }
        default { return $false }
    }
}

function Test-InstallArguments {
    if ([string]::IsNullOrEmpty($CoreType) -or -not [IO.Path]::IsPathRooted($CoreBin) -or -not [IO.Path]::IsPathRooted($ConfigDir)) {
        throw 'Install requires core type and absolute core/config paths'
    }
    if ($CoreType -eq 'sing-box' -and -not [IO.Path]::IsPathRooted($ConfigPath)) {
        throw 'sing-box requires an absolute config path'
    }
}

function Test-NssmAvailable {
    $null = Get-Command nssm.exe -CommandType Application -ErrorAction Stop
}

function Invoke-ElevatedOperation([string]$TargetSid = '') {
    if ($Elevated) { throw 'Administrator privileges were not granted' }
    $errorLog = [System.IO.Path]::GetTempFileName()
    $arguments = @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',$PSCommandPath,'-Operation',$Operation,'-ServiceName',$ServiceName,'-ErrorLog',$errorLog,'-Elevated')
    if ($Operation -eq 'install') {
        $arguments += @('-CoreType',$CoreType,'-CoreBin',$CoreBin,'-ConfigDir',$ConfigDir,'-ConfigPath',$ConfigPath)
        if (-not [string]::IsNullOrEmpty($TargetSid)) { $arguments += @('-CallerSid',$TargetSid) }
    }
    if (-not [string]::IsNullOrEmpty($ManagedJob)) { $arguments += @('-ManagedJob',$ManagedJob) }
    $line = ($arguments | ForEach-Object { ConvertTo-NativeArgument $_ }) -join ' '
    # Cancellation throws; only the elevated script's actual exit code succeeds.
    $shell = Join-Path $PSHOME 'powershell.exe'
    if (-not (Test-Path -LiteralPath $shell)) { $shell = Join-Path $PSHOME 'pwsh.exe' }
    try {
        $child = Start-Process -FilePath $shell -ArgumentList $line -Verb RunAs -Wait -PassThru -ErrorAction Stop
        try {
            $exitCode = $child.ExitCode
        } finally {
            $child.Dispose()
        }
        if (Test-Path -LiteralPath $errorLog) {
            $errText = [System.IO.File]::ReadAllText($errorLog, (New-Object System.Text.UTF8Encoding($false)))
            if (-not [string]::IsNullOrWhiteSpace($errText)) {
                [Console]::Error.WriteLine($errText.TrimEnd())
            } elseif ($exitCode -ne 0) {
                [Console]::Error.WriteLine(("Elevated PowerShell process exited before completing {0} (exit code 0x{1:x8}); check endpoint security or antivirus logs" -f $Operation, $exitCode))
            }
        }
        return $exitCode
    } finally {
        if (Test-Path -LiteralPath $errorLog) {
            Remove-Item -LiteralPath $errorLog -Force -ErrorAction SilentlyContinue
        }
    }
}

function Start-CoreService {
    Add-Type -AssemblyName System.ServiceProcess
    $service = New-Object System.ServiceProcess.ServiceController($ServiceName)
    try {
        $service.Refresh()
        $status = [string]$service.get_Status()
        if ($status -eq 'StopPending') {
            Wait-CoreServiceState $ServiceName 'inactive'
            $service.Refresh()
            $status = [string]$service.get_Status()
        }
        if ($status -eq 'Stopped') {
            $service.Start()
        } elseif ($status -eq 'Paused') {
            $service.Continue()
        }
    } finally {
        $service.Dispose()
    }
    Wait-CoreServiceState $ServiceName 'active'
}

function Stop-CoreService {
    Add-Type -AssemblyName System.ServiceProcess
    $service = New-Object System.ServiceProcess.ServiceController($ServiceName)
    try {
        $service.Refresh()
        $status = [string]$service.get_Status()
        if ($status -eq 'StartPending') {
            Wait-CoreServiceState $ServiceName 'active'
            $service.Refresh()
            $status = [string]$service.get_Status()
        }
        if ($status -notin @('Stopped','StopPending')) {
            $service.Stop()
        }
    } finally {
        $service.Dispose()
    }
    Wait-CoreServiceState $ServiceName 'inactive'
}

function Restart-CoreService {
    if ((Get-CoreServiceStatus $ServiceName) -ne 'Stopped') {
        Stop-CoreService
    }
    Start-CoreService
}

function Show-CoreServiceStatus {
    [Console]::Out.WriteLine((Get-CoreServiceState $ServiceName))
}

function Enable-CoreAutostart {
    Invoke-Nssm @('set',$ServiceName,'Start','SERVICE_AUTO_START')
}

function Disable-CoreAutostart {
    Invoke-Nssm @('set',$ServiceName,'Start','SERVICE_DEMAND_START')
}

function Install-CoreService([string]$Sid) {
    if ((Get-CoreServiceState $ServiceName) -eq 'missing') {
        Test-InstallArguments
        if ($CoreType -eq 'mihomo') {
            $launch = @('-d',$ConfigDir)
        } else {
            $launch = @('-D',$ConfigDir,'-c',$ConfigPath,'run')
        }
        # Store one fully quoted command line: NSSM joins separate parameter
        # values with spaces, which otherwise loses grouping in core paths.
        $parameters = ($launch | ForEach-Object { ConvertTo-NativeArgument $_ }) -join ' '
        Invoke-Nssm @('install',$ServiceName,$CoreBin)
        # Default to manual start so installing multiple cores does not auto-start all of them at boot.
        Invoke-Nssm @('set',$ServiceName,'Start','SERVICE_DEMAND_START')
        Invoke-Nssm @('set',$ServiceName,'AppParameters',$parameters)
        Invoke-Nssm @('set',$ServiceName,'AppDirectory',$ConfigDir)
    }
    Grant-CoreServiceControl $ServiceName $Sid
}

function Uninstall-CoreService {
    if ((Get-CoreServiceStatus $ServiceName) -ne 'Stopped') {
        Stop-CoreService
    }
    Invoke-Nssm @('remove',$ServiceName,'confirm')
}

function Main {
    Test-ServiceArguments
    Initialize-ServiceContext
    if ($Operation -eq 'status') {
        Show-CoreServiceStatus
        return 0
    }

    $targetSid = if ($Operation -eq 'install') { Resolve-CallerSid } else { '' }
    $state = Get-CoreServiceState $ServiceName
    if (Test-OperationComplete $state $targetSid) { return 0 }
    if ($Operation -ne 'install' -and $state -eq 'missing') { throw "Service is not installed: $ServiceName" }

    if ($Operation -in @('start','stop','restart','reload')) {
        try {
            switch ($Operation) {
                'start' { Start-CoreService }
                'stop' { Stop-CoreService }
                'restart' { Restart-CoreService }
                'reload' { Restart-CoreService }
            }
            return 0
        } catch {
            if (-not (Test-Administrator) -and (Test-Win32Error $_.Exception 5)) {
                return (Invoke-ElevatedOperation)
            }
            throw
        }
    }

    if ($Operation -eq 'install' -and $state -eq 'missing') {
        Test-InstallArguments
        Test-NssmAvailable
    } elseif ($Operation -ne 'install') {
        Test-NssmAvailable
    }
    if (-not (Test-Administrator)) { return (Invoke-ElevatedOperation $targetSid) }

    switch ($Operation) {
        'enable-autostart' { Enable-CoreAutostart }
        'disable-autostart' { Disable-CoreAutostart }
        'install' { Install-CoreService $targetSid }
        'uninstall' { Uninstall-CoreService }
    }
    return 0
}

if ($MyInvocation.InvocationName -ne '.') {
    try { exit (Main) }
    catch {
        $message = $_.Exception.Message
        if ($Elevated -and -not [string]::IsNullOrEmpty($ErrorLog)) {
            try {
                [System.IO.File]::WriteAllText($ErrorLog, $message, (New-Object System.Text.UTF8Encoding($false)))
            } catch { }
        }
        [Console]::Error.WriteLine($message)
        exit 1
    }
}
