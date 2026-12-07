"""PrintWindow probe for an isolated --test-install. Never switches input desktops."""
import argparse
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
from pathlib import Path
import re
import tempfile
import time
import uuid

from PIL import Image
import check_windows_lifecycle as t

H, D, I = t.H, t.D, t.I
U, K = t.U, t.K
G = C.WinDLL('gdi32', use_last_error=True)
api = t.api


class Startup(C.Structure):
    _fields_ = [('cb', D), ('reserved', W.LPWSTR), ('desktop', W.LPWSTR), ('title', W.LPWSTR),
                ('fields', D * 8), ('show', W.WORD), ('reserved2', W.WORD), ('buf', H), ('std', H * 3)]


class Process(C.Structure):
    _fields_ = [('handle', H), ('thread', H), ('pid', D), ('tid', D)]


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def frame(hwnd, own, mode='PrintWindow'):
    own(hwnd)
    r = W.RECT()
    require(api(U, 'GetClientRect', I, H, C.POINTER(W.RECT))(hwnd, C.byref(r)), 'GetClientRect')
    w, h = r.right, r.bottom
    require(0 < w < 4096 and 0 < h < 4096, 'unexpected panel size')
    dc = api(G, 'CreateCompatibleDC', H, H)(None)
    require(dc, 'CreateCompatibleDC')
    bitmap = old = None
    try:
        info = (D * 11)(40, w, -h, 32 << 16 | 1)
        bits = H()
        bitmap = api(G, 'CreateDIBSection', H, H, H, D, C.POINTER(H), H, D)(dc, info, 0, C.byref(bits), None, 0)
        require(bitmap and bits.value, 'CreateDIBSection')
        select = api(G, 'SelectObject', H, H, H)
        old = select(dc, bitmap)
        require(old, 'SelectObject')
        C.memset(bits.value, 0xa5, w*h*4)
        if mode=='PrintWindow':require(api(U,'PrintWindow',I,H,H,D)(hwnd,dc,1),'PrintWindow')
        else:t.msg(hwnd,0x317 if mode=='WM_PRINT' else 0x318,dc,4|8|(16 if mode=='WM_PRINT' else 0))
        require(api(G, 'GdiFlush', I)(), 'GdiFlush')
        return Image.frombytes('RGB', (w,h), C.string_at(bits.value,w*h*4), 'raw','BGRX')
    finally:
        if old: select(dc,old)
        if bitmap: api(G,'DeleteObject',I,H)(bitmap)
        api(G,'DeleteDC',I,H)(dc)


def tray_fixture(hd):
    """Acknowledge notify-icon IPC on the probe desktop, not a real Explorer tray."""
    import threading
    ready=threading.Event(); state=[]
    def worker():
        callback=C.WINFUNCTYPE(C.c_ssize_t,H,D,W.WPARAM,W.LPARAM)
        @callback
        def wnd(h,m,w,l):
            if m==0x4a: return 1  # WM_COPYDATA: don't inspect or store notification data
            if m==0x10: api(U,'DestroyWindow',I,H)(h); return 0
            if m==2: api(U,'PostQuitMessage',None,I)(0);return 0
            return api(U,'DefWindowProcW',C.c_ssize_t,H,D,W.WPARAM,W.LPARAM)(h,m,w,l)
        class WC(C.Structure):
            _fields_=[('style',D),('proc',callback),('ce',I),('we',I),('inst',H),('icon',H),('cursor',H),('brush',H),('menu',W.LPCWSTR),('name',W.LPCWSTR)]
        try:
            require(api(U,'SetThreadDesktop',I,H)(hd),'fixture desktop');inst=api(K,'GetModuleHandleW',H,W.LPCWSTR)(None)
            wc=WC(0,wnd,0,0,inst,None,None,None,None,'Shell_TrayWnd');require(api(U,'RegisterClassW',W.ATOM,C.POINTER(WC))(C.byref(wc)),'fixture class')
            hwnd=api(U,'CreateWindowExW',H,D,W.LPCWSTR,W.LPCWSTR,D,I,I,I,I,H,H,H,H)(0,wc.name,'Probe notification sink',0,0,0,0,0,None,None,inst,None);require(hwnd,'fixture hwnd');state.append(hwnd);ready.set()
            m=W.MSG()
            while api(U,'GetMessageW',I,C.POINTER(W.MSG),H,D,D)(C.byref(m),None,0,0)>0:api(U,'DispatchMessageW',C.c_ssize_t,C.POINTER(W.MSG))(C.byref(m))
        finally:ready.set()
    th=threading.Thread(target=worker,daemon=True);th.start();ready.wait(3);require(state,'fixture startup');return state[0],th


