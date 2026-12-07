# Alpha.7 baseline only. Never use the production uninstall key or a real Start folder.
[CmdletBinding()]param([Parameter(Mandatory)][ValidateSet('Prepare','Remove')][string]$Action,[Parameter(Mandatory)][guid]$Id)
$ErrorActionPreference='Stop'
if(([Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)){throw 'Use a non-elevated token.'}
$package=Join-Path $PSScriptRoot '../target/local-preview/package/Highlight-Setup-x64.exe'
$pkgHash='08328865DEC5AEC35241C09DB29C1C9F5CAAE03DDCA38CEFF8890D0E3B70CB13';$appHash='3E763ADA8240EE328535E6D5FFC0144DCB9B47567E993B4D0F565F001B35DCBC'
function Verify($file,$hash){if((Get-FileHash -LiteralPath $file).Hash -ne $hash){throw "Wrong file: $file"}}
Verify $package $pkgHash
$name=$Id.ToString('N');$root=Join-Path $env:TEMP "Highlight-Setup-Test-$name";$app=Join-Path $root 'App path';$key="HKCU:\Software\Highlight.Setup.Tests\$name";$exe=Join-Path $app 'highlight.exe';$un=Join-Path $app 'Highlight-Uninstall.exe'
if($Action -eq 'Prepare'){
 if((Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath $key)){throw 'Existing test fixture'}
 [void][IO.Directory]::CreateDirectory($root);$p=Start-Process $package -ArgumentList "--test-install `"$app`"" -Wait -PassThru;if($p.ExitCode){throw 'Test install failed'}
}
Verify $exe $appHash;Verify $un $pkgHash;$record=Get-ItemProperty -LiteralPath $key;if($record.InstallLocation -ne $app){throw 'Wrong install location'}
if($Action -eq 'Remove'){
 $ps=Join-Path $env:windir 'System32\WindowsPowerShell\v1.0\powershell.exe';$prefix='"'+$ps+'" -NoProfile -NonInteractive -STA -EncodedCommand ';$cmd=$record.UninstallString;if(!$cmd.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)){throw 'Unexpected registered executable'}
 $script=[Text.Encoding]::Unicode.GetString([Convert]::FromBase64String($cmd.Substring($prefix.Length)))
 # Only execute the exact command produced by the hash-pinned legacy package for THIS fixture.
 $expected='$ErrorActionPreference=''Stop'';try{$b=[IO.File]::ReadAllBytes(''{0}'');if([BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($b)).Replace(''-'','''') -ne ''{1}''){throw ''Highlight: неверная контрольная сумма''};$a=[Reflection.Assembly]::Load($b);exit $a.EntryPoint.Invoke($null,(,[string[]]@(''--test-uninstall'',''{2}'')))}catch{Write-Error $_;exit 1}'
 $expected=$expected.Replace('{0}',$un.Replace("'","''")).Replace('{1}',$pkgHash).Replace('{2}',$app.Replace("'","''"));if($script -cne $expected){throw 'Unexpected test command'}
 $p=Start-Process $ps -ArgumentList $cmd.Substring($ps.Length+3) -Wait -PassThru;if($p.ExitCode -or (Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $exe) -or (Test-Path -LiteralPath $un)){throw 'Test removal failed'}
 # Only remove empty, known directories. Leave any evidence or data for inspection.
 foreach($d in @((Join-Path $app 'settings'),$app,$root)){if((Test-Path -LiteralPath $d) -and !(Get-ChildItem -Force -LiteralPath $d)){[IO.Directory]::Delete($d)}}
}
"$Action OK: $app ; separate registration $name"
