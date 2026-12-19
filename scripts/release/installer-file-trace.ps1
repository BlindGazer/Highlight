# Only the disposable qualification runner calls these helpers. Never publish the raw ETL.
function Get-InstallerTraceProcesses {
    $names = @{}
    foreach ($process in Get-Process) {
        $names[$process.Id] = $process.ProcessName -replace '[^a-zA-Z0-9_.-]', '?'
    }
    return $names
}

function Invoke-InstallerTraceLogman {
    $previousExit = $global:LASTEXITCODE
    $PSNativeCommandUseErrorActionPreference = $false
    try {
        & "$env:SystemRoot\System32\logman.exe" @args 2>&1 | Out-Null
        return $LASTEXITCODE
    } finally {
        $global:LASTEXITCODE = $previousExit
    }
}

function Start-InstallerFileTrace([string]$Root) {
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
        throw 'File tracing requires a GitHub-hosted Windows runner'
    }
    $names = Get-InstallerTraceProcesses
    $name = 'HighlightInstall-' + [guid]::NewGuid().ToString('N')
    $directory = (New-Item -Path (Join-Path $Root 'target') -Name $name -ItemType Directory).FullName
    $trace = @{ Name = $name; Directory = $directory; Path = (Join-Path $directory 'files.etl'); Before = $names }
    try {
        # FILEIO | OP_END | CREATE | RENAME_SETLINK_PATH; keep a bounded window around the failure.
        $code = Invoke-InstallerTraceLogman create trace $name -ets -o $trace.Path -f bincirc -max 64 -p Microsoft-Windows-Kernel-File 0x8E0 5
        if ($code -ne 0) {
            Write-Host "Installer file trace unavailable (logman create: $code)."
            Remove-InstallerFileTrace $trace
            return
        }
        return $trace
    } catch {
        Remove-InstallerFileTrace $trace
        throw
    }
}

function Remove-InstallerFileTrace($Trace) {
    try {
        if (Test-Path -LiteralPath $Trace.Path -PathType Leaf) { Remove-Item -LiteralPath $Trace.Path }
        [IO.Directory]::Delete($Trace.Directory)
    } catch {
        Write-Host 'Could not remove the local ETW output; it is not a published artifact.'
    }
}

