"""Exercise only a newly launched current Highlight on an idle Windows desktop."""
import argparse
import ctypes as C
from ctypes import wintypes as W
import hashlib
from pathlib import Path
import subprocess
import shutil
import time

U = C.WinDLL('user32', use_last_error=True)
K = C.WinDLL('kernel32', use_last_error=True)
A = C.WinDLL('advapi32', use_last_error=True)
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
reg = api(U, 'RegisterHotKey', I, H, I, D, D)
unreg = api(U, 'UnregisterHotKey', I, H, I)
child = api(U, 'GetDlgItem', H, H, I)
op = api(K, 'OpenProcess', H, D, I, D)
close = api(K, 'CloseHandle', I, H)
image = api(K, 'QueryFullProcessImageNameW', I, H, D, W.LPWSTR, C.POINTER(D))
token = api(A, 'OpenProcessToken', I, H, D, C.POINTER(H))
info = api(A, 'GetTokenInformation', I, H, I, H, D, C.POINTER(D))
waitproc = api(K, 'WaitForSingleObject', D, H, D)
exitcode = api(K, 'GetExitCodeProcess', I, H, C.POINTER(D))


class Icon(C.Structure):
    _fields_ = [('size', D), ('hwnd', H), ('id', D), ('guid', C.c_byte * 16)]


rect = api(S, 'Shell_NotifyIconGetRect', C.c_long, C.POINTER(Icon), C.POINTER(W.RECT))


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


def highlighted(flags):
    return flags != 0xffffffff and bool(flags & 0x80)


def matches_image(handle, exe):
    name, size = C.create_unicode_buffer(32768), D(32768)
    return image(handle, 0, name, C.byref(size)) and Path(name.value) == exe


def find_host(exe):
    for hwnd, pid, classname, _, thread in windows():
        if classname != 'HighlightExperiment' or owner(hwnd, 4):
            continue
        candidate = op(0x101000, False, pid)
        if not candidate:
            continue
        selected = False
        try:
            if matches_image(candidate, exe) and rect(C.byref(Icon(C.sizeof(Icon), hwnd, 1)), C.byref(W.RECT())) == 0:
                selected = True
                return hwnd, pid, thread, candidate
        finally:
            if not selected:
                close(candidate)
    return None


def sample(exe, busy, config):
    before = windows()
    assert not any(x[2] == 'HighlightExperiment' for x in before), 'Existing UI; not touching it'
    assert reg(None, 77, 10, 90), 'Shortcut already in use'
    if not busy:
        assert unreg(None, 77)
    proc = None
    host = None
    def owned(hwnd):
        found = D()
        return (proc and waitproc(proc, 0) == 258 and pidof(hwnd, C.byref(found)) == thread
                and found.value == pid)
    def checked_post(hwnd, *args):
        assert owned(hwnd), 'Foreign or stale window'
        return post(hwnd, *args)
    def checked_msg(hwnd, *args):
        assert owned(hwnd), 'Foreign or stale window'
        return msg(hwnd, *args)
    try:
        subprocess.run(['explorer.exe', str(exe)], check=False)
        host, pid, thread, proc = until(lambda: find_host(exe))
        tok, elevation, size = H(), D(), D()
        assert token(proc, 8, C.byref(tok))
        try:
            assert info(tok, 20, C.byref(elevation), 4, C.byref(size)) and elevation.value == 0
        finally:
            close(tok)
        icon = Icon(C.sizeof(Icon), host, 1)
        until(lambda: rect(C.byref(icon), C.byref(W.RECT())) == 0)
        mine = lambda: [x for x in windows() if x[1] == pid and x[4] == thread]
        if busy:
            dialog = until(lambda: next((x[0] for x in mine() if x[2] == '#32770' and visible(x[0])), None))
            checked_msg(dialog, 0x111, 1)
        else:
            assert not reg(None, 78, 10, 90) and C.get_last_error() == 1409
            assert checked_post(host, 0x312, 1, (90 << 16) | 10)
            until(lambda: len([x for x in mine() if visible(x[0])]) >= 3)
        old = {x[0] for x in mine() if x[2] == 'HighlightExperiment' and visible(x[0])}
        # Open native tray menu; choose its first item on the application's own menu window.
        assert checked_post(host, 0x8002, 0, 0x1007b)
        menu = until(lambda: next((x[0] for x in mine() if x[2] == '#32768' and visible(x[0])), None))
        menu_handle = checked_msg(menu, 0x1e1)  # MN_GETHMENU
        state = api(U, 'GetMenuState', D, H, I, I)
        assert checked_post(menu, 0x100, 0x28, 0)
        until(lambda: highlighted(state(menu_handle, 0, 0x400)))
        assert checked_post(menu, 0x100, 13, 0)
        prefs = until(lambda: next((x[0] for x in mine() if x[3] == 'Настройки' and visible(x[0])), None))
        slider = child(prefs, 1)
        assert old.issubset({x[0] for x in mine() if visible(x[0])}) and slider
        if busy:
            assert checked_msg(slider, 0x400) == 36
        else:
            assert checked_msg(slider, 0x400) == 14
            checked_msg(slider, 0x405, 1, 36)
            checked_msg(prefs, 0x114, 4, slider)
            until(lambda: config.exists() and config.read_text().strip() == '36')
        checked_msg(prefs, 0x10)
        assert all(visible(x) for x in old)
        assert checked_post(host, 0x8002, 0, 0x1007b)
        menu = until(lambda: next((x[0] for x in mine() if x[2] == '#32768' and visible(x[0])), None))
        menu_handle = checked_msg(menu, 0x1e1)
        assert checked_post(menu, 0x100, 0x26, 0)
        until(lambda: highlighted(state(menu_handle, 2, 0x400)))
        assert checked_post(menu, 0x100, 13, 0)
        assert waitproc(proc, 2500) == 0 and rect(C.byref(icon), C.byref(W.RECT())) != 0
        host = None  # Native Exit closed this host; do not reuse its HWND.
        print(f'pid={pid} elevated=0 tray=registered busy={busy} visible_overlay_windows={len(old)} dim=36 tray_exit=ok')
    finally:
        if host and owned(host):
            checked_post(host, 0x10, 0, 0)
        if proc:
            try:
                assert waitproc(proc, 2500) == 0, 'Own process still active'
                code = D()
                assert exitcode(proc, C.byref(code)) and code.value == 0
            finally:
                close(proc)
        if busy:
            assert unreg(None, 77)
    assert reg(None, 78, 10, 90) and unreg(None, 78), 'Shortcut not released'


