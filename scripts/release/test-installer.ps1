# Only the disposable GitHub-hosted Windows job provisions a local account.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$PackageHash,
    [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$AppHash,
    [string]$ExpectedSid,
    [string]$Python
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$package = Join-Path $root 'target/local-preview/package/Highlight-Setup-x64.exe'

if ($ExpectedSid) {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $admin = [Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    Write-Host "Installer test: $($identity.Name), SID=$($identity.User.Value), admin=$admin"
    if ($identity.User.Value -ne $ExpectedSid -or $admin) { throw 'Expected the temporary standard user' }
    # The installer and Python compare the same test root against TEMP and TMP.
    $env:TEMP = $env:TMP = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp'
    [void][IO.Directory]::CreateDirectory($env:TEMP)
    $env:PYTHONPATH = Join-Path $root 'target/installer-deps'
    $env:PYTHONIOENCODING = 'utf-8'
    & "$root/tests/check_removal_routes.ps1" -Package $package -PackageHash $PackageHash -AppHash $AppHash -Python $Python
    if ((Get-FileHash -LiteralPath $package).Hash -ne $PackageHash) { throw 'Installer changed during qualification' }
    Write-Host "Verified installer SHA256=$PackageHash"
    return
}

if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Installer account provisioning requires a GitHub-hosted Windows runner'
}
# CreateProcessWithLogonW inherits the runner's window station and desktop.
# Grant only the new SID access to start GUI processes and create private desktops.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using Microsoft.Win32.SafeHandles;

public sealed class InstallerDesktopAccess : ObjectSecurity<int>, IDisposable {
    [DllImport("user32.dll")] static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint thread);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern uint QueryDosDevice(string device, StringBuilder target, int capacity);
    readonly SafeFileHandle handle;
    readonly AccessRule<int> rule;

    public static InstallerDesktopAccess Station(SecurityIdentifier sid) =>
        new InstallerDesktopAccess(GetProcessWindowStation(), sid, 0x2012B); // read, enumerate, atoms, create desktop
    public static InstallerDesktopAccess Desktop(SecurityIdentifier sid) =>
        new InstallerDesktopAccess(GetThreadDesktop(GetCurrentThreadId()), sid, 0x200C7); // objects, windows, menus, enumerate

    public static string NtDevice(string drive) {
        var target = new StringBuilder(32768);
        return QueryDosDevice(drive, target, target.Capacity) != 0 ? target.ToString().Split('\0')[0] : null;
    }

    InstallerDesktopAccess(IntPtr borrowed, SecurityIdentifier sid, int rights)
        : this(new SafeFileHandle(borrowed, false), sid, rights) {}
    InstallerDesktopAccess(SafeFileHandle h, SecurityIdentifier sid, int rights)
        : base(false, ResourceType.WindowObject, h, AccessControlSections.Access) {
        handle = h;
        rule = new AccessRule<int>(sid, rights, AccessControlType.Allow);
        AddAccessRule(rule);
        Persist(handle);
    }
    public void Dispose() {
        try {
            RemoveAccessRuleSpecific(rule);
            Persist(handle);
        } finally { handle.Dispose(); }
    }
}
'@
$name = 'hltest' + [guid]::NewGuid().ToString('N').Substring(0,12)
$password = ConvertTo-SecureString ('H!9a' + [Convert]::ToBase64String([Security.Cryptography.RandomNumberGenerator]::GetBytes(32))) -AsPlainText -Force
$station = $desktop = $null
$user = New-LocalUser -Name $name -Password $password -AccountExpires (Get-Date).AddHours(1)
try {
    $users = Get-LocalGroup -SID 'S-1-5-32-545'
    if ($user.SID.Value -notin (Get-LocalGroupMember -Group $users).SID.Value) {
        Add-LocalGroupMember -Group $users -Member $user
    }
    Start-Service seclogon
    $station = [InstallerDesktopAccess]::Station($user.SID)
    $desktop = [InstallerDesktopAccess]::Desktop($user.SID)
    # Do not touch StartInfo.Environment: Windows must construct the new user's
    # environment (including TEMP) and load its HKCU, not inherit runner secrets.
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = Join-Path $PSHOME 'pwsh.exe'
    $start.WorkingDirectory = $root
    $start.UseShellExecute = $false
    $start.UserName = $name
    $start.Domain = $env:COMPUTERNAME
    $start.Password = $password
    $start.LoadUserProfile = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    foreach ($arg in @('-NoProfile','-NonInteractive','-File',$PSCommandPath,'-ExpectedSid',$user.SID.Value,
                       '-PackageHash',$PackageHash,'-AppHash',$AppHash,'-Python',(Get-Command python.exe).Source)) {
        $start.ArgumentList.Add($arg)
    }
    $trace = $null
    $qualified = $false
    try {
        . "$PSScriptRoot/installer-file-trace.ps1"
        $trace = Start-InstallerFileTrace $root
    } catch {
        Write-Host "Installer file trace unavailable ($($_.Exception.GetType().Name))."
    }
    $child = $null
    $output = ''
    try {
        $child = [Diagnostics.Process]::Start($start)
        $stdout = $child.StandardOutput.ReadToEndAsync()
        $stderr = $child.StandardError.ReadToEndAsync()
        $timedOut = !$child.WaitForExit(720000)
        if ($timedOut) { $child.Kill($true) }
        # A surviving descendant can keep a redirected handle open after pwsh exits.
        $drained = [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($stdout, $stderr), 10000)
        # Output from the installer is data, never a workflow command.
        $marker = [guid]::NewGuid().ToString('N')
        Write-Host "::stop-commands::$marker"
        try {
            if ($stdout.IsCompleted) { $output = $stdout.GetAwaiter().GetResult(); Write-Host $output }
            if ($stderr.IsCompleted) { Write-Host $stderr.GetAwaiter().GetResult() }
        } finally { Write-Host "::${marker}::" }
        if ($timedOut) { throw 'Installer verification timed out after 12 minutes' }
        if (!$drained) { throw 'Installer process left diagnostic streams open' }
        if ($child.ExitCode -ne 0) { throw "Installer verification failed (exit $($child.ExitCode)); see child output above" }
        if (($output -split '\r?\n') -notcontains "Verified installer SHA256=$PackageHash") {
            throw 'Installer test returned without confirming the package hash'
        }
        $qualified = $true
    } finally {
        if ($trace) { Complete-InstallerFileTrace $trace $name $output -Report:(!$qualified) }
        if ($child) { $child.Dispose() }
    }
} finally {
    $password.Dispose()
    try { if ($desktop) { $desktop.Dispose() } }
    finally {
        try { if ($station) { $station.Dispose() } }
        finally { Remove-LocalUser -SID $user.SID }
    }
}
