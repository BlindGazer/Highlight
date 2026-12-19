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
# Top-down BGRA32, opaque white with black one-pixel guides and the letters HI.
function New-ReferenceBmp {
 $w=1024; $h=512; $bytes=[byte[]]::new(54+4*$w*$h)
 $bytes[0]=66; $bytes[1]=77
 foreach($pair in @(@(2,$bytes.Length),@(10,54),@(14,40),@(18,$w),@(22,(-$h)),@(34,(4*$w*$h)))) { [BitConverter]::GetBytes([int]$pair[1]).CopyTo($bytes,$pair[0]) }
 $bytes[26]=1; $bytes[28]=32; $white=[byte[]](255,255,255,255); $white.CopyTo($bytes,54); for($n=4;$n -lt $bytes.Length-54;$n*=2){[Array]::Copy($bytes,54,$bytes,54+$n,[Math]::Min($n,$bytes.Length-54-$n))}
 function Ink($x,$y) { $i=54+4*($x+$w*$y); $bytes[$i]=$bytes[$i+1]=$bytes[$i+2]=0 }
 for($x=16;$x -lt 1008;$x++){ Ink $x 32; Ink $x 479 }
 for($y=32;$y -le 479;$y++){ Ink 16 $y; Ink 1007 $y }
 for($i=0;$i -lt 384;$i++){ Ink (560+$i) (64+$i) }
 $rows='10001011111','10001000100','10001000100','11111000100','10001000100','10001000100','10001011111'
 for($y=0;$y -lt 7;$y++){for($x=0;$x -lt 11;$x++){if($rows[$y][$x] -eq '1'){for($j=0;$j -lt 18;$j++){for($k=0;$k -lt 18;$k++){ Ink (128+18*$x+$k) (180+18*$y+$j) }}}}}
 return ,$bytes
}
Assert-Directory $temp
if ($VerifyOnly) {
 Assert-Directory $db; Assert-Directory $draft
 if (([IO.File]::GetAttributes($receipt) -band [IO.FileAttributes]::ReparsePoint) -or [IO.FileInfo]::new($receipt).Length -ne 152 -or [IO.File]::ReadAllText($receipt) -cne (Draft-Record $false)) { throw 'Draft ownership changed' }
 if ((Get-FileHash -LiteralPath $image).Hash -ne 'EF709CC1FA66073E52892B2506AF6F97B32140422B2B72A8AD2AD29240493BB0') { throw 'Unexpected reference pixels or BMP header' }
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
[IO.File]::WriteAllBytes($image,(New-ReferenceBmp))
[IO.File]::WriteAllText($receipt,(Draft-Record $true),[Text.Encoding]::ASCII)
$namespace = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\Highlight.Setup.Tests'); $namespace.Dispose()
$null = New-Item -Path $key
foreach ($entry in $values.GetEnumerator()) { $null = New-ItemProperty -LiteralPath $key -Name $entry.Key -PropertyType String -Value $entry.Value }
Write-Output $root
