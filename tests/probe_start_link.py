"""Invoke the actual disposable Programs link inside a newly created non-input desktop."""
import ctypes as C
from ctypes import wintypes as W
from contextlib import contextmanager
from pathlib import Path
import os, re, subprocess, sys, tempfile, uuid
import check_windows_lifecycle as t
from probe_acceptance_windows import Startup,Process,tray_fixture


def check(v,msg):
    if not v: raise RuntimeError(msg)


def migration_state_matches(states, enabled):
    # With exactly one synthetic receipt, Delete is enabled only when GPUI has a tile.
    return states == [True, enabled, enabled]


def settings_state(hwnd):
    command = r'''
$ErrorActionPreference='Stop'; Add-Type -AssemblyName UIAutomationClient
$r=[Windows.Automation.AutomationElement]::FromHandle([IntPtr]HWND_VALUE)
foreach($id in 'change-folder','disable-folder','delete-drafts') {
 $c=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,$id)
 $e=$r.FindFirst([Windows.Automation.TreeScope]::Children,$c)
 if(!$e){exit 2}; [int]$e.Current.IsEnabled
}
'''.replace('HWND_VALUE', str(hwnd))
    shell=Path(os.environ['SystemRoot'])/'System32/WindowsPowerShell/v1.0/powershell.exe'
    p=subprocess.run([str(shell),'-NoProfile','-NonInteractive','-Command',command],capture_output=True,timeout=8)
    check(p.returncode==0,'Settings UIA elements unavailable')
    rows=p.stdout.splitlines();check(len(rows)==3 and all(x in (b'0',b'1') for x in rows),'Invalid UIA response')
    return [x==b'1' for x in rows]


def verify_image(stream, expected):
    import hashlib
    check(re.fullmatch('[0-9a-fA-F]{64}',expected) and hashlib.file_digest(stream,'sha256').hexdigest()==expected.lower(),'Installed EXE mismatch')


def process_exit_code(process):
    code = t.D()
    check(t.exitcode(process, C.byref(code)), 'Cannot read shortcut process exit code')
    return code.value


def is_link_host(hwnd):
    # The canvas is also an ownerless HighlightExperiment window, but is layered.
    # The private desktop's tray sink does not provide Shell_NotifyIconGetRect.
    get_style = t.api(t.U, 'GetWindowLongW', C.c_long, t.H, t.I)
    return not t.owner(hwnd, 4) and get_style(hwnd, -20) == 0x80  # WS_EX_TOOLWINDOW


def find_link_host(pid):
    hosts = [(h, thread) for h, owner_pid, cls, _, thread in t.windows()
             if owner_pid == pid and cls == 'HighlightExperiment'
             and thread and is_link_host(h)]
    check(len(hosts) <= 1, f'Ambiguous shortcut host for PID {pid}')
    return hosts[0] if hosts else None


def close_link_process(process, exe):
    # The handle pins the process identity. An enumerated HWND alone does not.
    state = t.waitproc(process, 0)
    if state == 258 and not t.matches_image(process, exe):
        # Windows may no longer expose the image once the held handle is signaled.
        state = t.waitproc(process, 0)
        check(state == 0, 'Refusing to close an unexpected shortcut image')
    if state == 258:  # WAIT_TIMEOUT: the process is still running.
        pid = t.api(t.K, 'GetProcessId', t.D, t.H)(process)
        check(pid, 'Cannot identify shortcut process')
        host = find_link_host(pid)
        state = t.waitproc(process, 0)
        if state == 258:
            check(host is not None, f'No verified shortcut host for PID {pid}')
            hwnd, thread = host
            owner_pid = t.D()
            cls = C.create_unicode_buffer(128)
            check(t.pidof(hwnd, C.byref(owner_pid)) == thread and owner_pid.value == pid
                  and t.cls(hwnd, cls, len(cls)) and cls.value == 'HighlightExperiment'
                  and is_link_host(hwnd), f'Shortcut host changed for PID {pid}')
            state = t.waitproc(process, 0)
            if state == 258:
                check(t.post(hwnd, 0x10, 0, 0), f'Cannot post WM_CLOSE to shortcut host for PID {pid}')
                state = t.waitproc(process, 2000)
                check(state != 258, f'Shortcut process PID {pid} did not exit after WM_CLOSE')
    check(state == 0, f'Shortcut process wait failed: {state:#x}')
    code = process_exit_code(process)
    check(code == 0, f'Shortcut process failed: exit={code:#x}')


