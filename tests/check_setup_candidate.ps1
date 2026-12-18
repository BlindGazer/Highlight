#Requires -Version 7.2
#Requires -PSEdition Core
# Run sequentially as the ordinary desktop user. No production install locations are used.
[CmdletBinding()]param([Parameter(Mandatory)][string]$Package,[Parameter(Mandatory)][string]$Sha256,[Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$AppSha256,[Parameter(Mandatory)][string]$Python,[Parameter(Mandatory)][string]$Evidence)
$ErrorActionPreference='Stop';$pkg=(Resolve-Path -LiteralPath $Package).Path
if((Get-FileHash -LiteralPath $pkg).Hash -ne $Sha256){throw 'Wrong candidate'}
# Check the finished package against the project before creating evidence or starting Setup.
$null = & "$PSScriptRoot/check_setup_version.ps1" -Package $pkg -Python $Python
if(Test-Path -LiteralPath $Evidence){throw 'Evidence location already exists'};[void][IO.Directory]::CreateDirectory($Evidence)
& $Python -B "$PSScriptRoot/probe_install_welcome.py" --exe $pkg --sha256 $Sha256 --out (Join-Path $Evidence 'welcome');if($LASTEXITCODE){throw 'Welcome evidence failed'}
& "$PSScriptRoot/check_dir_rollback.ps1" -Package $pkg -Sha256 $Sha256
& "$PSScriptRoot/check_install_paths.ps1" -Package $pkg -Sha256 $Sha256 -Python $Python
& "$PSScriptRoot/check_legacy_migration.ps1" -Package $pkg -Sha256 $Sha256 -AppSha256 $AppSha256 -Python $Python
foreach($legacy in $false,$true){foreach($fail in $false,$true){& "$PSScriptRoot/check_late_registration.ps1" -Package $pkg -Sha256 $Sha256 -Python $Python -Legacy:$legacy -FailRegistration:$fail}}
& "$PSScriptRoot/check_late_registration.ps1" -Package $pkg -Sha256 $Sha256 -Python $Python -FailRegistration -ExistingEmptyApp
Remove-Item Env:HIGHLIGHT_SETUP_TEST_ROOT -ErrorAction SilentlyContinue
& "$PSScriptRoot/check_removal_routes.ps1" -Package $pkg -PackageHash $Sha256 -AppHash $AppSha256 -Python $Python
if((Get-FileHash -LiteralPath $pkg).Hash -ne $Sha256){throw 'Candidate changed'};Write-Host "Suite complete: $Sha256"
