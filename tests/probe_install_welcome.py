"""Probe only a pinned setup and descendants on a fresh non-input desktop. No shell-tree reads."""
import argparse
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
import os
from pathlib import Path
import tempfile
import msvcrt
from contextlib import contextmanager
import time
import uuid
import winreg

import check_windows_lifecycle as t
from probe_acceptance_windows import Startup, Process, frame
from probe_uninstall_ui import descendants, require
from PIL import Image, ImageChops
from probe_acceptance_windows import G


@contextmanager
def sample_stream(path):
    create=t.api(t.K,'CreateFileW',t.H,W.LPCWSTR,t.D,t.D,t.H,t.D,t.D,t.H);end=time.monotonic()+5
    while True:
        handle=create(str(path),0x80010000,0,None,3,0x00200000,None)
        if handle!=C.c_void_p(-1).value:break
        error=C.get_last_error()
        if error!=32 or time.monotonic()>=end:raise C.WinError(error)
        time.sleep(.05)
    stream=None;verified=False
    try:
        info=(t.D*13)();require(t.api(t.K,'GetFileInformationByHandle',t.I,t.H,t.H)(handle,C.byref(info)) and not info[0]&0x410 and info[10]==1 and info[8]==0 and info[9]<=512*128*4+4096,'invalid sample handle')
        stream=os.fdopen(msvcrt.open_osfhandle(handle,os.O_BINARY|os.O_RDONLY),'rb');header=stream.read(54);stream.seek(0)
        require(len(header)==54 and header[:2]==b'BM' and int.from_bytes(header[2:6],'little')==info[9],'invalid sample BMP');verified=True
        yield stream
    finally:
        try:
            if verified:
                flag=C.c_byte(1);require(t.api(t.K,'SetFileInformationByHandle',t.I,t.H,t.I,t.H,t.D)(handle,4,C.byref(flag),1),'sample handle disposition')
        finally:
            if stream:stream.close()
            else:t.close(handle)


def title_strip(hwnd):
    """Print only nonclient; zero-origin memory DC, physically no client-sized surface."""
    a,h,i,d=t.api,t.H,t.I,t.D; rect=W.RECT();pt=W.POINT(0,0)
    require(a(t.U,'GetWindowRect',i,h,C.POINTER(W.RECT))(hwnd,C.byref(rect)),'window geometry')
    require(a(t.U,'ClientToScreen',i,h,C.POINTER(W.POINT))(hwnd,C.byref(pt)),'client origin')
    width,height=rect.right-rect.left,pt.y-rect.top
    require(120<=width<=4096 and 16<=height<=140,'no separate title band')
    style=a(t.U,'GetWindowLongW',C.c_long,h,i)(hwnd,-16)
    require(style & 0xc00000==0xc00000,'no caption style')
    dc=a(G,'CreateCompatibleDC',h,h)(None);require(dc,'title memory DC');bitmap=old=None
    try:
        info=(d*11)(40,width,-height,32<<16|1);bits=h();bitmap=a(G,'CreateDIBSection',h,h,h,d,C.POINTER(h),h,d)(dc,info,0,C.byref(bits),None,0);require(bitmap and bits.value,'title DIB')
        select=a(G,'SelectObject',h,h,h);old=select(dc,bitmap);require(old,'title select')
        C.memset(bits.value,0xa5,width*height*4);t.msg(hwnd,0x317,dc,2)  # WM_PRINT, PRF_NONCLIENT ONLY
        require(a(G,'GdiFlush',i)(),'title flush');return Image.frombytes('RGB',(width,height),C.string_at(bits.value,width*height*4),'raw','BGRX')
    finally:
        if old:select(dc,old)
        if bitmap:a(G,'DeleteObject',i,h)(bitmap)
        a(G,'DeleteDC',i,h)(dc)