@contextmanager
def link_test_desktop(name):
    close_desktop = t.api(t.U, 'CloseDesktop', t.I, t.H)
    desk = t.api(t.U, 'CreateDesktopW', t.H, W.LPCWSTR, t.H, t.H, t.D, t.D, t.H)(
        name, None, None, 0, 511, None)
    check(desk, 'CreateDesktop')
    try:
        hwnd, worker = tray_fixture(desk)
        native_thread = t.api(t.K, 'OpenThread', t.H, t.D, t.I, t.D)(
            0x00100000, False, worker.native_id)  # SYNCHRONIZE
        try:
            check(native_thread, 'Cannot track native tray fixture thread')
            yield
        finally:
            try:
                if worker.is_alive():
                    owner_pid = t.D()
                    check(t.pidof(hwnd, C.byref(owner_pid)) == worker.native_id
                          and owner_pid.value == os.getpid(), 'Tray fixture HWND changed')
                    check(t.post(hwnd, 0x10, 0, 0), 'Cannot close tray fixture')
                # Python join alone can return before USER32 releases the desktop.
                if native_thread:
                    check(t.waitproc(native_thread, 3000) == 0, 'Native tray fixture thread did not exit')
                worker.join(1)
                check(not worker.is_alive(), 'Tray fixture thread did not exit')
            finally:
                if native_thread:
                    t.close(native_thread)
    finally:
        if not close_desktop(desk):
            raise C.WinError(C.get_last_error())


