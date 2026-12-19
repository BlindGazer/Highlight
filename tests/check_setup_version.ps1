# Both the full guest suite and the standalone removal suite start here after hashing Setup.
[CmdletBinding()]param([Parameter(Mandatory)][string]$Package,[Parameter(Mandatory)][string]$Python)
$ErrorActionPreference = 'Stop'
$expectedVersion = & $Python -I -B -S "$PSScriptRoot/../scripts/release/version.py" check
if ($LASTEXITCODE -ne 0 -or $expectedVersion -isnot [string] -or !$expectedVersion) {
    throw 'Cannot verify Cargo version'
}
$productVersion = (Get-Item -LiteralPath $Package).VersionInfo.ProductVersion
if (!$productVersion -or $productVersion.Trim() -cne $expectedVersion) {
    throw 'Setup version differs from Cargo'
}
return $expectedVersion