def title_fixture(out):
    # Run on the already-bound non-input desktop. Change only the title, then only the client.
    a,h,i,d=t.api,t.H,t.I,t.D
    create=a(t.U,'CreateWindowExW',h,d,W.LPCWSTR,W.LPCWSTR,d,i,i,i,i,h,h,h,h);destroy=a(t.U,'DestroyWindow',i,h)
    win=create(0,'#32770','Папка программы',0x10c80000,60,60,520,240,None,None,None,None);require(win,'fixture dialog')
    block=None
    try:
        block=create(0,'Static','',0x50000004,0,0,500,140,win,None,None,None);require(block,'black client marker')
        check_fixture_frame=lambda w: require(w==block,'unexpected fixture client')
        black=frame(block,check_fixture_frame,'WM_PRINTCLIENT');first=title_strip(win);require(t.api(t.U,'SetWindowTextW',i,h,W.LPCWSTR)(win,'Папка черновиков'),'fixture title');second=title_strip(win)
        require(destroy(block),'remove marker');block=None
        block=create(0,'Static','',0x50000006,0,0,500,140,win,None,None,None);require(block,'white client marker');white=frame(block,check_fixture_frame,'WM_PRINTCLIENT');require(max(black.getpixel((25,25)))<128 and min(white.getpixel((25,25)))>224,f'client marker not rendered: {black.getpixel((25,25))} {white.getpixel((25,25))}');third=title_strip(win)
        roi=(10,4,min(320,first.width-10),first.height-2)
        require(ImageChops.difference(first,second).crop(roi).getbbox(),'neutral fixture: title not rendered')
        require(not ImageChops.difference(second,third).getbbox(),'neutral fixture: changing client changed strip')
        first.save(out/'control-title-program.png');second.save(out/'control-title-draft.png')
    finally:
        if block:destroy(block)
        destroy(win)


