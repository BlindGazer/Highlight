"""Observe the alpha.7 direct uninstall route on a private non-input desktop."""
import ctypes as c
from ctypes import wintypes as w
import hashlib
import os
from pathlib import Path
import re
import sys
import time
import uuid


def paint_control(hwnd, pid, output, caption=False):
    """Render only a verified caption or Cancel child, never the Shell tree."""
    from PIL import Image, ImageChops
    u,g=c.windll.user32,c.windll.gdi32
    H=w.HANDLE; D=w.DWORD
    def fn(lib,name,result,*args):
        f=getattr(lib,name); f.argtypes=args; f.restype=result; return f
    owner=D();fn(u,'GetWindowThreadProcessId',D,H,c.POINTER(D))(hwnd,c.byref(owner));assert owner.value==pid
    rc=w.RECT(); assert fn(u,'GetClientRect',w.BOOL,H,c.POINTER(w.RECT))(hwnd,c.byref(rc));width,height=rc.right,rc.bottom;assert 8<=width<=4096 and 8<=height<=512
    import struct
    header=struct.pack('<IiiHHIIiiII',40,width,-height,1,32,0,0,0,0,0,0);bits=c.c_void_p()
    dc=fn(g,'CreateCompatibleDC',H,H)(None);assert dc
    bm=fn(g,'CreateDIBSection',H,H,c.c_void_p,D,c.POINTER(c.c_void_p),H,D)(dc,header,0,c.byref(bits),None,0);assert bm
    select=fn(g,'SelectObject',H,H,H);old=select(dc,bm);assert old
    send=fn(u,'SendMessageW',c.c_ssize_t,H,w.UINT,c.c_size_t,c.c_ssize_t)
    try:
        imgs=[]
        for pressed in (0,1,0):
            if caption:
                expected=('Highlight AAAAA','Highlight WWWWW')[pressed]
                value=c.create_unicode_buffer(expected);actual=c.create_unicode_buffer(64)
                assert send(hwnd,0xc,0,c.addressof(value))  # WM_SETTEXT
                assert send(hwnd,0xd,len(actual),c.addressof(actual))==len(expected) and actual.value==expected
                print('WM_GETTEXT:',actual.value)
            else:
                send(hwnd,0xf3,pressed,0)  # BM_SETSTATE, no click
                assert bool(send(hwnd,0xf2,0,0)&4)==bool(pressed)
            time.sleep(.2);c.memset(bits,0xa5,width*height*4)
            ok=fn(u,'PrintWindow',w.BOOL,H,H,D)(hwnd,dc,1);g.GdiFlush();im=Image.frombytes('RGB',(width,height),c.string_at(bits,width*height*4),'raw','BGRX');imgs.append(im)
            print('caption' if caption else 'button','PrintWindow',pressed,ok,im.getextrema())
        def sensitive(a,b,d):return (len(a.getcolors(width*height))>1 and len(b.getcolors(width*height))>1 and ImageChops.difference(a,b).getbbox() is not None and ImageChops.difference(a,d).getbbox() is None)
        if caption:
            print('changed bounding boxes A/B, A/A-return:',ImageChops.difference(imgs[0],imgs[1]).getbbox(),ImageChops.difference(imgs[0],imgs[2]).getbbox())
            if not sensitive(*imgs):
                print('Caption channel rejected; no PNG saved');return
        assert sensitive(*imgs) and not sensitive(imgs[0],imgs[0],imgs[0]) and not sensitive(imgs[0],Image.new('RGB',(width,height)),imgs[0]), 'Own button states not visually distinguished'
        output.mkdir(parents=True,exist_ok=True)
        for i,im in enumerate(imgs):im.save(output/(('legacy-caption-' if caption else 'legacy-button-')+str(i)+'.png'))
    finally:
        select(dc,old);fn(g,'DeleteObject',w.BOOL,H)(bm);fn(g,'DeleteDC',w.BOOL,H)(dc)


