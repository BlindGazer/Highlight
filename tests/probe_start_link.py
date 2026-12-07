"""Invoke the actual disposable Programs link inside a newly created non-input desktop."""
import ctypes as C
from ctypes import wintypes as W
from pathlib import Path
import os, re, subprocess, sys, tempfile, uuid
import check_windows_lifecycle as t
from probe_acceptance_windows import Startup,Process,tray_fixture


def check(v,msg):
    if not v: raise RuntimeError(msg)


def run():
    root=Path(os.environ['HIGHLIGHT_SETUP_TEST_ROOT']).resolve(strict=True)
    check(not t.S.IsUserAnAdmin() and root.parent==Path(tempfile.gettempdir()).resolve() and re.fullmatch('Highlight-Setup-Test-[a-f0-9]{32}',root.name),'invalid root/token')
    name='HighlightLink'+uuid.uuid4().hex
    if len(sys.argv)==2:
        actual=C.create_unicode_buffer(256);needed=t.D();desktop=t.api(t.U,'GetThreadDesktop',t.H,t.D)(t.K.GetCurrentThreadId())
        check(t.api(t.U,'GetUserObjectInformationW',t.I,t.H,t.I,t.H,t.D,C.POINTER(t.D))(desktop,2,actual,C.sizeof(actual),C.byref(needed)) and re.fullmatch('HighlightLink[a-f0-9]{32}',sys.argv[1]) and actual.value==sys.argv[1],'wrong desktop')
        class Execute(C.Structure):
            _fields_=[('size',t.D),('flags',t.D),('hwnd',t.H),('verb',W.LPCWSTR),('file',W.LPCWSTR),('args',W.LPCWSTR),('dir',W.LPCWSTR),('show',t.I),('instance',t.H),('idl',t.H),('cls',W.LPCWSTR),('key',t.H),('hot',t.D),('icon',t.H),('process',t.H)]
        sh=Execute();sh.size=C.sizeof(sh);sh.flags=0x40|0x100|0x400;sh.verb='open';sh.file=str(root/'Programs'/'Highlight.lnk');sh.show=1
        import winreg
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER,'Software\\Highlight.Setup.Tests\\'+root.name[-32:],0,winreg.KEY_READ|winreg.KEY_WOW64_64KEY) as reg:loc=Path(winreg.QueryValueEx(reg,'InstallLocation')[0]).resolve(strict=True)
        check(root in loc.parents,'wrong registration');exe=loc/'highlight.exe'
        if os.getenv('HIGHLIGHT_CHECK_RESTORED_LEGACY')=='1':
            check(loc==root/'App path' and (loc/'Highlight-Uninstall.exe').is_file() and not (loc/'unins000.exe').exists(),'not restored legacy');sh.file=str(exe)
        check(t.api(t.S,'ShellExecuteExW',t.I,C.POINTER(Execute))(C.byref(sh)) and sh.process,'link launch')
        try:
            check(t.matches_image(sh.process,exe),'wrong link image');pid=t.api(t.K,'GetProcessId',t.D,t.H)(sh.process)
            def host():return next((h for h,p,cls,*_ in t.windows() if p==pid and cls=='HighlightExperiment'),None)
            t.until(host)
            setting=loc/'settings'/'draft-folder.bin'
            if setting.is_file():
                expected=setting.read_bytes().decode('utf-16-le')
                def folder_edit():
                    return next((t.child(h,20) for h,p,*_ in t.windows() if p==pid and t.child(h,20) and t.child(h,21)),None)
                edit=t.until(folder_edit);text=C.create_unicode_buffer(32768);t.msg(edit,0xd,len(text),C.addressof(text));check(text.value==(expected or 'Сохранение черновиков отключено'),'Startup draft folder mismatch')
            result=root/'link-pid.txt'
            with result.open('x',encoding='ascii') as output:output.write(str(pid))
        finally:
            if t.matches_image(sh.process,exe) and t.waitproc(sh.process,0)==258:t.api(t.K,'TerminateProcess',t.I,t.H,t.D)(sh.process,0);t.waitproc(sh.process,2000)
            t.close(sh.process)
        return
    desk=t.api(t.U,'CreateDesktopW',t.H,W.LPCWSTR,t.H,t.H,t.D,t.D,t.H)(name,None,None,0,511,None);check(desk,'CreateDesktop');fixture=None;p=Process()
    try:
        fixture=tray_fixture(desk);si=Startup();si.cb=C.sizeof(si);si.desktop=name
        command=C.create_unicode_buffer(subprocess.list2cmdline([sys.executable,'-B',str(Path(__file__).resolve()),name]));check(t.api(t.K,'CreateProcessW',t.I,W.LPCWSTR,W.LPWSTR,t.H,t.H,t.I,t.D,t.H,W.LPCWSTR,C.POINTER(Startup),C.POINTER(Process))(sys.executable,command,None,None,False,0x08000000,None,None,C.byref(si),C.byref(p)),'CreateProcess');check(t.waitproc(p.handle,15000)==0,'link test timeout');code=t.D();check(t.exitcode(p.handle,C.byref(code)) and code.value==0,'link test failed')
    finally:
        if p.handle:t.close(p.thread);t.close(p.handle)
        if fixture:t.post(fixture[0],0x10,0,0);fixture[1].join(2)
        t.api(t.U,'CloseDesktop',t.I,t.H)(desk)

if __name__=='__main__':run()
