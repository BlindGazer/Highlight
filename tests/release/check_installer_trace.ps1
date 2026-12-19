# Exercise the trace projection without starting an ETW session or installing anything.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/../../scripts/release/installer-file-trace.ps1"

function New-TraceEvent($Id, $Version, $Actor, [object[]]$Values) {
    [pscustomobject]@{
        Id = $Id; Version = $Version; ProcessId = $Actor; ThreadId = 123
        TimeCreated = [datetime]'2026-01-01T00:00:00'
        Properties = @($Values | ForEach-Object { [pscustomobject]@{ Value = $_ } })
    }
}

$user = 'hltestfixture'
$app = "C:\Users\$user\AppData\Local\Temp\Highlight-Setup-Test-0123456789abcdef0123456789abcdef\App path"
$root = '\Device\HarddiskVolume4' + $app.Substring(2) + '\'
$pattern = Get-InstallerTracePathPattern @($app) @{'C:' = '\Device\HarddiskVolume4'}
$temp = $root + 'is-123.tmp'
$uninstaller = $root + 'unins000.exe'
$sharingViolation = [uint32]3221225539 # STATUS_SHARING_VIOLATION
$events = @(
    New-TraceEvent 12 1 41 @('a', 'obj1', 321, 0, 0, 1, $temp)
    New-TraceEvent 24 0 4 @('a', 0, 0)
    New-TraceEvent 12 0 42 @('b', 456, 'obj2', 0, 0, 7, $temp)
    New-TraceEvent 24 0 4 @('b', 0, 0)
    New-TraceEvent 19 1 42 @('c', 'obj2', 0, 0, 456, 0)
    New-TraceEvent 27 1 42 @('c', 'obj2', 0, 0, 456, 0, $uninstaller)
    New-TraceEvent 24 0 4 @('c', 0, $sharingViolation)
    New-TraceEvent 13 0 41 @('d', 321, 'obj1')
    New-TraceEvent 14 1 41 @('e', 'obj1', 0, 321)
    New-TraceEvent 12 1 99 @('c', 'obj1', 789, 0, 0, 1, ($temp.Replace($user, 'other_user')))
    New-TraceEvent 24 0 4 @('c', 0, $sharingViolation)
    New-TraceEvent 19 1 99 @('f', 'obj1', 0, 0, 789, 0)
    New-TraceEvent 12 1 99 @('g', 'obj3', 789, 0, 0, 1, ($temp.Replace('Volume4\Users', 'Volume4\Archive\Users')))
    New-TraceEvent 12 1 99 @('h', 'obj4', 789, 0, 0, 1, ($temp.Replace('Volume4', 'Volume7')))
    New-TraceEvent 12 1 99 @('i', 'obj5', 789, 0, 0, 1, ($temp.Replace('0123456789abcdef0123456789abcdef', ('0' * 32))))
)
$rows = @($events | ConvertFrom-InstallerFileTrace -PathPattern $pattern -Before @{41 = 'Reader'; 42 = 'Setup'} -After @{})
$lines = $rows.Line
if ($lines.Count -ne 9 -or ($lines -join "`n") -match 'other_user|pid=99|HarddiskVolume' -or
    $lines[0] -notmatch 'event-pid=41 issuing-tid=321 event-image=Reader open.+share-delete=False' -or
    $lines[2] -notmatch 'event-pid=42 issuing-tid=456 event-image=Setup open.+share-delete=True' -or
    $lines[5] -notmatch 'issuing-tid=456.+destination=.+unins000.exe' -or
    $lines[6] -notmatch 'event-pid=42 issuing-tid=456.+rename end.+status=0xC0000043' -or
    $rows[6].Priority -ne 4 -or @($rows[6].Candidates).Count -ne 1 -or
    ($rows[6].Candidates -join "`n") -notmatch 'event-pid=41' -or
    $lines[7] -notmatch 'event-pid=41 issuing-tid=321.+cleanup') { throw 'Unexpected file trace for conflicting rename' }

$failedOpen = @(
    New-TraceEvent 12 1 42 @('a', 'obj1', 321, 0, 0, 0, $temp)
    New-TraceEvent 24 0 4 @('a', 0, $sharingViolation)
    New-TraceEvent 19 1 99 @('f', 'obj1', 0, 0, 789, 0)
)
$lines = @($failedOpen | ConvertFrom-InstallerFileTrace -PathPattern $pattern -Before @{42 = 'Setup'} -After @{42 = 'Other'}).Line
if ($lines.Count -ne 2 -or $lines[1] -notmatch 'pid=42.+image=PID changed open end.+status=0xC0000043') {
    throw 'Failed open was credited with a live file object or a wrong image'
}
$window = @(1..400 | ForEach-Object {
    $priority = if ($_ -eq 150) { 2 } elseif ($_ -eq 300) { 4 } else { 0 }
    [pscustomobject]@{ Line = "event $_"; Priority = $priority; Candidates = if ($priority -eq 4) { @('candidate open at event 40') } else { @() } }
} | Select-InstallerTraceWindow)
if ($window.Count -ne 121 -or $window[0] -ne 'event 205' -or $window[95] -ne 'event 300' -or
    $window[119] -ne 'event 324' -or $window[-1] -ne 'candidate open at event 40') {
    throw 'An unrelated conflict or later events displaced the relevant conflict and candidate open'
}

$reusedIrp = @(
    New-TraceEvent 12 1 42 @('open', 'obj1', 321, 0, 0, 7, $temp)
    New-TraceEvent 24 0 4 @('open', 0, 0)
    New-TraceEvent 19 1 42 @('reused', 'obj1', 0, 0, 321, 0)
    New-TraceEvent 15 1 99 @(0, 'reused', 'unrelated', 0, 456, 0, 0, 0)
    New-TraceEvent 24 0 4 @('reused', 0, $sharingViolation)
)
$rows = @($reusedIrp | ConvertFrom-InstallerFileTrace -PathPattern $pattern -Before @{} -After @{})
if ($rows.Count -ne 3 -or @($rows | Where-Object Priority).Count) { throw 'A reused IRP attached an unrelated result' }
'Installer ETW projection checks passed.'
