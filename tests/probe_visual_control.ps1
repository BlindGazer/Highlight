# Positive control for cooperative WinForms client rendering, not Highlight/DWM.
param([Parameter(Mandatory=$true)][string]$OutDir)
$ErrorActionPreference='Stop'
$root=New-Item -Type Directory (Join-Path $env:TEMP ('Highlight-WindowProbe-'+[guid]::NewGuid().ToString('N')))
try {
$cs=Join-Path $root.FullName 'Probe.cs'; $exe=Join-Path $root.FullName 'Probe.exe'
@'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Automation;
using System.Windows.Forms;
using System.Threading.Tasks;
using System.Diagnostics;
class Fixture : Form {
    readonly RadioButton a,b;
    readonly string output;
    protected override bool ShowWithoutActivation { get { return true; } }
    protected override CreateParams CreateParams { get { var p=base.CreateParams; p.ExStyle|=0x08000080; return p; } }
    Fixture(string path) {
        output=path; Text="Neutral fixture"; AutoScaleMode=AutoScaleMode.None; ClientSize=new Size(220,100);
        StartPosition=FormStartPosition.Manual; Location=new Point(-30000,-30000);
        a=Choice("Choice A",10); b=Choice("Choice B",110); a.Checked=true;
    }
    RadioButton Choice(string name,int x) {
        var r=new RadioButton{Text=name,AccessibleName=name,Bounds=new Rectangle(x,52,95,30)}; Controls.Add(r); return r;
    }
    protected override void OnPaint(PaintEventArgs e) {
        base.OnPaint(e); e.Graphics.FillRectangle(a.Checked?Brushes.SeaGreen:Brushes.Gainsboro,10,10,60,30);
        e.Graphics.FillRectangle(b.Checked?Brushes.SeaGreen:Brushes.Gainsboro,110,10,60,30);
    }
    [DllImport("user32")] static extern bool PrintWindow(IntPtr h,IntPtr dc,uint f);
    [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
    [DllImport("user32")] static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("gdi32")] static extern IntPtr CreateCompatibleDC(IntPtr p);
    [DllImport("gdi32")] static extern IntPtr SelectObject(IntPtr d,IntPtr o);
    [DllImport("gdi32")] static extern bool DeleteObject(IntPtr p);
    [DllImport("gdi32")] static extern bool DeleteDC(IntPtr d);
    [DllImport("gdi32")] static extern bool GdiFlush();
    [DllImport("gdi32")] static extern IntPtr CreateDIBSection(IntPtr dc,int[] info,uint colors,out IntPtr bits,IntPtr section,uint offset);
    static void Verify(IntPtr h) {
        uint pid; GetWindowThreadProcessId(h,out pid); if(pid!=Process.GetCurrentProcess().Id || !IsWindowVisible(h))throw new Exception("wrong window");
    }
    int[] Capture() {
        Verify(Handle); int w=ClientSize.Width,h=ClientSize.Height; var info=new int[11]; info[0]=40; info[1]=w; info[2]=-h; info[3]=(32<<16)|1;
        IntPtr dc=CreateCompatibleDC(IntPtr.Zero),bits,bm=IntPtr.Zero,old=IntPtr.Zero;
        try {
            if(dc==IntPtr.Zero)throw new Exception("memory DC"); bm=CreateDIBSection(dc,info,0,out bits,IntPtr.Zero,0);
            if(bm==IntPtr.Zero)throw new Exception("DIB"); old=SelectObject(dc,bm); if(old==IntPtr.Zero)throw new Exception("SelectObject");
            for(int i=0;i<w*h;i++)Marshal.WriteInt32(bits,i*4,0xff00ff);
            if(!PrintWindow(Handle,dc,1)||!GdiFlush())throw new Exception("PrintWindow");
            var samples=new int[50]; for(int k=0;k<2;k++)for(int y=0;y<5;y++)for(int x=0;x<5;x++)
                samples[k*25+y*5+x]=Marshal.ReadInt32(bits,4*((18+y)*w+20+100*k+x))&0xffffff;
            return samples;
        } finally { if(old!=IntPtr.Zero)SelectObject(dc,old); if(bm!=IntPtr.Zero)DeleteObject(bm); if(dc!=IntPtr.Zero)DeleteDC(dc); }
    }
    static bool Matches(int[] p,bool first) {
        for(int i=0;i<50;i++)if(p[i]!=((first==(i<25))?0x2e8b57:0xdcdcdc))return false; return true;
    }
    async Task<int[]> Stage(bool first,string file) {
        Refresh(); var data=Capture(); if(!Matches(data,first))throw new Exception("wrong ROI: "+file);
        IntPtr[] hs={a.Handle,b.Handle}; foreach(var h in hs)Verify(h);
        await Task.Run(()=>{for(int i=0;i<2;i++){
            var el=AutomationElement.FromHandle(hs[i]); var pat=(SelectionItemPattern)el.GetCurrentPattern(SelectionItemPattern.Pattern);
            if(el.Current.ControlType!=ControlType.RadioButton||el.Current.Name!=(i==0?"Choice A":"Choice B")||pat.Current.IsSelected!=(first==(i==0)))throw new Exception("UIA mismatch");
        }});
        using(var roi=new Bitmap(10,5)){for(int i=0;i<50;i++)roi.SetPixel(i/25*5+i%5,i%25/5,Color.FromArgb(unchecked((int)0xff000000)|data[i]));
            using(var f=new FileStream(Path.Combine(output,file),FileMode.CreateNew))roi.Save(f,ImageFormat.Png);}
        Console.WriteLine("{0}: {1:X6}/{2:X6}, 25/25 each; UIA A={3}, B={4}",file,data[0],data[25],first,!first);return data;
    }
    protected override async void OnShown(EventArgs e) {base.OnShown(e);try{
        Console.WriteLine("PID={0}, HWND={1}, DPI={2}",Process.GetCurrentProcess().Id,Handle,GetDpiForWindow(Handle));
        var prev=await Stage(true,"control-A.png"); b.Checked=true;await Stage(false,"control-B.png"); a.Checked=true;await Stage(true,"control-A-return.png");
        var blank=new int[50]; for(int i=0;i<50;i++)blank[i]=0xff00ff;
        if(Matches(prev,false)||Matches(blank,false))throw new Exception("false positive"); Console.WriteLine("PASS A/B/A; stale and blank rejected");
    }catch(Exception err){Console.Error.WriteLine(err);Environment.ExitCode=1;}finally{Close();}}
    [DllImport("user32", CharSet=CharSet.Unicode, SetLastError=true)] static extern IntPtr CreateDesktopW(string name,IntPtr device,IntPtr mode,uint flags,uint access,IntPtr security);
    [DllImport("user32",SetLastError=true)] static extern bool SetThreadDesktop(IntPtr desktop);
    [DllImport("user32")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("kernel32")] static extern uint GetCurrentThreadId();
    [DllImport("user32")] static extern IntPtr GetThreadDesktop(uint thread);
    [STAThread]static void Main(string[] args){
        var name="HighlightControl"+Guid.NewGuid().ToString("N");
        var desktop=CreateDesktopW(name,IntPtr.Zero,IntPtr.Zero,0,0x1ff,IntPtr.Zero);
        if(desktop==IntPtr.Zero)throw new System.ComponentModel.Win32Exception();
        // Fresh managed STA binds to the new desktop before any WinForms/UIA call.
        var thread=new System.Threading.Thread(()=>{try{
            if(!SetThreadDesktop(desktop))throw new System.ComponentModel.Win32Exception();
            Console.WriteLine("Private desktop: "+name); Application.Run(new Fixture(args[0]));
        }catch(Exception err){Console.Error.WriteLine(err);Environment.ExitCode=1;}});
        thread.SetApartmentState(System.Threading.ApartmentState.STA);thread.Start();thread.Join();CloseDesktop(desktop);
    }
}
'@ | Set-Content -LiteralPath $cs -Encoding utf8
$fx="$env:windir\Microsoft.NET\Framework64\v4.0.30319"
& "$fx\csc.exe" /nologo /platform:x64 /r:System.Windows.Forms.dll /r:System.Drawing.dll "/r:$fx\WPF\UIAutomationClient.dll" "/r:$fx\WPF\UIAutomationTypes.dll" "/r:$fx\WPF\WindowsBase.dll" "/out:$exe" $cs
if($LASTEXITCODE){throw 'Compilation failed'}
$output=[IO.Directory]::CreateDirectory($OutDir).FullName
& $exe $output
if($LASTEXITCODE){throw 'Control failed'}
} finally {
if($root.Parent.FullName -eq (Get-Item $env:TEMP).FullName -and $root.Name -match '^Highlight-WindowProbe-[0-9a-f]{32}$') {
    foreach($n in 'Probe.exe','Probe.cs') { $p=Join-Path $root.FullName $n; if(Test-Path -LiteralPath $p){Remove-Item -LiteralPath $p} }
    [IO.Directory]::Delete($root.FullName,$false)
}}
