---
name: handoff-watch
description: Start a native DSH background handoff watch in the requesting Highlight role's session; reconcile changed revisions and stop after idle expiry.
---

# Start the role's watch

Run in the role's own session from the Highlight working-copy root. The bundled read-only PowerShell command needs no installation, profile settings, code generation or edits at launch. Use the existing `pwsh` and job tools. Do not schedule recurring prompts.

1. Confirm the role and working copy. Use `analyst`, `developer`, `requirements-reviewer` or `code-reviewer`. Unless Analyst, confirm the exact feature key from the current assignment under [Role Handoffs](../../guides/handoff.md#role-handoffs); ask if it is unclear. Check `job_list` for an existing running watch in your session. Reuse it if it watches the current exchange directory; follow the [migration rule](../../guides/monitoring.md#adaptive-handoff-monitoring) for a job started before the move. Do not cancel another session's job. Before shell access declare `.agents/.handoff` and `.agents/skills/handoff-watch` with `agents_router_paths`.
   If `-Snapshot` fails with `NotSigned` under `RemoteSigned`, do not change policy, unblock the file, or evaluate its contents. For the Requirements Reviewer use the [interactive cmdlet procedure](#requirements-reviewer-without-script-file-execution) instead of the script-file calls below.
2. Capture the scope's baseline with a **foreground** `pwsh` call (example for Analyst):

   ```powershell
   & ./.agents/skills/handoff-watch/watch.ps1 -Role analyst -Snapshot
   ```

   For other roles add `-Feature 'verified-key'` and replace `analyst` in **both** calls. Read the reviews and responses in scope, compare to handled revisions and process outstanding items. Verify that the handoff files you read match the watch baseline; if one changed while being read, reconcile again. Use only the reconciled baseline, never a fresh unread baseline inside the background job. These content hashes are internal to change detection in `.agents/.handoff/`; they do not identify project sources or gate task review.
3. Call `pwsh` with `run_in_background: true`, description `Watch Highlight handoff: ROLE`, working directory the same root, and this command. Replace the example `{}` with the exact JSON from step 2 (empty object only for an empty scope):

   ```powershell
   $baseline = @'
   {}
   '@
   & ./.agents/skills/handoff-watch/watch.ps1 -Role analyst -Baseline $baseline
   ```

   Keep the returned job ID. Do not poll the model on a timer. A local loop compares content hashes, including additions and removals; unchanged scans print nothing. Each role starts its own job, so DSH's normal completion notice goes to the right session. Do not send notices to other chats. DSH can defer delivery if the profile limits automatic wakes; report a running job separately from verified delivery. On resuming after a DSH restart, reconcile before starting again.

   To verify delivery in a new role session, run the isolated smoke test once with `run_in_background: true` only after the owner has explicitly approved its documented temporary files under the [file placement rules](../../../docs/architecture.md#правило-размещения-файлов). Without approval, skip the smoke test, not the read-only watch, and report delivery as unverified. Wait for the native `TEST` completion in that same session, then collect it. Do not process the test as a handoff. It uses an empty temporary working copy and never edits live reviews:

   ```powershell
   $ErrorActionPreference = 'Stop'
   $temp = (Resolve-Path -LiteralPath $env:TEMP).Path
   $r = Join-Path $temp ('highlight-watch-test-' + [guid]::NewGuid())
   $agents = Join-Path $r '.agents'
   $handoff = Join-Path $agents '.handoff'
   $d = Join-Path $handoff 'test'
   $marker = Join-Path $r '.handoff-test-fixture'
   $review = Join-Path $d 'requirements-review.md'
   $s = './.agents/skills/handoff-watch/watch.ps1'
   New-Item -ItemType Directory -Path $r | Out-Null
   try {
     New-Item -ItemType Directory -Path $agents | Out-Null
   New-Item -ItemType Directory -Path $handoff | Out-Null
     New-Item -ItemType Directory -Path $d | Out-Null
     New-Item -ItemType File -Path $marker | Out-Null
     $b = & $s -Role analyst -Root $r -Snapshot
     Set-Content -LiteralPath $review -Value 'TEST only'
     & $s -Role analyst -Root $r -Baseline $b -TestFixture
   } finally {
     # Check the created paths and remove only the fixture, never a tree.
     foreach ($path in @($r, $agents, $handoff, $d, $marker, $review)) {
       if (Test-Path -LiteralPath $path) {
         $entry = Get-Item -LiteralPath $path -Force
         if ($entry.FullName -ne $path -or ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
           throw "Unexpected test fixture path: $path"
         }
       }
     }
     foreach ($file in @($review, $marker)) { [IO.File]::Delete($file) }
     foreach ($dir in @($d, $handoff, $agents, $r)) {
       if ([IO.Directory]::Exists($dir)) { [IO.Directory]::Delete($dir) }
     }
   }
   ```
4. On completion collect `job_output`. `HANDOFF` means read the changed paths and their paired files, reconcile finding IDs and contents with existing responses, and act only on new, materially changed or reopened items addressed to this role. A change notification is not a new finding; confirmation alone needs no reply. Group actionable IDs in one handoff, then rearm using steps 2-3, including after a confirmation. `HANDOFF_IDLE` means the final scan found no changes after 30 quiet minutes: accept the single service completion, do not send a separate chat report or restart on that notice. On the next direct user command in this session (even one unrelated to monitoring), role start or explicit handoff, run steps 1-3 automatically: reuse a running watch or reconcile and restart a stopped watch at the one-minute interval. Honor an explicit instruction to keep monitoring off. On error report the reason and do a one-time manual check; never claim a failed job is active.

## Requirements Reviewer without script-file execution

Run the following as ordinary `pwsh` tool commands in the assigned reviewer's own session, not as a saved script. Keep the role and working-copy checks from step 1. In **both** calls begin with this prefix, replacing `h1-mvp` with the verified feature:

```powershell
$ErrorActionPreference = 'Stop'
$feature = 'h1-mvp'
$root = (Resolve-Path '.agents/.handoff').Path
$paths = @("$feature/requirements-review.md", "$feature/requirements-response.md", 'requirements-review-role-feedback.md', 'requirements-review-role-response.md')
function Snapshot {
  $m = @{}
  foreach ($p in $paths) {
    $f = Join-Path $root $p
    if (Test-Path -LiteralPath $f -PathType Leaf) { $m[$p] = (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
  }
  $m
}
```

For the foreground call append `ConvertTo-Json -InputObject (Snapshot) -Compress`. Read and reconcile the pairs in scope; repeat the snapshot to verify that their hashes did not change. For the background call use `run_in_background: true`, repeat the prefix and append the block below. Replace the placeholder with the reconciled JSON, not an unread new snapshot. Reuse an existing running watch rather than starting a second one.

```powershell
$baseline = @'
PASTE_RECONCILED_JSON_HERE
'@
$prev = @{}
(ConvertFrom-Json $baseline).PSObject.Properties | ForEach-Object { $prev[$_.Name] = $_.Value }
$quiet = [Diagnostics.Stopwatch]::StartNew()
while ($true) {
  $now = Snapshot
  $changed = @($paths | Where-Object { $prev[$_] -ne $now[$_] })
  if ($changed.Count) {
    $quiet.Restart()
    $incoming = @($changed | Where-Object { $_ -like '*response.md' })
    if ($incoming.Count) { 'HANDOFF ' + ($incoming -join ', '); break }
  }
  $prev = $now
  $left = 1800 - $quiet.Elapsed.TotalSeconds
  if ($left -le 0) { 'HANDOFF_IDLE'; break }
  $interval = if ($quiet.Elapsed.TotalSeconds -lt 300) { 60 } else { 300 }
  Start-Sleep -Milliseconds ([int][Math]::Ceiling(1000 * [Math]::Min($left, $interval)))
}
```

Check the returned job ID once with nonblocking `job_output`. Report foreground snapshot and live job status separately from verified delivery. Follow step 4 on completion. No other session can verify the reviewer's live job on its behalf.
