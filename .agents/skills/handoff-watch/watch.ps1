param(
 [Parameter(Mandatory)][ValidateSet('analyst','developer','requirements-reviewer','code-reviewer')][string]$Role,
 [string]$Feature, [switch]$Snapshot, [string]$Baseline,
 [string]$Root=(Get-Location).Path, [switch]$TestFixture
)
$ErrorActionPreference='Stop'
$Root=(Resolve-Path -LiteralPath $Root).Path
if ($TestFixture -and !(Test-Path -LiteralPath (Join-Path $Root '.handoff-test-fixture'))) { throw 'Test fixture marker missing' }
if ($Role -ne 'analyst' -and (!$Feature -or $Feature -match '(^/|\\|:|(?:^|/)\.{1,2}(?:/|$))')) {throw 'Provide the verified feature key'}
if ($Role -eq 'developer' -and $Feature -notmatch '^[a-zA-Z0-9][a-zA-Z0-9_-]*$') {throw 'Provide a single feature key'}
$dir=Join-Path $Root '.agents/.handoff'
function Scan {
 $map=@{}
 if ($Role -eq 'developer') {
  $p="$Feature/analyst-to-developer.md"; $file=Join-Path $dir $p
  if(Test-Path -LiteralPath $file -PathType Leaf){$map[$p]=(Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash}
  return $map
 }
 if(Test-Path -LiteralPath $dir){foreach($f in Get-ChildItem -LiteralPath $dir -Recurse -Force -File){
  $p=$f.FullName.Substring($dir.Length+1).Replace('\','/')
  $kind=switch ($Role){
   analyst {'all'}
   'requirements-reviewer' {if($p -in @("$Feature/requirements-review.md","$Feature/requirements-response.md",'requirements-review-role-feedback.md','requirements-review-role-response.md')){'req'}}
   'code-reviewer' {if($p -in @("$Feature/code-review.md","$Feature/code-response.md",'code-review-role-feedback.md','code-review-role-response.md')){'code'}}
  }
  if($kind){$map[$p]=(Get-FileHash -Algorithm SHA256 -LiteralPath $f.FullName).Hash}
 }};return $map
}
function Incoming($p){switch($Role){
 analyst {return ($p -notmatch '(^|/)(?:requirements-response|analyst-to-developer)\.md$|^[^/]+-role-response\.md$')}
 developer {return $p -eq "$Feature/analyst-to-developer.md"}
 default {return $p -match 'response\.md$'}
}}
if($Snapshot){ConvertTo-Json -InputObject (Scan) -Compress;return}
if(!$Baseline){throw 'Missing reconciled baseline JSON'}
$prev=@{}; (ConvertFrom-Json -InputObject $Baseline).PSObject.Properties | ForEach-Object {$prev[$_.Name]=$_.Value}
$unit=if($TestFixture){0.1}else{60};$quiet=[Diagnostics.Stopwatch]::StartNew()
# Prevent duplicate watchers for this role and working copy (including a second session).
$sha=[Security.Cryptography.SHA256]::Create();try{$key=[BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes("$($Root.ToLowerInvariant())|$Role|$Feature")))}finally{$sha.Dispose()}
$lock=New-Object Threading.Mutex($false,"Local\Highlight-watch-$key");$held=$false
try{try{$held=$lock.WaitOne(0)}catch [Threading.AbandonedMutexException]{$held=$true};if(!$held){throw 'Role watch already running'}
 while($true){$now=Scan;$changed=@(@($prev.Keys)+@($now.Keys)|Sort-Object -Unique|Where-Object {$prev[$_] -ne $now[$_]});if($changed.Count){$quiet.Restart();$events=@(foreach($p in $changed){if(Incoming $p){[ordered]@{path=$p;sha256=$now[$p]}}});if($events.Count){$tag=if($TestFixture){'TEST - no review requested'}else{'HANDOFF - reconcile revision'}; $tag;ConvertTo-Json -InputObject $events -Compress;return}};$prev=$now
 $remaining=30*$unit-$quiet.Elapsed.TotalSeconds;if($remaining -le 0){'HANDOFF_IDLE - stopped; do not rearm';return};$delay=if($quiet.Elapsed.TotalSeconds -lt 5*$unit){$unit}else{5*$unit};Start-Sleep -Milliseconds ([int][Math]::Ceiling(1000*[Math]::Min($delay,$remaining)))
 }
}finally{if($held){$lock.ReleaseMutex()};$lock.Dispose()}
