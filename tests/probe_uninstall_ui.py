"""Invoke the installed GUI directly or by its exact registered command, on a private desktop."""
import argparse
import ctypes as C
from ctypes import wintypes as W
import hashlib
import os
from pathlib import Path
import re
import tempfile
import time
import uuid
import winreg

import check_windows_lifecycle as t
from probe_acceptance_windows import Startup, Process


def descendants(root):
    class Entry(C.Structure):
        _fields_=[('size',t.D),('refs',t.D),('pid',t.D),('heap',C.c_size_t),('module',t.D),('threads',t.D),('parent',t.D),('priority',C.c_long),('flags',t.D),('image',W.WCHAR*260)]
    snap=t.api(t.K,'CreateToolhelp32Snapshot',t.H,t.D,t.D)(2,0);require(snap not in (None,C.c_void_p(-1).value),'snapshot')
    parents={}
    try:
        item=Entry();item.size=C.sizeof(item);ptr=C.byref(item);ok=t.api(t.K,'Process32FirstW',t.I,t.H,C.POINTER(Entry))(snap,ptr)
        while ok:
            parents[item.pid]=item.parent
            ok=t.api(t.K,'Process32NextW',t.I,t.H,C.POINTER(Entry))(snap,ptr)
    finally:t.close(snap)
    ids={root}
    for _ in range(8):ids.update([pid for pid,parent in parents.items() if parent in ids]);
    return ids


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def run(route, action, digest):
    confirm=action=='confirm';refusal=action=='refuse'
    root = Path(os.environ['HIGHLIGHT_SETUP_TEST_ROOT']).resolve(strict=True)
    require(not C.windll.shell32.IsUserAnAdmin(), 'Expected normal token')
    require(root.parent == Path(tempfile.gettempdir()).resolve() and re.fullmatch(r'Highlight-Setup-Test-[0-9a-f]{32}',root.name), 'Invalid test root')
    key='Software\\Highlight.Setup.Tests\\'+root.name[-32:]
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER,key,0,winreg.KEY_READ|winreg.KEY_WOW64_64KEY) as reg:
        location=Path(winreg.QueryValueEx(reg,'InstallLocation')[0]).resolve(strict=True)
    require(root in location.parents,'Registration escaped isolated root');exe=location/'unins000.exe'
    require(exe.resolve(strict=True)==exe and hashlib.sha256(exe.read_bytes()).hexdigest()==digest.lower(), 'Unexpected GUI image')
    expected = '"'+str(exe)+'"'
    if route=='registered':
        key = 'Software\\Highlight.Setup.Tests\\'+root.name[-32:]
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER,key,0,winreg.KEY_READ|winreg.KEY_WOW64_64KEY) as reg:
            command,kind=winreg.QueryValueEx(reg,'UninstallString')
        require(kind==winreg.REG_SZ and command==expected, 'Unexpected uninstall command')
    else:
        command=expected
    name='HighlightRemoval'+uuid.uuid4().hex
    u,k=t.U,t.K;h,d,i=t.H,t.D,t.I
    desk=t.api(u,'CreateDesktopW',h,W.LPCWSTR,h,h,d,d,h)(name,None,None,0,511,None);require(desk,'CreateDesktop')
    si=Startup();si.cb=C.sizeof(si);si.desktop=name;p=Process();workers={}
    try:
        cmd=C.create_unicode_buffer(command)
        create=t.api(k,'CreateProcessW',i,W.LPCWSTR,W.LPWSTR,h,h,i,d,h,W.LPCWSTR,C.POINTER(Startup),C.POINTER(Process))
        require(create(None,cmd,None,None,False,0,None,str(exe.parent),C.byref(si),C.byref(p)), 'Start registered command')
        require(t.matches_image(p.handle,exe),'Unexpected process image')
        enum=t.api(u,'EnumDesktopWindows',i,h,t.CB,W.LPARAM)
        observed=set();choices={}
        def find_choices(hwnd):
            yes=t.child(hwnd,6);no=t.child(hwnd,7)
            if yes and no:return yes,no
            found={};labels=[]
            @t.CB
            def child(ch,_):
                b=C.create_unicode_buffer(256);t.msg(ch,0xd,len(b),C.addressof(b));v=b.value.replace('&','');labels.append(v)
                if v in ('Да','Нет'):found[v]=ch
                return 1
            t.api(u,'EnumChildWindows',i,h,t.CB,W.LPARAM)(hwnd,child,0)
            if 'Да' in found and 'Нет' in found and any('удалить Highlight' in x for x in labels):return found['Да'],found['Нет']
            return None
        def family_ids():
            ids=descendants(p.pid)
            for pid in ids-{p.pid}-workers.keys():
                proc=t.op(0x101001,False,pid)
                if proc:workers[pid]=proc
            return {p.pid}|{pid for pid,proc in workers.items() if t.waitproc(proc,0)==258}
        def dialog():
            found=[];family=family_ids()
            @t.CB
            def one(hwnd,_):
                pid=d();t.pidof(hwnd,C.byref(pid))
                if pid.value in family and t.visible(hwnd):
                    buf=C.create_unicode_buffer(128);t.title(hwnd,buf,len(buf))
                    if not refusal and hwnd not in observed and buf.value and not t.child(hwnd,6):
                        observed.add(hwnd);diagnostics=[]
                        @t.CB
                        def diagnostic(child,_):
                            tmp=C.create_unicode_buffer(512);t.msg(child,0xd,len(tmp),C.addressof(tmp));diagnostics.append(tmp.value);return 1
                        t.api(u,'EnumChildWindows',i,h,t.CB,W.LPARAM)(hwnd,diagnostic,0);print('Own uninstall diagnostic',ascii(diagnostics),flush=True)
                    if refusal and hwnd not in observed:
                        observed.add(hwnd);print('Test HWND',pid.value,hwnd,ascii(buf.value),'buttons',t.child(hwnd,1),t.child(hwnd,6),t.child(hwnd,7),flush=True)
                    if refusal and 'highlight' in buf.value.lower() and t.child(hwnd,6) and t.child(hwnd,7):
                        t.post(t.child(hwnd,6),0xf5,0,0)
                    elif refusal and buf.value:
                        texts=[]
                        @t.CB
                        def get_text(child,_):
                            tmp=C.create_unicode_buffer(512);t.msg(child,0xd,len(tmp),C.addressof(tmp));texts.append(tmp.value);return 1
                        t.api(u,'EnumChildWindows',i,h,t.CB,W.LPARAM)(hwnd,get_text,0)
                        state=(buf.value,tuple(texts))
                        if state not in observed:print('Own refusal dialog',ascii(state),flush=True);observed.add(state)
                        if any('заменён' in s and 'Highlight.lnk' in s for s in texts):found.append(hwnd)
                    elif not refusal and 'highlight' in buf.value.lower():
                        pair=find_choices(hwnd)
                        if pair:choices[hwnd]=pair;found.append(hwnd)
                return 1
            enum(desk,one,0);return next(iter(found),None)
        hwnd=t.until(dialog);yes,no=choices.get(hwnd,(None,None))
        if not refusal:
            require(yes and no,'Expected delete and cancel');
            if t.child(hwnd,7):require(t.msg(hwnd,0x400)==0x534b0007,'Expected default cancel')
        require(t.waitproc(p.handle,0)==258 and dialog()==hwnd,'Stale dialog')
        if refusal:require(t.post(hwnd,0x10,0,0),'Dismiss refusal')
        else:require(t.post(yes if confirm else no,0xf5,0,0),'Button click')
        end=time.monotonic()+30;last_ack=None
        while time.monotonic()<end:
            family=family_ids();time.sleep(.08)
            if all(t.waitproc(proc,0)==0 for proc in [p.handle,*workers.values()]):break
            if not confirm:continue
            acks=[]
            @t.CB
            def completed(h,_):
                pid=d();t.pidof(h,C.byref(pid));buf=C.create_unicode_buffer(256)
                if pid.value in family and t.visible(h) and not t.child(h,7):
                    t.title(h,buf,len(buf))
                    if 'highlight' in buf.value.lower():
                        ok=[];success=[]
                        @t.CB
                        def button(ch,_):
                            val=C.create_unicode_buffer(256);t.msg(ch,0xd,len(val),C.addressof(val));label=val.value.strip()
                            if label=='OK':ok.append(ch)
                            if label=='Программа Highlight была полностью удалена с вашего компьютера.':success.append(ch)
                            return 1
                        t.api(u,'EnumChildWindows',i,t.H,t.CB,W.LPARAM)(h,button,0)
                        if len(ok)==1 and success:acks.append((h,ok[0],pid.value))
                return 1
            enum(desk,completed,0)
            if acks:
                if last_ack!=acks[0]:
                    last_ack=acks[0];print('Verified complete-removal dialog/OK/PID',*last_ack,flush=True);require(t.post(last_ack[1],0xf5,0,0),'Completion ACK failed')
        if not workers or any(t.waitproc(proc,0)!=0 for proc in [p.handle,*workers.values()]):print('Unsettled uninstall',root.name,'root',p.pid,t.waitproc(p.handle,0),'workers',[(pid,t.waitproc(proc,0)) for pid,proc in workers.items()],'ack',last_ack,flush=True)
        require(workers and all(t.waitproc(proc,0)==0 for proc in [p.handle,*workers.values()]),'Uninstaller family missing or did not exit');print('Completed phases',p.pid,sorted(workers),flush=True)
        code=d();require(t.exitcode(p.handle,C.byref(code)), 'Missing exit code');print('GUI exit code',code.value,flush=True)
        require(code.value==0 if confirm else code.value!=0,'Unexpected uninstall exit')
        print('route=',route,'pid=',p.pid,'confirm=',confirm,'GUI command=',exe.name)
    finally:
        for proc in workers.values():
            if t.waitproc(proc,0)==258:t.api(k,'TerminateProcess',i,h,d)(proc,1);t.waitproc(proc,3000)
            t.close(proc)
        if p.handle:
            if t.waitproc(p.handle,0)==258:
                t.api(k,'TerminateProcess',i,h,d)(p.handle,1);t.waitproc(p.handle,3000)
            t.close(p.thread);t.close(p.handle)
        t.api(u,'CloseDesktop',i,h)(desk)


if __name__=='__main__':
    cli=argparse.ArgumentParser();cli.add_argument('route',choices=['direct','registered']);cli.add_argument('action',choices=['cancel','confirm','refuse']);cli.add_argument('sha256');args=cli.parse_args()
    try:run(args.route,args.action,args.sha256)
    except Exception as err:
        print(type(err).__name__,str(err),flush=True);raise SystemExit(1)