if __name__ == '__main__':
    if not __debug__:
        raise SystemExit('Run without -O: safety checks are required')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('sha256')
    parser.add_argument('--check-refusal', action='store_true', help='Simulate a pre-existing application without sending any messages')
    args = parser.parse_args()
    exe = (Path(__file__).resolve().parents[1] / 'target/local-preview/current/highlight.exe').resolve(strict=True)
    def verify(path):
        assert hashlib.sha256(path.read_bytes()).hexdigest().upper() == args.sha256.upper()
    verify(exe)
    if args.check_refusal:
        from unittest.mock import patch
        with patch(__name__ + '.windows', return_value=[(None, 123, 'HighlightExperiment', '', 456)]), patch.object(subprocess, 'run') as launch, patch(__name__ + '.reg') as register, patch(__name__ + '.post') as deliver:
            try:
                sample(exe, False, None)
            except AssertionError as error:
                assert 'Existing UI' in str(error)
            else:
                raise RuntimeError('Foreign instance was not rejected')
            launch.assert_not_called()
            register.assert_not_called()
            deliver.assert_not_called()
        mixed = [(1, 11, 'HighlightExperiment', '', 111), (2, 22, 'HighlightExperiment', '', 222)]
        with patch(__name__ + '.windows', side_effect=[[], mixed]), patch(__name__ + '.owner', return_value=0), patch(__name__ + '.op', side_effect=[101, 202]), patch(__name__ + '.matches_image', side_effect=[False, True]), patch(__name__ + '.rect', return_value=0) as tray_rect, patch(__name__ + '.close') as release:
            assert find_host(exe) is None
            assert find_host(exe) == (2, 22, 222, 202)
            release.assert_called_once_with(101)
            tray_rect.assert_called_once()
        assert not highlighted(0xffffffff)
        print('Foreign instance rejected before launch, registration or message delivery')
        raise SystemExit(0)
    # A random private workspace is intentionally outside the shared preview.
    # The normal Explorer token must be able to traverse the directory; inherit
    # the working copy's ACL rather than an administrator-only temp ACL.
    import uuid
    private = exe.parents[2] / ('highlight-lifecycle-' + uuid.uuid4().hex)
    private.mkdir(mode=0o755)
    try:
        clone = private.resolve() / 'highlight.exe'
        shutil.copyfile(exe, clone)
        config = clone.parent / 'settings' / 'dimming.txt'
        for busy in (False, True):
            verify(clone)
            sample(clone, busy, config)
        verify(clone)
    finally:
        assert private.resolve(strict=True) == private and private.parent == exe.parents[2]
        for entry in (config, config.parent, clone):
            if entry.exists():
                assert entry.resolve(strict=True) == entry
                if entry == config:
                    assert entry.read_bytes().strip() == b'36'
                if entry == clone:
                    verify(entry)
                entry.rmdir() if entry.is_dir() else entry.unlink()
        private.rmdir()
    verify(exe)
    print('EXIT 0; shortcut released after both runs; private test copy removed')