def run():
    import argparse
    parser=argparse.ArgumentParser();parser.add_argument('--migration-exe-sha256');parser.add_argument('--desktop');args=parser.parse_args()
    root=Path(os.environ['HIGHLIGHT_SETUP_TEST_ROOT']).resolve(strict=True)
    check(not t.S.IsUserAnAdmin() and root.parent==Path(tempfile.gettempdir()).resolve() and re.fullmatch('Highlight-Setup-Test-[a-f0-9]{32}',root.name),'invalid root/token')
    name='HighlightLink'+uuid.uuid4().hex
    if args.desktop:
        actual=C.create_unicode_buffer(256);needed=t.D();desktop=t.api(t.U,'GetThreadDesktop',t.H,t.D)(t.K.GetCurrentThreadId())
        check(t.api(t.U,'GetUserObjectInformationW',t.I,t.H,t.I,t.H,t.D,C.POINTER(t.D))(desktop,2,actual,C.sizeof(actual),C.byref(needed)) and re.fullmatch('HighlightLink[a-f0-9]{32}',args.desktop) and actual.value==args.desktop,'wrong desktop')
        class Execute(C.Structure):
            _fields_=[('size',t.D),('flags',t.D),('hwnd',t.H),('verb',W.LPCWSTR),('file',W.LPCWSTR),('args',W.LPCWSTR),('dir',W.LPCWSTR),('show',t.I),('instance',t.H),('idl',t.H),('cls',W.LPCWSTR),('key',t.H),('hot',t.D),('icon',t.H),('process',t.H)]
        sh=Execute();sh.size=C.sizeof(sh);sh.flags=0x40|0x100|0x400;sh.verb='open';sh.file=str(root/'Programs'/'Highlight.lnk');sh.show=1
        import winreg
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER,'Software\\Highlight.Setup.Tests\\'+root.name[-32:],0,winreg.KEY_READ|winreg.KEY_WOW64_64KEY) as reg:loc=Path(winreg.QueryValueEx(reg,'InstallLocation')[0]).resolve(strict=True)
        check(root in loc.parents,'wrong registration');exe=loc/'highlight.exe'
        if args.migration_exe_sha256 is not None:
            check(loc==root/'App path' and (root/'old drafts').is_dir() and os.getenv('HIGHLIGHT_CHECK_RESTORED_LEGACY')!='1','Missing migration fixture')
            check(exe.resolve(strict=True)==exe,'Redirected installed EXE')
            with exe.open('rb') as stream:verify_image(stream,args.migration_exe_sha256)
        if os.getenv('HIGHLIGHT_CHECK_RESTORED_LEGACY')=='1':
            check(loc==root/'App path' and (loc/'Highlight-Uninstall.exe').is_file() and not (loc/'unins000.exe').exists(),'not restored legacy');sh.file=str(exe)
        check(t.api(t.S,'ShellExecuteExW',t.I,C.POINTER(Execute))(C.byref(sh)) and sh.process,'link launch')
        try:
            check(t.matches_image(sh.process,exe),'wrong link image');pid=t.api(t.K,'GetProcessId',t.D,t.H)(sh.process)
            check(pid, 'Cannot identify shortcut process')
            def host():
                candidate = find_link_host(pid)
                return candidate[0] if candidate else None
            t.until(host)
            setting=loc/'settings'/'draft-folder.bin'
            migration = loc==root/'App path' and (root/'old drafts').is_dir() and os.getenv('HIGHLIGHT_CHECK_RESTORED_LEGACY')!='1'
            if migration:check(setting.is_file(),'Migrated setting missing')
            if setting.is_file():
                expected=setting.read_bytes().decode('utf-16-le')
                if os.getenv('HIGHLIGHT_CHECK_RESTORED_LEGACY')=='1':
                    def folder_edit():
                        return next((t.child(h,20) for h,p,*_ in t.windows() if p==pid and t.child(h,20) and t.child(h,21)),None)
                    edit=t.until(folder_edit);text=C.create_unicode_buffer(32768);t.msg(edit,0xd,len(text),C.addressof(text));check(text.value==(expected or 'Сохранение черновиков отключено'),'Startup draft folder mismatch')
                else:
                    def prefs():return next((h for h,p,_,title,_ in t.windows() if p==pid and title in ('Settings','Настройки') and t.visible(h)),None)
                    if not prefs():check(t.post(host(),0x8002,0,0x10203),'Cannot request Settings')
                    hwnd=t.until(prefs)
                    if migration:
                        check(expected in ('',str(root/'old drafts')),'Unexpected migration path')
                        t.until(lambda:migration_state_matches(settings_state(hwnd),bool(expected)))
                        if expected and args.migration_exe_sha256:
                            fixture=root/'old drafts'/('Highlight-'+root.name[-32:]+'-00000000.bmp')
                            check(fixture.resolve(strict=True)==fixture and fixture.stat().st_size==54+1024*512*4,'Unexpected HI fixture')
                            with fixture.open('rb') as stream:verify_image(stream,'EF709CC1FA66073E52892B2506AF6F97B32140422B2B72A8AD2AD29240493BB0')
                            from migration_tile_pixels import measure
                            from probe_acceptance_windows import frame
                            def own(h):
                                check(h==hwnd and prefs()==h and t.matches_image(sh.process,exe),'Unexpected Settings HWND or image')
                            def pixels(previous=None):return measure(frame(hwnd,own),previous)
                            normal=t.until(pixels)
                            zoom=t.api(t.U,'IsZoomed',t.I,t.H)
                            check(not zoom(hwnd),'Settings already maximized')
                            check(t.post(hwnd,0x112,0xf030,0),'Cannot maximize Settings')
                            try:
                                t.until(lambda:zoom(hwnd));t.until(lambda:pixels(normal));t.until(lambda:migration_state_matches(settings_state(hwnd),True))
                            finally:
                                check(t.post(hwnd,0x112,0xf120,0),'Cannot restore Settings')
                            t.until(lambda:not zoom(hwnd));t.until(lambda:pixels()==normal);t.until(lambda:migration_state_matches(settings_state(hwnd),True))
                    else:check(settings_state(hwnd)[:2]==[True,bool(expected)],'Unexpected folder selection state')
        finally:
            try:
                close_link_process(sh.process, exe)
            finally:
                t.close(sh.process)
        result=root/'link-pid.txt'
        with result.open('x',encoding='ascii') as output:output.write(str(pid))
        return
    with link_test_desktop(name):
        p = Process()
        try:
            si = Startup(); si.cb = C.sizeof(si); si.desktop = name
            command = C.create_unicode_buffer(subprocess.list2cmdline([
                sys.executable, '-B', str(Path(__file__).resolve()), *sys.argv[1:], '--desktop', name]))
            create = t.api(t.K, 'CreateProcessW', t.I, W.LPCWSTR, W.LPWSTR, t.H, t.H,
                           t.I, t.D, t.H, W.LPCWSTR, C.POINTER(Startup), C.POINTER(Process))
            check(create(sys.executable, command, None, None, False, 0x08000000,
                         None, None, C.byref(si), C.byref(p)), 'CreateProcess')
            check(t.waitproc(p.handle, 35000) == 0, 'link test timeout')
            check(process_exit_code(p.handle) == 0, 'link test failed')
        finally:
            if p.thread:
                t.close(p.thread)
            if p.handle:
                t.close(p.handle)

if __name__=='__main__':run()