def run(exe, sha, out):
    require(not C.windll.shell32.IsUserAnAdmin(), 'normal token required')
    require(hashlib.sha256(exe.read_bytes()).hexdigest()==sha.lower(), 'wrong setup hash')
    guid=uuid.uuid4().hex
    root=Path(tempfile.gettempdir())/('Highlight-Setup-Test-'+guid)
    root.mkdir(); pics=root/'Neutral Pictures'; app=root/'LocalAppData'/'Programs'/'Highlight'; draft=pics/'Highlight'
    alt=[root/'Long neutral program destination',root/'Long neutral draft destination']
    for path in [app.parent,draft.parent,*alt]:path.mkdir(parents=True)
    require(not app.exists() and not draft.exists(),'defaults must initially be absent')
    os.environ['HIGHLIGHT_SETUP_OBSERVE_BUTTON']='1';os.environ['HIGHLIGHT_SETUP_TEST_ROOT']=str(root);os.environ['HIGHLIGHT_SETUP_TEST_PICTURES']=str(pics)
    def entries():return sorted(str(p.relative_to(root)) for p in root.rglob('*'))
    initial=entries();name='HighlightWelcome'+guid
    h,d,i=t.H,t.D,t.I;u,k=t.U,t.K
    desk=t.api(u,'CreateDesktopW',h,W.LPCWSTR,h,h,d,d,h)(name,None,None,0,511,None);require(desk,'desktop')
    tid=t.api(k,'GetCurrentThreadId',d)();old=t.api(u,'GetThreadDesktop',h,d)(tid);bind=t.api(u,'SetThreadDesktop',i,h)
    require(bind(desk),'bind');t.api(u,'SetThreadDpiAwarenessContext',h,h)(h(-4));
    p=Process();si=Startup();si.cb=C.sizeof(si);si.desktop=name;workers={};report={'sha256':sha,'steps':[]};out.mkdir(parents=True,exist_ok=True)
    try:
        try:title_fixture(out);report['title_control']='passed'
        except (RuntimeError,OSError) as err:report['title_control']=str(err)
        require(t.api(k,'CreateProcessW',i,W.LPCWSTR,h,h,h,i,d,h,W.LPCWSTR,C.POINTER(Startup),C.POINTER(Process))(str(exe),None,None,None,False,0,None,str(exe.parent),C.byref(si),C.byref(p)),'launch')
        require(t.matches_image(p.handle,exe),'image');report['root_pid']=p.pid
        def own(w):
            pid=d();t.pidof(w,C.byref(pid));require(pid.value==p.pid or (pid.value in workers and t.waitproc(workers[pid.value],0)==258),'foreign HWND')
        def windows(parent=None):
            for pid in descendants(p.pid)-{p.pid}-workers.keys():
                proc=t.op(0x101001,False,pid)
                if proc:workers[pid]=proc
            v=[]
            @t.CB
            def cb(w,_):
                pid=d();t.pidof(w,C.byref(pid));
                if (pid.value==p.pid or pid.value in workers) and t.visible(w):v.append(w)
                return 1
            if parent:own(parent);t.api(u,'EnumChildWindows',i,h,t.CB,W.LPARAM)(parent,cb,0)
            else:t.api(u,'EnumDesktopWindows',i,h,t.CB,W.LPARAM)(desk,cb,0)
            return v
        def cls(w):
            buf=C.create_unicode_buffer(128);t.cls(w,buf,128);return buf.value
        def txt(w):
            own(w);buf=C.create_unicode_buffer(768);t.msg(w,0xd,len(buf),C.addressof(buf));return buf.value.replace('&','')
        def until(fn):
            end=time.monotonic()+12
            while time.monotonic()<end:
                v=fn()
                if v:return v
                time.sleep(.1)
            raise RuntimeError('timeout '+fn.__name__)
        wizard=until(lambda:next((w for w in windows() if cls(w)=='TWizardForm'),None));report['wizard']=wizard
        controls=until(lambda:[w for w in windows(wizard) if 'Изменить' in txt(w)] or None);require(len(controls)==2,'two browse buttons')
        def y(w):r=W.RECT();t.api(u,'GetWindowRect',i,h,C.POINTER(W.RECT))(w,C.byref(r));return r.top
        controls.sort(key=y);edits=sorted([w for w in windows(wizard) if cls(w)=='TNewEdit'],key=y);require(len(edits)==2,'two paths')
        values=lambda:[txt(w) for w in edits];require(values()==list(map(str,[app,draft])),'fresh default mismatch: '+repr(values()))
        def click(w):own(w);require(t.post(w,0xf5,0,0),'BM_CLICK')
        a=frame(wizard,own);a.save(out/'welcome-before.png');report['dpi']=t.api(u,'GetDpiForWindow',d,h)(wizard)
        title_images={}
        for n,btn in enumerate(controls):
            for accept in (False,True):
                before=values();click(btn)
                def picker():
                    observed=[]
                    for w in windows():
                        cn=cls(w);owner=t.owner(w,4);row={'hwnd':w,'class':cn,'owner':owner}
                        if cn=='TTaskDialogForm' and owner==wizard:
                            kids=windows(w);message=[txt(c)[:256] for c in kids if cls(c) in ('TNewStaticText','TNewLinkLabel','TStaticText','Static','TNewButton','TButton')];report['error_dialog']={'classes':[cls(c) for c in kids],'text':message}
                            ok=next((c for c in kids if cls(c) in ('TNewButton','TButton') and txt(c).upper() in ('OK','ОК')),None)
                            if ok:click(ok)
                            return -1
                        if cn=='#32770':
                            kids=windows(w);types={cls(c) for c in kids};row['classes']=sorted(types)
                            if 'DirectUIHWND' in types and t.child(w,1) and t.child(w,2):return w
                            # Only a plain owned error message, never the picker namespace or its text.
                            if types.issubset({'Static','Button'}) and t.child(w,1) and not t.child(w,2):
                                row['message']=[txt(c)[:180] for c in kids if cls(c)=='Static']
                        observed.append(row)
                    report['after_click']=observed
                dlg=until(picker)
                if dlg==-1:
                    report['steps'].append([n,'ERROR','no picker']);break
                # Only inspect classes, never enumerate shell item names or capture its window.
                children=windows(dlg);classes={cls(w) for w in children};require('DirectUIHWND' in classes,'not modern picker')
                sample=root/f'picker-owned-{n}.bmp';deadline=time.monotonic()+2
                while not sample.is_file() and time.monotonic()<deadline:time.sleep(.05)
                if sample.is_file():
                    require(sample.resolve()==sample and sample.stat().st_size<=512*128*4+4096,'unexpected sample file');own(dlg)
                    with sample_stream(sample) as stream,Image.open(stream) as img:
                        require(img.format=='BMP' and 20<=img.width<=512 and 8<=img.height<=128,'unexpected sample bounds');img.load();roi=img.convert('L').crop((img.width//8,img.height//4,img.width-img.width//8,img.height-img.height//4));hist=roi.histogram();painted=sum(bool(z) for z in hist)>3 and sum(hist)-max(hist)>20
                        if painted:
                            cw=t.child(dlg,1);own(cw);require(cls(cw)=='Button' and txt(cw).lower() in ('выбор папки','выбрать папку','select folder'),'unverified observed button');pid=d();t.pidof(cw,C.byref(pid));action='accept' if accept else 'cancel'
                            key=f'picker-owned-{n}-{action}.png';img.save(out/key);report.setdefault('in_process_candidates',[]).append(dict(index=n,action=action,dialog=dlg,button=cw,pid=pid.value,caption=txt(cw),file=key,sha256=hashlib.sha256((out/key).read_bytes()).hexdigest(),method='in-process WM_PRINTCLIENT IDOK'))
                if not accept and report['title_control']=='passed':
                    try:
                        own(dlg);title=('Папка программы','Папка черновиков')[n];require(txt(dlg)==title,'non-neutral dialog title')
                        # Refuse a custom frame: DWM supplies a standard caption-button area and
                        # WM_NCHITTEST must mark the middle of the proposed band as HTCAPTION.
                        wr=W.RECT();require(t.api(u,'GetWindowRect',i,h,C.POINTER(W.RECT))(dlg,C.byref(wr)),'picker rect')
                        cp=W.POINT();require(t.api(u,'ClientToScreen',i,h,C.POINTER(W.POINT))(dlg,C.byref(cp)),'picker client')
                        x=(wr.left+wr.right)//2;y=(wr.top+cp.y)//2
                        require(t.msg(dlg,0x84,0,((y&65535)<<16)|(x&65535))==2,'nonstandard caption hit test')
                        cbounds=W.RECT();hr=t.api(C.WinDLL('dwmapi'),'DwmGetWindowAttribute',C.c_long,h,d,C.POINTER(W.RECT),d)(dlg,5,C.byref(cbounds),C.sizeof(cbounds))
                        require(hr==0 and cbounds.right>cbounds.left and 0<cbounds.bottom<=cp.y-wr.top,'custom or unverified frame')
                        band=title_strip(dlg);title_images[n]=band
                        if n==1 and 0 in title_images:
                            first=title_images[0];require(first.size==band.size and ImageChops.difference(first,band).crop((10,3,min(450,band.width-10),band.height-2)).getbbox(),'unchanged title pixels; no image saved')
                            for idx,img in sorted(title_images.items()):
                                name=f'picker-{idx}-title.png';img.save(out/name);report.setdefault('title_bands',[]).append(name)
                    except (RuntimeError,OSError) as err:report.setdefault('title_errors',[]).append(str(err))
                if not accept:
                    for ident,tag in ((1,'select'),(2,'cancel')):
                        cw=t.child(dlg,ident);own(cw);require(cls(cw)=='Button','unexpected button class')
                        caption=txt(cw);require(caption.lower() in ('выбор папки','выбрать папку','отмена','select folder','cancel'),'non-neutral picker button')
                        pid=d();t.pidof(cw,C.byref(pid));row=dict(caption=caption,pid=pid.value,dialog=dlg,hwnd=cw,modern='DirectUIHWND' in classes,nonuniform=False,attempts=[])
                        report.setdefault('picker_buttons',[]).append(row)
                        # WM_PRINT also requests non-client/child painting on the verified button.
                        # Never render the picker into a bitmap: its shell view can contain private names.
                        for method in ('PrintWindow','WM_PRINTCLIENT','WM_PRINT'):
                            try:
                                pix=frame(cw,own,method);w,ht=pix.size
                                center=pix.crop((w//8,ht//4,w-w//8,ht-ht//4));hist=center.convert('L').histogram()
                                varied=sum(bool(z) for z in hist)>3 and sum(hist)-max(hist)>20
                                row['attempts'].append([method,'painted center' if varied else 'uniform/sentinel'])
                                if varied:
                                    name=f'picker-{n}-{tag}.png';pix.save(out/name);row.update(file=name,method=method,nonuniform=True);break
                            except (RuntimeError,OSError) as err:
                                row['attempts'].append([method,str(err)[:100]])
                if accept:
                    control_id=t.api(u,'GetDlgCtrlID',i,h)
                    candidates=[w for w in children if cls(w)=='Edit']
                    report['edit_ids']=[(control_id(w),control_id(t.owner(w,4) or w)) for w in candidates]
                    filename=[w for w in candidates if control_id(w) in (1001,1152,1148)]
                    edit=filename[0] if len(filename)==1 else (candidates[0] if len(candidates)==1 else None)
                    require(edit,'ambiguous filename Edit: '+repr(report['edit_ids']))
                    own(edit);text=C.create_unicode_buffer(str(alt[n]));t.msg(edit,0xc,0,C.addressof(text));click(t.child(dlg,1))
                else:click(t.child(dlg,2))
                until(lambda:not t.visible(dlg));expect=before.copy()
                if accept:expect[n]=str(alt[n])
                until(lambda:values()==expect);report['steps'].append([n,'accept' if accept else 'cancel','independent path verified'])
            if 'error_dialog' in report:break
        b=frame(wizard,own);a.save(out/'welcome-before.png');b.save(out/'welcome-after.png');areas=[]
        for field in edits:
            r=W.RECT();t.api(u,'GetWindowRect',i,h,C.POINTER(W.RECT))(field,C.byref(r));pt=W.POINT(r.left,r.top);t.api(u,'ScreenToClient',i,h,C.POINTER(W.POINT))(wizard,C.byref(pt));roi=(pt.x,pt.y,pt.x+r.right-r.left,pt.y+r.bottom-r.top)
            diff=ImageChops.difference(a.crop(roi),b.crop(roi)).convert('L');areas.append(sum(bool(v) for v in diff.tobytes()))
        report['changed_pixels_by_field']=areas;report['pixels_verified']=all(v>20 for v in areas)
        click(next(w for w in windows(wizard) if txt(w)=='Отмена'))
        def finish():
            if t.waitproc(p.handle,0)==0:return True
            for w in windows():
                if cls(w)=='#32770' and t.child(w,6):click(t.child(w,6))
                elif cls(w)=='TTaskDialogForm' and t.owner(w,4)==wizard:
                    for c in windows(w):
                        if cls(c) in ('TNewButton','TButton') and txt(c).lower() in ('да','yes','выйти'):click(c);break
            return False
        until(finish);require(entries()==initial,'unexpected content after cancel')
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER,'Software\\Highlight.Setup.Tests\\'+guid):raise RuntimeError('registration after cancel')
        except FileNotFoundError:pass
        report['cancel_clean']=True
    finally:
        for proc in [*workers.values(),p.handle]:
            if proc:
                if t.waitproc(proc,0)==258:t.api(k,'TerminateProcess',i,h,d)(proc,1);t.waitproc(proc,3000)
                t.close(proc)
        if p.thread:t.close(p.thread)
        bind(old);t.api(u,'CloseDesktop',i,h)(desk)
        (out/'welcome.json').write_text(json.dumps(report,indent=2),encoding='utf-8')
        for path in sorted(root.rglob('*'),key=lambda x:len(x.parts),reverse=True):
            if path.is_dir() and str(path.relative_to(root)) in initial:path.rmdir()
        root.rmdir();(out/'welcome.json').write_text(json.dumps(report,indent=2),encoding='utf-8');print(report,flush=True)
    require('error_dialog' not in report and report['steps']==[[n,action,'independent path verified'] for n in (0,1) for action in ('cancel','accept')], 'did not verify all four independent picker actions')
    require(report.get('cancel_clean'),'wizard cancellation not verified')
    buttons_ok=len(report.get('picker_buttons',[]))==4 and all(x['nonuniform'] for x in report['picker_buttons'])
    bands=report.get('title_bands',[]);titles_ok=False
    if len(bands)==2:
        with Image.open(out/bands[0]) as left, Image.open(out/bands[1]) as right:
            titles_ok=left.size==right.size and bool(ImageChops.difference(left,right).crop((10,3,min(450,left.width-10),left.height-2)).getbbox())
    owned_ok={(row['index'],row['action']) for row in report.get('in_process_candidates',[])}=={(n,a) for n in (0,1) for a in ('cancel','accept')}
    require(owned_ok or buttons_ok or titles_ok,'no complete picker pixel evidence; inspect captions independently')
    require(report.get('pixels_verified'),'real field pixel change not verified')


if __name__=='__main__':
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('--exe',required=True,type=Path);ap.add_argument('--sha256',required=True);ap.add_argument('--out',required=True,type=Path);args=ap.parse_args();run(args.exe.resolve(),args.sha256,args.out)
