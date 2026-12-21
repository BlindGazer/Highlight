# Package a local reviewed preview or the EXE just built on this Actions runner.
[CmdletBinding(DefaultParameterSetName='Preview')]
param(
    [Parameter(Mandatory,ParameterSetName='Preview')][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedSha256,
    [Parameter(Mandatory,ParameterSetName='Actions')][switch]$FromBuild
)
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/..").Path;$app=Join-Path $root 'target/local-preview/current/highlight.exe';$license=Join-Path $root 'LICENSE.md'
if($FromBuild){
    if($env:GITHUB_ACTIONS -ne 'true'){throw 'FromBuild requires GitHub Actions'}
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $app))
    [IO.File]::Copy((Join-Path $root 'target/release/highlight.exe'),$app,$true)
}elseif((Get-FileHash $app).Hash -ne $ExpectedSha256){throw 'Wrong preview bytes'}
$tool=Join-Path $root 'target/toolchain/inno';[void][IO.Directory]::CreateDirectory($tool)
$file=Join-Path $tool 'Tools.InnoSetup.7.1.1.nupkg';$sha='116CC1548C861F2F9BB9AEF9B3017ED834E49804B6435853A8B6BA2E8F76BA67'
if(!(Test-Path -LiteralPath $file)){Invoke-WebRequest -UseBasicParsing -Uri 'https://api.nuget.org/v3-flatcontainer/tools.innosetup/7.1.1/tools.innosetup.7.1.1.nupkg' -OutFile $file}
if((Get-FileHash $file).Hash -ne $sha){throw 'Wrong compiler archive'}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive=[IO.Compression.ZipFile]::OpenRead($file)
try{foreach($entry in $archive.Entries){if(!$entry.FullName.StartsWith('tools/') -or !$entry.Name){continue};$dst=[IO.Path]::GetFullPath((Join-Path $tool $entry.FullName));if(!$dst.StartsWith(($tool+'\tools\'),[StringComparison]::OrdinalIgnoreCase)){throw 'Unexpected archive path'};[void][IO.Directory]::CreateDirectory((Split-Path -Parent $dst));[IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$dst,$true)}}finally{$archive.Dispose()}
$iscc=Join-Path $tool 'tools/ISCC.exe';$version=[regex]::Match((Get-Content -Raw "$root/Cargo.toml"),'(?m)^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?)"').Groups[1].Value;if(!$version){throw 'Missing version'}
$out=Join-Path $root 'target/local-preview/package';[void][IO.Directory]::CreateDirectory($out);$stage=Join-Path $out ([guid]::NewGuid().ToString('N'));[void][IO.Directory]::CreateDirectory($stage);$artifact='Highlight-Setup-x64.exe'
try{
 & $iscc --quiet-progress "--define=AppPayload=$app" "--define=LicenseFile=$license" "--define=AppVersion=$version" "--define=OutputDir=$stage" "--output-dir=$stage" "--output-filename=Highlight-Setup-x64" "$PSScriptRoot/Highlight.iss"
 if($LASTEXITCODE){throw "ISCC exit $LASTEXITCODE"}
 $built=Join-Path $stage $artifact;if(!(Test-Path $built -PathType Leaf)){throw 'Package not created'}
 if(!$FromBuild){
  if((Get-FileHash $app).Hash -ne $ExpectedSha256){throw 'Preview changed during build'}
  $candidate=(Get-FileHash -LiteralPath $built).Hash
 }
 $destination=Join-Path $out $artifact
 [IO.File]::Copy($built,$destination,$true)
 if(!$FromBuild){
  $copied=Get-FileHash -LiteralPath $destination
  if($copied.Hash -ne $candidate){throw 'Package changed during copy'}
  $copied
 }
}finally{if((Split-Path -Parent $stage) -ne $out -or (Split-Path -Leaf $stage) -notmatch '^[0-9a-f]{32}$'){throw 'Unexpected staging path'};[IO.File]::Delete((Join-Path $stage $artifact));[IO.Directory]::Delete($stage)}
