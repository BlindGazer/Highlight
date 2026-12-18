# Test default and selected paths without changing real Known Folders or Programs.
[CmdletBinding()]param([Parameter(Mandatory)][string]$Package,[Parameter(Mandatory)][string]$Sha256,[Parameter(Mandatory)][string]$Python)
$ErrorActionPreference='Stop';$pkg=(Resolve-Path $Package).Path
function Need($ok,$message){if(!$ok){throw $message}}
Need ((Get-FileHash $pkg).Hash -eq $Sha256) 'Candidate mismatch';Need (!([Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) 'Normal token required'
$previous=$env:HIGHLIGHT_SETUP_TEST_ROOT;$prevPics=$env:HIGHLIGHT_SETUP_TEST_PICTURES
try{foreach($mode in 'defaults','custom','deny','url','pif','directory','highlight.exe','LICENSE.md','unins000.exe','settings'){
 $id=[guid]::NewGuid().ToString('N');$r=Join-Path $env:TEMP "Highlight-Setup-Test-$id";$k="HKCU:\Software\Highlight.Setup.Tests\$id";Need (!(Test-Path $r) -and !(Test-Path $k)) 'Existing fixture';[void][IO.Directory]::CreateDirectory($r);$env:HIGHLIGHT_SETUP_TEST_ROOT=$r;$env:HIGHLIGHT_SETUP_TEST_PICTURES=Join-Path $r 'Redirected Pictures';$a=Join-Path $r 'LocalAppData/Programs/Highlight';$d=Join-Path $env:HIGHLIGHT_SETUP_TEST_PICTURES 'Highlight';$flags='/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
 if($mode -ne 'defaults'){$a=Join-Path $r 'Custom Program';$d=Join-Path $r 'Custom Drafts';$flags+=" /DIR=`"$a`" /DRAFTDIR=`"$d`""}
  if($mode -in 'highlight.exe','LICENSE.md','unins000.exe','settings'){
   [void][IO.Directory]::CreateDirectory($a)
   $other = Join-Path $a $mode
   [IO.File]::WriteAllText($other,$id)
   $p = Start-Process $pkg -ArgumentList $flags -Wait -PassThru
   Need ($p.ExitCode -ne 0 -and !(Test-Path $k) -and !(Test-Path "$r/Programs/Highlight.lnk") -and !(Test-Path $d)) "Installed over $mode"
   Need (@(Get-ChildItem -LiteralPath $a -Force).Count -eq 1 -and [IO.File]::ReadAllText($other) -ceq $id) "Changed occupied folder: $mode"
   [IO.File]::Delete($other)
  }elseif($mode -eq 'directory'){
  $other=Join-Path $r 'Programs/Highlight';[void][IO.Directory]::CreateDirectory($other);$marker=Join-Path $other 'user.txt';[IO.File]::WriteAllText($marker,$id);$p=Start-Process $pkg -ArgumentList $flags -Wait -PassThru;Need ($p.ExitCode -ne 0 -and [IO.File]::ReadAllText($marker) -ceq $id -and !(Test-Path $k) -and !(Test-Path $a)) 'Unexpected directory alias mutation';[IO.File]::Delete($marker)
 }elseif($mode -in 'url','pif'){
  $programs=Join-Path $r 'Programs';[void][IO.Directory]::CreateDirectory($programs);$other=Join-Path $programs "Highlight.$mode";[IO.File]::WriteAllText($other,"preserve-$id");$before=(Get-FileHash $other).Hash;$p=Start-Process $pkg -ArgumentList $flags -Wait -PassThru;Need ($p.ExitCode -ne 0 -and (Get-FileHash $other).Hash -eq $before -and !(Test-Path $k) -and !(Test-Path $a)) 'Unexpected overwrite or installation';[IO.File]::Delete($other)
 }elseif($mode -eq 'deny'){
  [void][IO.Directory]::CreateDirectory($a);$orig=Get-Acl -LiteralPath $a;$deny=Get-Acl -LiteralPath $a;$rule=New-Object Security.AccessControl.FileSystemAccessRule([Security.Principal.WindowsIdentity]::GetCurrent().User,'CreateFiles,CreateDirectories','Deny');$deny.AddAccessRule($rule);Set-Acl -LiteralPath $a -AclObject $deny
  try{$p=Start-Process $pkg -ArgumentList $flags -Wait -PassThru;Need ($p.ExitCode -ne 0 -and !(Test-Path $k) -and !(Test-Path "$r/Programs/Highlight.lnk") -and !(Test-Path $d)) 'Failed installation left effects'}finally{Set-Acl -LiteralPath $a -AclObject $orig}
 }else{
  $p=Start-Process $pkg -ArgumentList $flags -Wait -PassThru;Need ($p.ExitCode -eq 0 -and (Get-ItemProperty $k).InstallLocation -eq $a) 'Wrong installed location';$setting="$a/settings/draft-folder.bin";Need (([Text.Encoding]::Unicode.GetString([IO.File]::ReadAllBytes($setting))) -eq $d -and (Test-Path $d -PathType Container)) 'Wrong drafts path'
   Need ((Get-FileHash -LiteralPath "$a/LICENSE.md").Hash -eq (Get-FileHash -LiteralPath "$PSScriptRoot/../LICENSE.md").Hash) 'Installed license mismatch'
   & $Python -B "$PSScriptRoot/probe_start_link.py";Need ($LASTEXITCODE -eq 0) 'Selected folder not effective after launch';$pfile=Join-Path $r 'link-pid.txt';Write-Host "Startup PID $([IO.File]::ReadAllText($pfile))";[IO.File]::Delete($pfile)
  & $Python -B "$PSScriptRoot/probe_uninstall_ui.py" registered confirm (Get-FileHash "$a/unins000.exe").Hash;Need ($LASTEXITCODE -eq 0 -and !(Test-Path $k)) 'Removal failed';Need ([IO.Path]::GetFullPath($setting).StartsWith($r+'\')) 'Unexpected cleanup';[IO.File]::Delete($setting)
 };$dirs=@(Get-ChildItem -LiteralPath $r -Directory -Recurse|Sort-Object { $_.FullName.Length } -Descending);foreach($sub in $dirs){Need ($sub.FullName.StartsWith($r+'\') -and !(($sub.Attributes -band [IO.FileAttributes]::ReparsePoint))) 'Invalid test path';[IO.Directory]::Delete($sub.FullName)};Need ($r -eq "$env:TEMP\Highlight-Setup-Test-$id") 'Invalid root';[IO.Directory]::Delete($r);Write-Host "$mode passed, test registration $id"
}}finally{$env:HIGHLIGHT_SETUP_TEST_ROOT=$previous;$env:HIGHLIGHT_SETUP_TEST_PICTURES=$prevPics}