def run(exe, expected, out):
    base = Path(tempfile.gettempdir()).resolve()
    rel = exe.relative_to(base)
    require(len(rel.parts)>=3 and re.fullmatch(r'Highlight-Setup-Test-[0-9a-fA-F]{32}',rel.parts[0]) and exe.name.lower()=='highlight.exe','not a test installation')
    digest=lambda: hashlib.sha256(exe.read_bytes()).hexdigest()
    require(digest()==expected, 'EXE hash mismatch')
    name='HighlightProbe'+uuid.uuid4().hex
    hd=api(U,'CreateDesktopW',H,W.LPCWSTR,H,H,D,D,H)(name,None,None,0,0x1ff,None)
    require(hd,'CreateDesktopW'); tid=api(K,'GetCurrentThreadId',D)()
    desk=api(U,'GetThreadDesktop',H,D); original=desk(tid)
    setdesk=api(U,'SetThreadDesktop',I,H); p=Process();host=None
    def own(h):
        pid=D(); require(h and t.waitproc(p.handle,0)==258 and t.pidof(h,C.byref(pid))==p.tid and pid.value==p.pid,'wrong HWND/PID/thread')
    fixture=None
    try:
        require(setdesk(hd),'SetThreadDesktop (never SwitchDesktop)')
        api(U,'SetThreadDpiAwarenessContext',H,H)(H(-4))
        fixture=tray_fixture(hd)
        si=Startup();si.cb=C.sizeof(si);si.desktop=name
        create=api(K,'CreateProcessW',I,W.LPCWSTR,H,H,H,I,D,H,W.LPCWSTR,C.POINTER(Startup),C.POINTER(Process))
        require(create(str(exe),None,None,None,False,0,None,str(exe.parent),C.byref(si),C.byref(p)),'CreateProcessW')
        require(t.matches_image(p.handle,exe),'process image mismatch')
        def handles():
            rows=[]
            @t.CB
            def each(h,_):
                pid=D();thread=t.pidof(h,C.byref(pid))
                if pid.value==p.pid and thread==p.tid:
                    n=C.create_unicode_buffer(80);t.cls(h,n,80)
                    if n.value=='HighlightExperiment': rows.append(h)
                    elif n.value=='#32770':
                        label=C.create_unicode_buffer(512);t.title(h,label,512)
                        text=t.child(h,65535)
                        print('owned dialog',label.value.encode('unicode_escape'),text,flush=True) if not getattr(handles,'logged',False) else None
                        handles.logged=True
                return 1
            C.set_last_error(0)
            ok=api(U,'EnumDesktopWindows',I,H,t.CB,W.LPARAM)(hd,each,0)
            if not ok and C.get_last_error(): raise C.WinError(C.get_last_error())
            return rows
        try: panel=t.until(lambda:next((h for h in handles() if t.child(h,11) and t.child(h,12)),None))
        except RuntimeError:
            code=D();t.exitcode(p.handle,C.byref(code));print('own process',p.pid,p.tid,'exit',code.value,'own class windows',handles());raise
        # Host owns preferences, unlike the input owner which owns this panel.
        def find_host():
            for h in handles():
                label=C.create_unicode_buffer(80);t.title(h,label,80)
                if label.value=='Настройки': return t.owner(h,4)
        host=t.until(find_host);own(host);require(t.post(host,0x312,1,(90<<16)|10),'post open');t.until(lambda:t.visible(panel))
        prefs=next(h for h in handles() if t.child(h,20) and t.child(h,21));own(prefs)
        edit=t.child(prefs,20);own(edit)
        api(U,'ShowWindowAsync',I,H,I)(prefs,4);t.until(lambda:t.visible(prefs));t.until(lambda:t.visible(edit))
        def sample_edit(label):
            text=C.create_unicode_buffer(label);t.msg(edit,0x0c,0,C.addressof(text));buf=C.create_unicode_buffer(32);t.msg(edit,0x0d,32,C.addressof(buf));require(buf.value==label,'EDIT text')
            return [frame(prefs,own), frame(prefs,own,'WM_PRINT'),frame(edit,own,'WM_PRINTCLIENT')]
        ea=sample_edit('MMMMMMMMMMMMMMMM');eb=sample_edit('iiiiiiiiiiiiiiii');ec=sample_edit('MMMMMMMMMMMMMMMM');t.msg(edit,0x0c,0,C.addressof(C.create_unicode_buffer('')))
        er=W.RECT();api(U,'GetWindowRect',I,H,C.POINTER(W.RECT))(edit,C.byref(er));ep=W.POINT(er.left,er.top);api(U,'ScreenToClient',I,H,C.POINTER(W.POINT))(prefs,C.byref(ep));box=(ep.x+4,ep.y+4,ep.x+min(160,er.right-er.left)-4,ep.y+er.bottom-er.top-4)
        from PIL import ImageChops
        methods={};out.mkdir(parents=True,exist_ok=True);best=0
        for i,method in enumerate(('PrintWindow(prefs)','WM_PRINT(prefs)','WM_PRINTCLIENT(edit)')):
            roi=box if i<2 else (4,4,min(160,ea[i].width)-4,ea[i].height-4)
            def delta(left,right):return sum(1 for v in ImageChops.difference(left.crop(roi),right.crop(roi)).convert('L').tobytes() if v)
            ab,ac,bc=delta(ea[i],eb[i]),delta(ea[i],ec[i]),delta(eb[i],ec[i]);ok=ab>50 and ac==0 and bc==ab
            methods[method]=dict(ab=ab,ac=ac,bc=bc,roi=roi,size=ea[i].size,passed=ok,extrema=ea[i].getextrema());print(method, methods[method]);
            if ok:best=i
        ea[best].save(out/'preferences-A.png');eb[best].save(out/'preferences-B.png')
        points=[]
        for id in (11,12):
            c=t.child(panel,id);own(c);r=W.RECT();require(api(U,'GetWindowRect',I,H,C.POINTER(W.RECT))(c,C.byref(r)),'rect');pt=W.POINT((r.left+r.right)//2,r.bottom-3);require(api(U,'ScreenToClient',I,H,C.POINTER(W.POINT))(panel,C.byref(pt)),'client point');points.append((pt.x,pt.y))
        def select(id):
            c=t.child(panel,id);own(c);t.msg(c,0xf5)
            return frame(panel,own)
        a,b=select(11),select(12)
        def signals(im):return [im.getpixel(p) for p in points]
        def transitioned(a,b):
            x,y=signals(a);u,v=signals(b);return x!=y and u!=v and x==v and y==u
        blank=Image.new('RGB',a.size,(165,165,165));passed=transitioned(a,b)
        report=dict(exe=str(exe),sha256=expected,pid=p.pid,panel=panel,desktop=name,dpi=api(U,'GetDpiForWindow',D,H)(panel),size=a.size,points=points,pen=signals(a),marker=signals(b),passed=passed,stale_rejected=not transitioned(a,a),blank_rejected=not transitioned(blank,blank),preferences=methods,preferences_artifact_method=list(methods)[best],method='PrintWindow(PW_CLIENTONLY) on panel; private non-input desktop, stub tray IPC; not final DWM pixels')
        out.mkdir(parents=True,exist_ok=True);a.save(out/'panel-pen.png');b.save(out/'panel-marker.png');(out/'panel-probe.json').write_text(json.dumps(report,indent=2),encoding='utf-8');print(report);require(passed and report['stale_rejected'] and report['blank_rejected'],'selection not verified')
    finally:
        if p.handle:
            if host and t.waitproc(p.handle,0)==258:
                pid=D()
                if t.pidof(host,C.byref(pid))==p.tid and pid.value==p.pid:t.post(host,0x10,0,0)
            if t.waitproc(p.handle,1500)==258:api(K,'TerminateProcess',I,H,I)(p.handle,1);t.waitproc(p.handle,3000)
            t.close(p.thread);t.close(p.handle)
        if fixture:t.post(fixture[0],0x10,0,0);fixture[1].join(3)
        setdesk(original);api(U,'CloseDesktop',I,H)(hd)
        require(digest()==expected,'EXE changed')


if __name__=='__main__':
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('--exe',required=True,type=Path);ap.add_argument('--sha256',required=True);ap.add_argument('--out',required=True,type=Path);args=ap.parse_args();run(args.exe.resolve(),args.sha256.lower(),args.out)
