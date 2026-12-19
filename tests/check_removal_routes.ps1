# Run on a normal token. Redirect only installation roots, not the uninstaller command.
[CmdletBinding()]param([Parameter(Mandatory)][string]$Package,[Parameter(Mandatory)][string]$PackageHash,[Parameter(Mandatory)][string]$AppHash,[string]$Python='python')
$ErrorActionPreference='Stop'
function Check($condition,$message){if(!$condition){throw $message}}
function Hash($path){(Get-FileHash -LiteralPath $path).Hash}
function Install-TestPackage($PackagePath, $Destination, $TestRoot, $Route) {
    $log = Join-Path $TestRoot 'inno-setup.log'
    try {
        $arguments = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$Destination`" /LOG=`"$log`""
        $process = Start-Process -FilePath $PackagePath -ArgumentList $arguments -Wait -PassThru
        Check ($process.ExitCode -eq 0) "Install failed (route=$Route, Inno Setup exit code=$($process.ExitCode)): $TestRoot"
    } catch {
        Write-Host "Installer trace failed root: $Destination"
        try {
            if (Test-Path -LiteralPath $log -PathType Leaf) {
                Write-Host "Inno Setup log for $Route (last 100 lines):"
                Get-Content -LiteralPath $log -Encoding UTF8 -Tail 100 -ErrorAction Stop | ForEach-Object { Write-Host $_ }
            } else {
                Write-Host "Inno Setup did not create a log for $Route."
            }
        } catch {
            Write-Host "Cannot read the Inno Setup log: $($_.Exception.Message)"
        }
        throw
    } finally {
        try {
            if (Test-Path -LiteralPath $log -PathType Leaf) { Remove-Item -LiteralPath $log -ErrorAction Stop }
        } catch {
            Write-Host "Cannot remove the Inno Setup log: $($_.Exception.Message)"
        }
    }
}