function Get-InstallerTracePathPattern([string[]]$Roots, [hashtable]$Devices) {
    $prefixes = foreach ($path in $Roots) {
        $drive = $path.Substring(0, 2)
        [regex]::Escape($path)
        [regex]::Escape('\??\' + $path)
        [regex]::Escape('\\?\' + $path)
        if ($Devices[$drive]) { [regex]::Escape($Devices[$drive] + $path.Substring(2)) }
    }
    '^(' + ($prefixes -join '|') + ')\\(unins000\.(?:exe|dat)|[a-z0-9_.-]{1,64}\.tmp)$'
}

function ConvertFrom-InstallerFileTrace {
    param([Parameter(ValueFromPipeline)]$Event, [string]$PathPattern, [hashtable]$Before, [hashtable]$After)
    begin {
        $files = @{}
        $pending = @{}
        $serial = 0
    }
    process {
        $properties = $Event.Properties
        $id = $Event.Id
        # Read/Write have a byte offset before the IRP. Observe their starts as well, to detect reuse.
        $irpIndex = if ($id -in 15, 16) { 1 } else { 0 }
        $irp = [string]$properties[$irpIndex].Value
        $file = $null
        $detail = ''
        $operation = ''
        $actor = $Event.ProcessId
        $thread = $null
        $priority = 0
        $targetKey = $null
        if ($id -eq 24) { # Attribute a correlated completion to the start event's header, not the completion worker.
            $request = $pending[$irp]
            if ($request) {
                $pending.Remove($irp)
                $file = $request.File
                $actor = $request.Pid
                $thread = $request.Thread
                $operation = "$($request.Operation) end"
                $detail = 'correlated-status=0x{0:X8}' -f $properties[2].Value
                if ($request.Operation -eq 'open') { $file.Confirmed = $properties[2].Value -eq 0 }
                if ($properties[2].Value -eq [uint32]3221225539) { # STATUS_SHARING_VIOLATION
                    $priority = 1
                    if ($request.Target -like '*/unins000.exe' -or $file.Key -like '*/unins000.exe') { $priority++ }
                    if ($request.Operation -like 'rename*') { $priority += 2 }
                    $targetKey = $request.Target
                }
                if ($request.Operation -eq 'open' -and ($properties[2].Value -band 0x80000000) -and
                    $files[$request.Object] -eq $file) { $files.Remove($request.Object) }
            }
        } elseif ($id -notin 12, 13, 14, 19, 27, 29 -or $Event.Version -notin 0, 1) {
            $pending.Remove($irp)
        } else {
            # Version 0 puts ThreadId before FileObject; version 1 moves IssuingThreadId later.
            $objectIndex = if ($Event.Version -eq 0) { 2 } else { 1 }
            $threadIndex = if ($Event.Version -eq 0) { 1 }
                elseif ($id -eq 12) { 2 }
                elseif ($id -in 13, 14) { 3 }
                else { 4 }
            $thread = $properties[$threadIndex].Value
            $object = [string]$properties[$objectIndex].Value
            $file = $files[$object]
            $destination = $null
            $prior = $pending[$irp]
            # RenamePath can enrich the same request; any other observed start supersedes the old IRP.
            if ($id -ne 27 -or !$prior -or $prior.Operation -ne 'rename' -or
                $prior.Object -ne $object -or $prior.Thread -ne $thread) { $pending.Remove($irp) }
            switch ($id) {
                12 {
                    $files.Remove($object)
                    $file = $null
                    if ($properties[6].Value -match $PathPattern) {
                        $serial++
                        $rootId = [regex]::Match($Matches[1], '(?i)Highlight-Setup-Test-[0-9a-f]{32}').Value
                        $file = @{ Key = "$rootId/$($Matches[2])"; Label = "$rootId/$($Matches[2]) #$serial" }
                        if ($object -and $object -ne '0') { $files[$object] = $file }
                        $operation = 'open'
                        $share = $properties[5].Value
                        $file.WithoutDeleteShare = !($share -band 4)
                        $detail = 'share=0x{0:X} share-delete={1}' -f $share, [bool]($share -band 4)
                    }
                }
                13 { $operation = 'cleanup'; if ($file) { $file.Cleaned = $true } }
                14 { $operation = 'close'; $files.Remove($object) }
                { $_ -in 19, 29 } { $operation = 'rename' }
                27 {
                    if ($properties[6].Value -match $PathPattern) {
                        $rootId = [regex]::Match($Matches[1], '(?i)Highlight-Setup-Test-[0-9a-f]{32}').Value
                        $destination = "$rootId/$($Matches[2])"
                        if (!$file) { $file = @{ Key = $destination; Label = $destination } }
                        $detail = "destination=$destination"
                        $operation = 'rename-path'
                    } else { $file = $null }
                }
            }
            if ($file -and $operation -in 'open', 'rename', 'rename-path' -and $irp -and $irp -ne '0') {
                if (!$pending.ContainsKey($irp)) {
                    $pending[$irp] = @{ File = $file; Pid = $actor; Thread = $thread; Operation = $operation; Object = $object }
                }
                if ($destination) { $pending[$irp].Target = $destination }
            }
        }
        if ($file -and $operation) {
            $process = 'unknown'
            if ($null -ne $actor) {
                if ($Before[$actor] -and $After[$actor] -and $Before[$actor] -ne $After[$actor]) { $process = 'PID changed' }
                elseif ($Before[$actor]) { $process = $Before[$actor] }
                elseif ($After[$actor]) { $process = $After[$actor] }
            }
            $line = '{0:HH:mm:ss.fffffff} event-pid={1} issuing-tid={2} event-image={3} {4} {5} {6}' -f
                $Event.TimeCreated, $actor, $thread, $process, $operation, $file.Label, $detail
            if ($operation -eq 'open') { $file.Open = $line }
            $candidates = @()
            if ($priority) {
                $candidates = @($files.Values | Where-Object {
                    $_.Confirmed -and $_.WithoutDeleteShare -and !$_.Cleaned -and $_.Key -in @($file.Key, $targetKey)
                } | Select-Object -First 8 | ForEach-Object { "Candidate open (no cleanup observed): $($_.Open)" })
            }
            [pscustomobject]@{ Priority = $priority; Line = $line; Candidates = $candidates }
        }
    }
}

function Select-InstallerTraceWindow {
    param([Parameter(ValueFromPipeline)]$Row)
    begin {
        $recent = [Collections.Generic.Queue[string]]::new()
        $after = [Collections.Generic.List[string]]::new()
        $context = @()
        $candidates = @()
        $best = 0
    }
    process {
        if ($recent.Count -eq 96) { [void]$recent.Dequeue() }
        $recent.Enqueue($Row.Line)
        if ($Row.Priority -gt $best -or ($best -and $Row.Priority -eq $best -and $Row.Candidates.Count -gt $candidates.Count)) {
            $best = $Row.Priority
            $context = $recent.ToArray()
            $candidates = $Row.Candidates
            $after.Clear()
        } elseif ($best -and $after.Count -lt 24) {
            $after.Add($Row.Line)
        }
    }
    end {
        if ($best) { $context; $after.ToArray(); $candidates } else { $recent.ToArray() }
    }
}

function Complete-InstallerFileTrace($Trace, [string]$TestUser, [string]$Output, [switch]$Report) {
    try {
        $code = Invoke-InstallerTraceLogman stop $Trace.Name -ets
        if ($code -ne 0) {
            Write-Host "Installer file trace unavailable (logman stop: $code)."
            return
        }
        if (!$Report) { return }
        # Select the failing install only, not other routes that ran on the same VM.
        $rootMarker = '^Installer trace failed root: ([a-zA-Z]:\\Users\\' + [regex]::Escape($TestUser) +
            '\\AppData\\Local\\Temp\\Highlight-Setup-Test-[0-9a-f]{32}\\App path)$'
        $roots = @(foreach ($line in $Output -split '\r?\n') {
            if ($line -match $rootMarker) { $Matches[1] }
        })
        if ($roots.Count -ne 1) { Write-Host 'Installer file trace unavailable (no unique failed install root).'; return }
        $devices = @{}
        foreach ($root in $roots) {
            $drive = $root.Substring(0, 2)
            if (!$devices.ContainsKey($drive)) { $devices[$drive] = [InstallerDesktopAccess]::NtDevice($drive) }
        }
        $pattern = Get-InstallerTracePathPattern $roots $devices
        $after = Get-InstallerTraceProcesses
        $filter = '*[System[Provider[@Name="Microsoft-Windows-Kernel-File"] and EventID >= 12 and EventID <= 34]]'
        $lines = @(Get-WinEvent -Path $Trace.Path -Oldest -FilterXPath $filter |
            ConvertFrom-InstallerFileTrace -PathPattern $pattern -Before $Trace.Before -After $after | Select-InstallerTraceWindow)
        Write-Host 'Installer file trace (prioritizing uninstaller and rename conflicts; event PID/image are not proofs of the issuing process):'
        if (!$lines) { Write-Host 'No matching installer events were captured; the lock owner is unknown.' }
        foreach ($line in $lines) { Write-Host $line }
    } catch {
        Write-Host "Installer file trace unavailable ($($_.Exception.GetType().Name))."
    } finally {
        Remove-InstallerFileTrace $Trace
    }
}
