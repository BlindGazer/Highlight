#requires -PSEdition Core
#requires -Version 7.2
# Synthetic alpha.7 state; neither placeholder executable is runnable.
[CmdletBinding()]param([Parameter(Mandatory)][guid]$Id, [switch]$Disabled, [switch]$VerifyOnly)
$ErrorActionPreference = 'Stop'
$token = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if ($token.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Expected ordinary token' }
$temp = [IO.Path]::GetFullPath($env:TEMP)
if ($temp -notmatch '^[A-Za-z]:\\' -or [IO.DriveInfo]::new([IO.Path]::GetPathRoot($temp)).DriveFormat -ne 'NTFS') { throw 'Expected local NTFS TEMP' }
$idN = $Id.ToString('N'); $root = Join-Path $temp "Highlight-Setup-Test-$idN"
$key = "HKCU:\Software\Highlight.Setup.Tests\$idN"
$app = Join-Path $root 'App path'; $db = Join-Path $app 'settings'; $draft = Join-Path $root 'old drafts'
$stem = "Highlight-$idN-00000000"; $image = Join-Path $draft "$stem.bmp"; $receipt = Join-Path $db "$stem.receipt"
# No historical source, compiler outputs or subprocesses. Read identity and digest from one handle.
if (-not ('HighlightFixtureNtfs' -as [type])) {
 Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using Microsoft.Win32.SafeHandles;
public static class HighlightFixtureNtfs {
 [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern SafeFileHandle CreateFileW(string path,uint access,uint share,IntPtr sa,uint disposition,uint flags,IntPtr template);
 [DllImport("kernel32.dll", SetLastError=true)] static extern bool DeviceIoControl(SafeFileHandle h,uint code,IntPtr input,uint size,[Out] byte[] data,uint length,out uint count,IntPtr overlap);
 [DllImport("kernel32.dll", SetLastError=true)] static extern bool GetFileInformationByHandle(SafeFileHandle h,[Out] uint[] info);
 static string Hex(byte[] b,int n) { return BitConverter.ToString(b,0,n).Replace("-","").ToLowerInvariant(); }
 public static string Record(string path,bool dir,bool objectId,bool create) {
  using(var h=CreateFileW(path, dir ? (create ? 0x180u : 0x80u) : 0x80000000u,1,IntPtr.Zero,3,0x02200000,IntPtr.Zero)) {
   var i=new uint[13]; if(h.IsInvalid || !GetFileInformationByHandle(h,i)) throw new Win32Exception(Marshal.GetLastWin32Error());
   if((i[0]&0x410)!=(dir?0x10:0) || (!dir && i[10]!=1)) throw new IOException("Unexpected fixture object");
   string prefix="";
   if(objectId) { var b=new byte[64]; uint n; if(!DeviceIoControl(h,create?0x900c0u:0x9009cu,IntPtr.Zero,0,b,64,out n,IntPtr.Zero)) throw new Win32Exception(Marshal.GetLastWin32Error()); if(n!=64) throw new IOException("Short object ID"); prefix=Hex(b,16); }
   if(dir) return prefix;
   using(var f=new FileStream(h,FileAccess.Read)) using(var sha=SHA256.Create()) return prefix+i[7].ToString("x8")+i[11].ToString("x8")+i[12].ToString("x8")+Hex(sha.ComputeHash(f),32);
  }
 }
}
'@
}
function Assert-Directory($path) {
 for ($d = [IO.DirectoryInfo]::new($path); $null -ne $d; $d = $d.Parent) {
  if (!$d.Exists -or ($d.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Unsafe directory: $d" }
 }
}
function Draft-Record([bool]$create) {
 [HighlightFixtureNtfs]::Record($draft,$true,$true,$create) + [HighlightFixtureNtfs]::Record($image,$false,$true,$create)
}
Assert-Directory $temp
if ($VerifyOnly) {
 Assert-Directory $db; Assert-Directory $draft
 if (([IO.File]::GetAttributes($receipt) -band [IO.FileAttributes]::ReparsePoint) -or [IO.FileInfo]::new($receipt).Length -ne 152 -or [IO.File]::ReadAllText($receipt) -cne (Draft-Record $false)) { throw 'Draft ownership changed' }
 return
}
if ((Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath $key)) { throw 'Existing fixture' }
foreach ($dir in $root,$app,$db,$draft) { $null = New-Item -Path $dir -ItemType Directory; Assert-Directory $dir }
$names = 'highlight.exe','LICENSE.md','Highlight-Uninstall.exe'
$values = @{DisplayVersion='0.1.0-alpha.7'; DisplayName='Highlight'; InstallLocation=$app; DisplayIcon="$app\highlight.exe"; UninstallString=('"'+$app+'\Highlight-Uninstall.exe"')}
for ($i=0; $i -lt $names.Length; $i++) {
 $file = Join-Path $app $names[$i]; [IO.File]::WriteAllText($file,"Synthetic legacy payload: $($names[$i])")
 $values["Owned$i"] = [HighlightFixtureNtfs]::Record($file,$false,$false,$false)
}
$value = if ($Disabled) { '' } else { $draft }
[IO.File]::WriteAllBytes("$db\draft-folder.bin",[Text.Encoding]::Unicode.GetBytes($value))
[IO.File]::WriteAllText("$db\dimming.txt",'37')
# 54-byte BMP header (2x2 top-down, BGRA32) followed by four pixels.
$bmp = '424d4600000000000000360000002800000002000000feffffff010020000000000010000000000000000000000000000000000000008040100010c0ff0000c020006030d000'
[IO.File]::WriteAllBytes($image,[Convert]::FromHexString($bmp))
[IO.File]::WriteAllText($receipt,(Draft-Record $true),[Text.Encoding]::ASCII)
$namespace = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\Highlight.Setup.Tests'); $namespace.Dispose()
$null = New-Item -Path $key
foreach ($entry in $values.GetEnumerator()) { $null = New-ItemProperty -LiteralPath $key -Name $entry.Key -PropertyType String -Value $entry.Value }
Write-Output $root