Check (!([Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) 'Expected normal token'
$pkg=(Resolve-Path -LiteralPath $Package).Path;Check ((Hash $pkg) -eq $PackageHash) 'Package hash mismatch';Check (!(Get-Process highlight -ErrorAction SilentlyContinue)) 'Existing Highlight: stop test, do not touch it'
$expectedVersion = & "$PSScriptRoot/check_setup_version.ps1" -Package $pkg -Python $Python
$peBytes=[IO.File]::ReadAllBytes($pkg);$offset=[BitConverter]::ToInt32($peBytes,60);Check ([BitConverter]::ToUInt16($peBytes,$offset+4) -eq 0x8664 -and [BitConverter]::ToUInt16($peBytes,$offset+24) -eq 0x20b) 'Setup is not AMD64 PE32+'
$old=$env:HIGHLIGHT_SETUP_TEST_ROOT
try {
 $cases=@(foreach($route in 'direct','registered'){
  $id=[guid]::NewGuid().ToString('N');$root=Join-Path $env:TEMP "Highlight-Setup-Test-$id";$key="HKCU:\Software\Highlight.Setup.Tests\$id";Check (!(Test-Path $root) -and !(Test-Path $key)) 'Collision';[void][IO.Directory]::CreateDirectory($root);$env:HIGHLIGHT_SETUP_TEST_ROOT=$root
  $app=Join-Path $root 'App path';$exe=Join-Path $app 'highlight.exe';$un=Join-Path $app 'unins000.exe';$programs=Join-Path $root 'Programs';$lnk=Join-Path $programs 'Highlight.lnk'
  Install-TestPackage $pkg $app $root $route
  Check ((Hash $exe) -eq $AppHash) 'Payload mismatch';$unHash=Hash $un
  if ($route -eq 'direct') {
   $pick = Start-Process -FilePath $exe -ArgumentList '--check-document-pick' -Wait -PassThru
   Check ($pick.ExitCode -eq 0) 'Installed document picker self-check failed'
   Check ((Hash $exe) -eq $AppHash) 'App changed during self-check'
  }
  $reg=Get-ItemProperty -LiteralPath $key
  Check ($reg.DisplayVersion -ceq $expectedVersion) 'Registered version differs from Cargo'
  Check ($reg.DisplayName -eq 'Highlight' -and $reg.Publisher -eq 'Highlight contributors') 'Metadata mismatch';Check ($reg.InstallLocation -eq $app -and $reg.DisplayIcon.Trim('"') -eq $exe) 'Location/icon mismatch';Check ($reg.UninstallString -ceq ('"'+$un+'"')) 'Registered command mismatch'
  $link=(New-Object -ComObject WScript.Shell).CreateShortcut($lnk);Check ($link.TargetPath -eq $exe) 'Shortcut target mismatch';$ownBytes=(Get-ChildItem -LiteralPath $app -File|Measure-Object Length -Sum).Sum;$size=[int][math]::Ceiling($ownBytes/1024);Check ($reg.EstimatedSize -eq $size -or $reg.EstimatedSize -eq [math]::Ceiling(($ownBytes+(Get-Item $lnk).Length)/1024)) 'EstimatedSize mismatch'
  & $Python -B "$PSScriptRoot/probe_start_link.py";if($LASTEXITCODE){throw "Private desktop shortcut: $root"};$result=Join-Path $root 'link-pid.txt';$linkPid=[int][IO.File]::ReadAllText($result);Check ($linkPid -gt 0) 'Missing link PID';Write-Host "Shortcut PID $linkPid, executable $exe, EstimatedSize $size";[IO.File]::Delete($result)
  $data=Join-Path $app 'settings/dimming.txt';$draft=Join-Path $root 'user.bmp';$foreign=Join-Path $app 'user.txt';foreach($f in $data,$draft,$foreign){[IO.File]::WriteAllText($f,"test-$id")};$hash=Hash $data
  [pscustomobject]@{Route=$route;Root=$root;Key=$key;Exe=$exe;Un=$un;UnHash=$unHash;Link=$lnk;App=$app;Data=$data;Draft=$draft;Foreign=$foreign;Hash=$hash}
 })
 Check ($cases.Count -eq 2 -and $cases[0].Route -eq 'direct' -and $cases[1].Route -eq 'registered') 'Unexpected case stream'
 foreach($c in $cases){$env:HIGHLIGHT_SETUP_TEST_ROOT=$c.Root
  if($c.Route -eq 'direct'){
   $backup=Join-Path $c.Root 'original-link';$expected=Join-Path $c.Root 'Programs/Highlight.lnk';Check ($c.Link -eq $expected -and !(Test-Path $backup)) 'Unexpected fixture path';$originalHash=Hash $c.Link
   [IO.File]::Move($c.Link,$backup);[IO.File]::WriteAllText($c.Link,'foreign replacement');$foreignHash=Hash $c.Link
   try { & $Python -B "$PSScriptRoot/probe_uninstall_ui.py" direct refuse $c.UnHash;if($LASTEXITCODE){throw 'Missing replacement refusal'};Check ((Hash $c.Link) -eq $foreignHash -and (Hash $c.Exe) -eq $AppHash -and (Test-Path $c.Key)) 'Foreign replacement lost' }
   finally {Check ((Hash $c.Link) -eq $foreignHash -and (Hash $backup) -eq $originalHash) 'Changed test objects';[IO.File]::Delete($c.Link);[IO.File]::Move($backup,$c.Link)}
  };foreach($action in 'cancel','confirm'){
  & $Python -B "$PSScriptRoot/probe_uninstall_ui.py" $c.Route $action $c.UnHash;if($LASTEXITCODE){throw "Dialog: $($c.Root)"}
  if($action -eq 'cancel'){Check ((Hash $c.Exe) -eq $AppHash -and (Hash $c.Un) -eq $c.UnHash -and (Test-Path $c.Key) -and (Test-Path $c.Link)) 'Cancel lost installation'}else{$timer=[Diagnostics.Stopwatch]::StartNew();while((Test-Path $c.Key) -and $timer.Elapsed.TotalSeconds -lt 12){Start-Sleep -Milliseconds 80};foreach($f in $c.Exe,$c.Un,$c.Link,$c.Key){Check (!(Test-Path -LiteralPath $f)) "Removal left $f"}}
  foreach($f in $c.Data,$c.Draft,$c.Foreign){Check ((Hash $f) -eq $c.Hash) 'User data changed'}
 };if($c.Route -eq 'direct'){Check ((Hash $cases[1].Exe) -eq $AppHash -and (Test-Path $cases[1].Key)) 'First uninstall damaged second installation'}}
 foreach($c in $cases){foreach($f in $c.Data,$c.Draft,$c.Foreign){Check ((Hash $f) -eq $c.Hash) 'Changed fixture';[IO.File]::Delete($f)};$config=Join-Path $c.App 'settings/draft-folder.bin';$pics=Join-Path $c.Root 'Pictures';$chosen=Join-Path $pics 'Highlight';if(Test-Path $config){Check ([Text.Encoding]::Unicode.GetString([IO.File]::ReadAllBytes($config)) -eq $chosen) 'Unexpected draft folder';[IO.File]::Delete($config)};foreach($d in $chosen,$pics,(Split-Path $c.Data),(Split-Path $c.Link),$c.App,$c.Root){if(Test-Path -LiteralPath $d){[IO.Directory]::Delete($d)}}};'Both GUI routes passed.'
}finally{$env:HIGHLIGHT_SETUP_TEST_ROOT=$old}
