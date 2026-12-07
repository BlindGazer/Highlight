# Run sequentially as the ordinary desktop user. No production install locations are used.
[CmdletBinding()]param([Parameter(Mandatory)][string]$Package,[Parameter(Mandatory)][string]$Sha256,[Parameter(Mandatory)][string]$Python,[Parameter(Mandatory)][string]$Evidence)
$ErrorActionPreference='Stop';$pkg=(Resolve-Path $Package).Path
if((Get-FileHash $pkg).Hash -ne $Sha256){throw 'Wrong candidate'}
if(Test-Path -LiteralPath $Evidence){throw 'Evidence location already exists'};[void][IO.Directory]::CreateDirectory($Evidence)
& $Python -B "$PSScriptRoot/probe_install_welcome.py" --exe $pkg --sha256 $Sha256 --out (Join-Path $Evidence 'welcome');if($LASTEXITCODE){throw 'Welcome evidence failed'}
& "$PSScriptRoot/check_dir_rollback.ps1" -Package $pkg -Sha256 $Sha256
foreach($test in 'check_install_paths','check_legacy_migration'){& "$PSScriptRoot/$test.ps1" -Package $pkg -Sha256 $Sha256 -Python $Python}
foreach($legacy in $false,$true){foreach($fail in $false,$true){& "$PSScriptRoot/check_late_registration.ps1" -Package $pkg -Sha256 $Sha256 -Python $Python -Legacy:$legacy -FailRegistration:$fail}}
& "$PSScriptRoot/check_late_registration.ps1" -Package $pkg -Sha256 $Sha256 -Python $Python -FailRegistration -ExistingEmptyApp
Remove-Item Env:HIGHLIGHT_SETUP_TEST_ROOT -ErrorAction SilentlyContinue
& "$PSScriptRoot/check_removal_routes.ps1" -Package $pkg -PackageHash $Sha256 -AppHash '3E763ADA8240EE328535E6D5FFC0144DCB9B47567E993B4D0F565F001B35DCBC' -Python $Python
if((Get-FileHash $pkg).Hash -ne $Sha256){throw 'Candidate changed'};Write-Host "Suite complete: $Sha256"
