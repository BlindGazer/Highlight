"""Shared Windows APIs and process identity checks for the installation and Rust probes."""
import ctypes as C
from ctypes import wintypes as W
from pathlib import Path
import time

U = C.WinDLL('user32', use_last_error=True)
K = C.WinDLL('kernel32', use_last_error=True)
S = C.WinDLL('shell32', use_last_error=True)
H, I, D = W.HANDLE, C.c_int, W.DWORD
CB = C.WINFUNCTYPE(W.BOOL, H, W.LPARAM)


def api(lib, name, ret, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = ret, args
    return fn


enum = api(U, 'EnumWindows', I, CB, W.LPARAM)
pidof = api(U, 'GetWindowThreadProcessId', D, H, C.POINTER(D))
owner = api(U, 'GetWindow', H, H, I)
visible = api(U, 'IsWindowVisible', I, H)
cls = api(U, 'GetClassNameW', I, H, W.LPWSTR, I)
title = api(U, 'GetWindowTextW', I, H, W.LPWSTR, I)
post = api(U, 'PostMessageW', I, H, D, W.WPARAM, W.LPARAM)
send = api(U, 'SendMessageTimeoutW', W.LPARAM, H, D, W.WPARAM, W.LPARAM, D, D, C.POINTER(C.c_size_t))
child = api(U, 'GetDlgItem', H, H, I)
op = api(K, 'OpenProcess', H, D, I, D)
close = api(K, 'CloseHandle', I, H)
image = api(K, 'QueryFullProcessImageNameW', I, H, D, W.LPWSTR, C.POINTER(D))
waitproc = api(K, 'WaitForSingleObject', D, H, D)
exitcode = api(K, 'GetExitCodeProcess', I, H, C.POINTER(D))


def windows():
    result = []

    @CB
    def one(h, _):
        p, name, label = D(), C.create_unicode_buffer(128), C.create_unicode_buffer(128)
        thread = pidof(h, C.byref(p))
        cls(h, name, 128)
        title(h, label, 128)
        result.append((h, p.value, name.value, label.value, thread))
        return 1

    enum(one, 0)
    return result


def until(fn):
    end = time.monotonic() + 4
    while time.monotonic() < end:
        result = fn()
        if result:
            return result
        time.sleep(.04)
    raise RuntimeError('Timed out: ' + fn.__name__)


def msg(h, m, w=0, l=0):
    value = C.c_size_t()
    if not send(h, m, w, l, 2, 500, C.byref(value)):
        raise C.WinError(C.get_last_error())
    return value.value


def matches_image(handle, exe):
    name, size = C.create_unicode_buffer(32768), D(32768)
    return image(handle, 0, name, C.byref(size)) and Path(name.value) == exe