def probe(exe, output=None, caption=False):
    if not __debug__:
        raise RuntimeError('Run without -O; the isolation checks are required')
    exe = exe.resolve(strict=True)
    assert exe.parent.parent.parent == Path(os.environ['TEMP']).resolve()
    assert re.fullmatch(r'Highlight-Setup-Test-[0-9a-f]{32}', exe.parent.parent.name)
    assert exe.name == 'Highlight-Uninstall.exe' and exe.parent.name == 'App path'
    assert hashlib.sha256(exe.read_bytes()).hexdigest() == '08328865dec5aec35241c09db29c1c9f5caae03ddca38ceff8890d0e3b70cb13'
    assert not c.windll.shell32.IsUserAnAdmin()
    u, k = c.WinDLL('user32', use_last_error=True), c.WinDLL('kernel32', use_last_error=True)
    H, D, I, L, S = w.HANDLE, w.DWORD, w.BOOL, c.c_ssize_t, w.LPWSTR
    def api(lib, name, result, *args):
        f = getattr(lib, name); f.restype = result; f.argtypes = args; return f
    class Startup(c.Structure):
        _fields_ = [('cb',D),('reserved',S),('desktop',S),('title',S),('geometry',D*8),('show',w.WORD),('reserved2',w.WORD),('bytes',H),('handles',H*3)]
    class Process(c.Structure):
        _fields_ = [('process',H),('thread',H),('pid',D),('tid',D)]
    name = 'HighlightDirect'+uuid.uuid4().hex
    desk = api(u,'CreateDesktopW',H,S,S,H,D,D,H)(name,None,None,0,0x1ff,None); assert desk
    orig=api(u,'GetThreadDesktop',H,D)(k.GetCurrentThreadId()); sd=api(u,'SetThreadDesktop',I,H);assert sd(desk)
    info, proc = Startup(), Process(); info.cb = c.sizeof(info); info.desktop = name
    cb = c.WINFUNCTYPE(I,H,L)
    enum = api(u,'EnumDesktopWindows',I,H,cb,L); children = api(u,'EnumChildWindows',I,H,cb,L)
    pidof = api(u,'GetWindowThreadProcessId',D,H,c.POINTER(D)); text = api(u,'GetWindowTextW',c.c_int,H,S,c.c_int)
    wait = api(k,'WaitForSingleObject',D,H,D); close = api(k,'CloseHandle',I,H)
    try:
        assert api(k,'CreateProcessW',I,S,S,H,H,I,D,H,S,c.POINTER(Startup),c.POINTER(Process))(str(exe),None,None,None,False,0,None,str(exe.parent),c.byref(info),c.byref(proc)), c.get_last_error()
        end = time.monotonic()+8
        while time.monotonic()<end and wait(proc.process,0)==258:
            found=[]
            @cb
            def own(h,_):
                pid=D(); pidof(h,c.byref(pid))
                if pid.value==proc.pid: found.append(h)
                return 1
            enum(desk,own,0)
            for h in found:
                labels={}
                @cb
                def title(child,_):
                    buf=c.create_unicode_buffer(512); text(child,buf,len(buf)); labels[child]=buf.value; return 1
                title(h,0); children(h,title,0)
                label=next((child for child,t in labels.items() if t=='Выберите папку для установки Highlight'),None)
                if label:
                    if caption:
                        assert api(u,'IsChild',I,H,H)(h,label)
                        cls=c.create_unicode_buffer(64);api(u,'GetClassNameW',I,H,S,I)(label,cls,len(cls));assert cls.value.lower()=='static'
                        print('PID/dialog/caption HWND:',proc.pid,h,label);paint_control(label,proc.pid,output,True)
                    elif output:
                        button=api(u,'GetDlgItem',H,H,c.c_int)(h,2);assert button and api(u,'IsChild',I,H,H)(h,button)
                        cls=c.create_unicode_buffer(64);api(u,'GetClassNameW',I,H,S,I)(button,cls,len(cls));assert cls.value.lower()=='button'
                        paint_control(button,proc.pid,output)
                    print('Direct no-argument uninstall opens installer folder chooser; PID',proc.pid)
                    api(u,'PostMessageW',I,H,D,c.c_size_t,L)(h,0x10,0,0)
                    assert wait(proc.process,4000)==0;return
            time.sleep(.05)
        raise AssertionError('Did not observe installer chooser on private desktop')
    finally:
        if proc.process:
            if wait(proc.process,0)==258:
                api(k,'TerminateProcess',I,H,D)(proc.process,1);wait(proc.process,4000)
            close(proc.thread);close(proc.process)
        sd(orig);api(u,'CloseDesktop',I,H)(desk)


if __name__ == '__main__':
    import argparse
    cli=argparse.ArgumentParser();cli.add_argument('exe',type=Path);m=cli.add_mutually_exclusive_group();m.add_argument('--button-png',action='store_true');m.add_argument('--caption-probe',action='store_true');args=cli.parse_args()
    out=Path(__file__).resolve().parents[1]/'target/acceptance-evidence/3.1' if args.button_png or args.caption_probe else None
    probe(args.exe,out,args.caption_probe)
