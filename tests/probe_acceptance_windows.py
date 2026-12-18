"""Shared process, window and notification fixtures for isolated Windows probes."""
import ctypes as C
from ctypes import wintypes as W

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
