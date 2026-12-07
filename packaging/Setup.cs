using System;
using System.IO;
using System.Text;
using System.Linq;
using System.Reflection;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Runtime.InteropServices;
using System.Collections.Generic;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;
using System.Windows.Forms;

internal static class Setup {
    const string ProductKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\Highlight";
    const string TestPrefix = "Highlight-Setup-Test-";
    static readonly string[] Names = {"highlight.exe", "LICENSE.md", "Highlight-Uninstall.exe"};
    static Assembly Package { get { return typeof(Setup).Assembly; } }
    static string Version { get { return ((AssemblyInformationalVersionAttribute)Attribute.GetCustomAttribute(Package, typeof(AssemblyInformationalVersionAttribute))).InformationalVersion; } }
    static Exception Fail(string s) { return new IOException(s); }
    static bool Same(string a, string b) { return String.Equals(a,b,StringComparison.OrdinalIgnoreCase); }
    static string Local(string p) {
        if (String.IsNullOrWhiteSpace(p) || !System.Text.RegularExpressions.Regex.IsMatch(p,@"^[A-Za-z]:\\") || p.Substring(2).Contains(":")) throw Fail("Нужен полный путь на локальном диске.");
        p=p.TrimEnd('\\'); string full=Path.GetFullPath(p);
        if (!Same(full,p) || full.Length<4 || full.Split('\\').Any(n=>n.EndsWith(".")||n.EndsWith(" ")) || new DriveInfo(Path.GetPathRoot(p)).DriveType!=DriveType.Fixed) throw Fail("Недопустимый путь установки.");
        return full;
    }
    static string Key(string path, bool test) {
        if (!test) return ProductKey;
        var parent=Directory.GetParent(path); Guid id;
        if (parent==null || parent.Parent==null || !Same(parent.Parent.FullName.TrimEnd('\\'),Path.GetTempPath().TrimEnd('\\')) || !parent.Name.StartsWith(TestPrefix,StringComparison.Ordinal) || !Guid.TryParseExact(parent.Name.Substring(TestPrefix.Length),"N",out id) || !parent.Exists) throw Fail("Нужна созданная одноразовая тестовая папка.");
        return @"Software\Highlight.Setup.Tests\"+id.ToString("N");
    }
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern SafeFileHandle CreateFile(string name,uint access,uint share,IntPtr security,uint mode,uint flags,IntPtr template);
    [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetFileInformationByHandle(SafeFileHandle h,[Out] uint[] info);
    [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetFileInformationByHandle(SafeFileHandle h,int cls,ref byte info,uint size);
    static Exception WinErr() {return new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());}
    static uint[] Info(SafeFileHandle h) { var info=new uint[13]; if(!GetFileInformationByHandle(h,info)) throw WinErr(); return info; }
    static void Delete(SafeFileHandle h) { byte yes=1; if(!SetFileInformationByHandle(h,4,ref yes,1))throw WinErr(); }
    sealed class Pins : IDisposable {
        readonly List<SafeFileHandle> held=new List<SafeFileHandle>();
        internal void Pin(string path,bool create) {
            var parts=new Stack<string>(); for(var d=new DirectoryInfo(path);d!=null;d=d.Parent)parts.Push(d.FullName);
            while(parts.Count>0){string name=parts.Pop(); if(create&&!Directory.Exists(name))Directory.CreateDirectory(name);
                var h=CreateFile(name,128,3,IntPtr.Zero,3,0x02200000,IntPtr.Zero); if(h.IsInvalid){var e=WinErr(); h.Dispose();throw e;}held.Add(h);
                if((Info(h)[0]&0x410)!=0x10)throw Fail("Ссылки и точки повторной обработки не поддерживаются: "+name);
            }
        }
        public void Dispose(){foreach(var h in held)h.Dispose();}
    }
    static string Hash(Stream s){s.Position=0;using(var sha=SHA256.Create())return BitConverter.ToString(sha.ComputeHash(s)).Replace("-","");}
    static string Signature(FileStream s){var v=Info(s.SafeFileHandle);return v[7].ToString("X8")+v[11].ToString("X8")+v[12].ToString("X8")+Hash(s);}
    static FileStream Artifact(string path,bool create){var h=CreateFile(path,create?0xc0010000u:0x80010000u,create?0u:1u,IntPtr.Zero,create?1u:3u,0x00200080,IntPtr.Zero);if(h.IsInvalid){var e=WinErr();h.Dispose();throw e;}try{if((Info(h)[0]&0x410)!=0)throw Fail("Необычный объект вместо файла: "+path);return new FileStream(h,create?FileAccess.ReadWrite:FileAccess.Read);}catch{h.Dispose();throw;}}
    static string ShellCommand(string file,string digest,string[] args){
        Func<string,string> q=s=>"'"+s.Replace("'","''")+"'";
        string script="$ErrorActionPreference='Stop';try{$b=[IO.File]::ReadAllBytes("+q(file)+");if([BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($b)).Replace('-','') -ne "+q(digest)+"){throw 'Highlight: неверная контрольная сумма'};$a=[Reflection.Assembly]::Load($b);exit $a.EntryPoint.Invoke($null,(,[string[]]@("+String.Join(",",args.Select(q))+")))}catch{Write-Error $_;exit 1}";
        return "\""+Path.Combine(Environment.SystemDirectory,@"WindowsPowerShell\v1.0\powershell.exe")+"\" -NoProfile -NonInteractive -STA -EncodedCommand "+Convert.ToBase64String(Encoding.Unicode.GetBytes(script));
    }
    static void Install(string path,bool test){
        string key=Key(path,test);using(var pins=new Pins()){
        using(var existing=Registry.CurrentUser.OpenSubKey(key)){if(existing!=null)throw Fail("Регистрация уже существует. Удалите прежнюю установку.");}
        pins.Pin(path,true);foreach(var name in Names){string f=Path.Combine(path,name);if(File.Exists(f)||Directory.Exists(f))throw Fail("Файл уже существует: "+f);}
        string settings=Path.Combine(path,"settings");if(File.Exists(settings)||Directory.Exists(settings))throw Fail("Каталог настроек уже существует. Выберите другую папку.");
        var files=new List<FileStream>();bool success=false, registered=false;try{
            foreach(var name in Names){using(Stream input=name==Names[2]? (Stream)File.OpenRead(Package.Location):Package.GetManifestResourceStream(name)){
                if(input==null)throw Fail("Нет ресурса: "+name);var output=Artifact(Path.Combine(path,name),true);files.Add(output);input.CopyTo(output);output.Flush(true);}}
            Directory.CreateDirectory(settings);pins.Pin(settings,false);
            // Prove settings can be written without granting permissions or modifying existing files.
            using(var probe=Artifact(Path.Combine(settings,".setup-"+Guid.NewGuid().ToString("N")),true)){Delete(probe.SafeFileHandle);}
            using(var r=Registry.CurrentUser.CreateSubKey(key)){registered=true;r.SetValue("InstallLocation",path);r.SetValue("DisplayName","Highlight");r.SetValue("DisplayVersion",Version);r.SetValue("DisplayIcon",Path.Combine(path,Names[0]));for(int i=0;i<Names.Length;i++)r.SetValue("Owned"+i,Signature(files[i]));
            r.SetValue("UninstallString",ShellCommand(Path.Combine(path,Names[2]),Hash(files[2]),test?new[]{"--test-uninstall",path}:new[]{"--uninstall"}));r.SetValue("NoModify",1);r.SetValue("NoRepair",1);r.Flush();} success=true;
        }finally{try{if(!success){if(registered)Registry.CurrentUser.DeleteSubKey(key,false);foreach(var f in files)Delete(f.SafeFileHandle);}}finally{foreach(var f in files)f.Dispose();}}}}
    static void Uninstall(string supplied,bool test){string key=Key(supplied,test);using(var r=Registry.CurrentUser.OpenSubKey(key)){if(r==null)throw Fail("Установка не зарегистрирована.");string path=Local((string)r.GetValue("InstallLocation"));if(test&&!Same(path,supplied))throw Fail("Тестовый путь не совпал.");
        using(var pins=new Pins()){pins.Pin(path,false);var owned=new List<FileStream>();try{for(int i=0;i<Names.Length;i++){string f=Path.Combine(path,Names[i]);FileStream s;try{s=Artifact(f,false);}catch(System.ComponentModel.Win32Exception ex){if(ex.NativeErrorCode==2)continue;throw;}owned.Add(s);if(Signature(s)!=(string)r.GetValue("Owned"+i))throw Fail("Файл заменён или изменён; удаление отменено: "+f);}foreach(var f in owned)Delete(f.SafeFileHandle);}finally{foreach(var f in owned)f.Dispose();}}} Registry.CurrentUser.DeleteSubKey(key);}
    [STAThread] public static int Main(string[] args){bool ui=args.Length==0;try{
        if(new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator))throw Fail("Запустите установщик без повышения прав.");
        using(var mutex=new System.Threading.Mutex(false,@"Local\Highlight-Setup-"+WindowsIdentity.GetCurrent().User.Value)){bool acquired;try{acquired=mutex.WaitOne(0);}catch(System.Threading.AbandonedMutexException){acquired=true;}if(!acquired)throw Fail("Другой установщик уже работает.");try{
        if(ui){Application.EnableVisualStyles();using(var dlg=new FolderBrowserDialog()){dlg.Description="Выберите папку для установки Highlight";dlg.SelectedPath=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"Highlight");while(dlg.ShowDialog()==DialogResult.OK){try{Install(Local(dlg.SelectedPath),false);MessageBox.Show("Highlight установлен.","Highlight");break;}catch(Exception e){MessageBox.Show(e.Message+" Выберите другую папку.","Highlight");}}}}
        else if(args.Length==1&&args[0]=="--uninstall")Uninstall(null,false);
        else if(args.Length==2&&(args[0]=="--install"||args[0]=="--test-install"))Install(Local(args[1]),args[0]=="--test-install");
        else if(args.Length==2&&args[0]=="--test-uninstall")Uninstall(Local(args[1]),true);
        else throw Fail("Неизвестные параметры.");
        }finally{mutex.ReleaseMutex();}}return 0;
    }catch(Exception e){if(ui)MessageBox.Show(e.Message,"Highlight");else Console.Error.WriteLine(e.Message);return 1;}}
}
