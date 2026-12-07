# Exercise only a disposable installation and its separate test registry key.
[CmdletBinding()]param([Parameter(Mandatory)][string]$Package,[Parameter(Mandatory)][string]$ExpectedPackage,[Parameter(Mandatory)][string]$ExpectedApp,[switch]$CheckDocumentPick)
$ErrorActionPreference='Stop'
if (([Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)){throw 'Run the installer probe without elevation.'}
function Require($ok,[string]$reason){if(!$ok){throw $reason}}
$pkg=(Resolve-Path -LiteralPath $Package).Path
Require ((Get-FileHash -LiteralPath $pkg).Hash -eq $ExpectedPackage) 'Wrong package SHA-256'
$project=(Resolve-Path "$PSScriptRoot/..").Path
Require ((Get-FileHash -LiteralPath "$project/target/local-preview/current/highlight.exe").Hash -eq $ExpectedApp) 'Wrong current SHA-256'
$bytes=[IO.File]::ReadAllBytes($pkg);$pe=[BitConverter]::ToInt32($bytes,60);Require ([BitConverter]::ToUInt16($bytes,$pe+4) -eq 0x8664) 'Not AMD64'
$assembly=[Reflection.Assembly]::Load($bytes);$resources=@($assembly.GetManifestResourceNames()|Sort-Object);Require (($resources -join '|') -eq 'highlight.exe|LICENSE.md') 'Unexpected embedded files'
function ResourceHash([string]$name){$stream=$assembly.GetManifestResourceStream($name);$h=[Security.Cryptography.SHA256]::Create();try{[BitConverter]::ToString($h.ComputeHash($stream)).Replace('-','')}finally{$h.Dispose();$stream.Dispose()}}
Require ((ResourceHash 'highlight.exe') -eq $ExpectedApp) 'Embedded EXE mismatch';Require ((ResourceHash 'LICENSE.md') -eq (Get-FileHash "$project/LICENSE.md").Hash) 'License mismatch'
$version=[regex]::Match((Get-Content -Raw -LiteralPath "$project/Cargo.toml"),'(?m)^version = "([^"]+)"').Groups[1].Value;Require ((Get-Item -LiteralPath $pkg).VersionInfo.ProductVersion -eq $version) 'Wrong package version'
$id=[Guid]::NewGuid().ToString('N');$root=Join-Path $env:TEMP "Highlight-Setup-Test-$id";$key="HKCU:\Software\Highlight.Setup.Tests\$id";$app=Join-Path $root 'App path';Require (!(Test-Path -LiteralPath $root) -and !(Test-Path -LiteralPath $key)) 'Temporary path already exists';[void][IO.Directory]::CreateDirectory($app)
function Run([string]$action){$p=Start-Process -FilePath $pkg -ArgumentList "$action `"$app`"" -Wait -PassThru;return $p.ExitCode}
function Hash([string]$path){(Get-FileHash -LiteralPath $path).Hash}
$exe=Join-Path $app 'highlight.exe';$settings=Join-Path $app 'settings';$draft=Join-Path $root 'user draft.bmp';$foreign=Join-Path $app 'my data.txt'
# Do not recursively delete anything on failure. Preserve the exact disposable evidence.
try {
 [IO.File]::WriteAllText($exe,'foreign EXE');$before=Hash $exe;Require ((Run '--test-install') -ne 0) 'Overwrote a foreign EXE';Require ((Hash $exe) -eq $before) 'Foreign EXE changed';Require (!(Test-Path -LiteralPath $key)) 'Registered failed install';[IO.File]::Delete($exe)
 foreach($blocked in 'LICENSE.md','Highlight-Uninstall.exe','settings'){$collision=Join-Path $app $blocked;[IO.File]::WriteAllText($collision,'keep collision');$ch=Hash $collision;Require ((Run '--test-install') -ne 0) "Did not refuse collision: $blocked";Require ((Hash $collision) -eq $ch -and !(Test-Path -LiteralPath $key) -and !(Test-Path -LiteralPath $exe)) "Partial install after collision: $blocked";[IO.File]::Delete($collision)}
 [IO.File]::WriteAllText($foreign,'keep me');[IO.File]::WriteAllText($draft,'preserved image');$fh=Hash $foreign;$dh=Hash $draft
 Require ((Run '--test-install') -eq 0) 'Install failed';Require ((Hash $exe) -eq $ExpectedApp) 'Installed executable mismatch';Require (Test-Path -LiteralPath $key) 'Missing test registration'
 Require ((Hash (Join-Path $app 'Highlight-Uninstall.exe')) -eq $ExpectedPackage) 'Installed uninstaller mismatch';Require ((Hash (Join-Path $app 'LICENSE.md')) -eq (ResourceHash 'LICENSE.md')) 'Installed license mismatch';Require (!(Compare-Object @('highlight.exe','Highlight-Uninstall.exe','LICENSE.md','my data.txt','settings') @((Get-ChildItem -LiteralPath $app -Force).Name))) 'Unexpected install contents'
 if($CheckDocumentPick){$pick=Start-Process -FilePath $exe -ArgumentList '--check-document-pick' -Wait -PassThru;Require ($pick.ExitCode -eq 0) 'Installed document picker self-check failed';Require ((Hash $exe) -eq $ExpectedApp) 'App changed during self-check'}
 $reg=Get-ItemProperty -LiteralPath $key;Require ($reg.DisplayVersion -eq $version) 'Registration version mismatch';Require ($reg.InstallLocation -eq $app) 'Registration target mismatch';Require (![string]::IsNullOrWhiteSpace($reg.UninstallString)) 'Missing uninstall command'
 [void][IO.Directory]::CreateDirectory($settings);$data=Join-Path $settings 'dimming.txt';[IO.File]::WriteAllText($data,'37');$sh=Hash $data
 $split=[regex]::Match($reg.UninstallString,'^"([^"]+)" (.+)$');Require ($split.Success -and $split.Groups[1].Value -eq (Join-Path $env:WINDIR 'System32/WindowsPowerShell/v1.0/powershell.exe').Replace('/','\')) 'Unexpected uninstall executable';$u=Start-Process -FilePath $split.Groups[1].Value -ArgumentList $split.Groups[2].Value -Wait -PassThru;Require ($u.ExitCode -eq 0) 'Registered uninstall failed';Require (!(Test-Path -LiteralPath $exe) -and !(Test-Path -LiteralPath $key)) 'Uninstall left executable or registration';Require ((Hash $foreign) -eq $fh -and (Hash $data) -eq $sh -and (Hash $draft) -eq $dh) 'Uninstall changed user data'
 Require (((Get-ChildItem -LiteralPath $app -Force|Sort-Object Name).Name -join '|') -eq 'my data.txt|settings') 'Uninstall left package files'
 foreach($f in $data,$draft,$foreign){[IO.File]::Delete($f)};foreach($d in $settings,$app,$root){[IO.Directory]::Delete($d)}
 "Verified x64 $version; package=$ExpectedPackage; payload=$ExpectedApp; disposable install/refusal/uninstall passed."
} catch {throw "Disposable evidence: $root ($key): $_"}
