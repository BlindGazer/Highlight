"""Run the pinned, audited release libtest on a fresh non-input Win32 desktop.

Ordinary token: python -B tests/run_private_rust_suite.py --exe RELEASE_LIBTEST --sha256 EXPECTED NEW_OUTPUT_DIR
Use a trusted build and an independently supplied digest. The test-name fingerprint is checked separately.
"""
import argparse
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
import msvcrt
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import uuid

from check_windows_lifecycle import api, U, K, H, D, I

# Normalised complete --list output (names, types, total); count alone is insufficient.
LIST_SHA256 = '1e36104848cccf8b60191e9c769d9a21d4e8b868247be4f34967749c48600fd0'


class Startup(C.Structure):
    _fields_ = [('cb', D), ('reserved', W.LPWSTR), ('desktop', W.LPWSTR), ('title', W.LPWSTR),
                ('dimensions', D * 7), ('flags', D), ('show', W.WORD), ('size2', W.WORD),
                ('buf', H), ('std', H * 3)]


class Process(C.Structure):
    _fields_ = [('process', H), ('thread', H), ('pid', D), ('tid', D)]


def checked(result, operation):
    if not result:
        raise OSError(f'{operation}: {C.WinError(C.get_last_error())}')
    return result


def execute(out, image, sha256):
    if not re.fullmatch(r'[0-9a-fA-F]{64}', sha256):
        raise ValueError('expected SHA-256: exactly 64 hex digits')
    sha256 = sha256.lower()
    if C.windll.shell32.IsUserAnAdmin():
        raise RuntimeError('ordinary token required')
    source_digest = hashlib.sha256(image.read_bytes()).hexdigest()
    if source_digest != sha256:
        raise ValueError('source SHA-256 mismatch; no fixture created')
    out.mkdir(parents=True, exist_ok=False)
    root = Path(tempfile.mkdtemp(prefix='Highlight-Rust-Test-'))
    exe = root / image.name
    shutil.copyfile(image, exe)
    copy_digest = hashlib.sha256(exe.read_bytes()).hexdigest()
    if copy_digest != sha256:
        refusal = dict(reason='fixture copy SHA-256 mismatch', source=str(image), expected_sha256=sha256,
                       source_sha256=source_digest, copy_sha256=copy_digest, retained_copy=str(exe), attempts=[])
        (out / 'copy-mismatch.json').write_text(json.dumps(refusal, indent=2), encoding='utf8')
        raise RuntimeError('fixture copy SHA-256 mismatch; unknown file left untouched')
    name = 'HighlightRust' + uuid.uuid4().hex
    child_env = dict(os.environ)
    child_env.update(TEMP=str(root), TMP=str(root), HIGHLIGHT_TEST_DESKTOP=name)
    # CreateProcessW expects case-insensitively sorted UTF-16 entries followed by two NULs.
    entries = sorted(child_env.items(), key=lambda item: item[0].upper())
    environment = C.create_unicode_buffer('\0'.join(f'{key}={value}' for key, value in entries) + '\0')
    desk = checked(api(U, 'CreateDesktopW', H, W.LPCWSTR, H, H, D, D, H)(name, None, None, 0, 511, None), 'CreateDesktopW')
    report = dict(image=str(image), fixture=str(root), sha256=sha256, desktop=name, attempts=[])
    wait = api(K, 'WaitForSingleObject', D, H, D)
    close = api(K, 'CloseHandle', I, H)

    child_stopped = True

    def launch(label, args):
        nonlocal child_stopped
        with open(os.devnull, 'rb') as stdin, (out / (label + '.stdout')).open('xb') as stdout, (out / (label + '.stderr')).open('xb') as stderr:
            si, proc = Startup(), Process()
            si.cb, si.desktop, si.flags = C.sizeof(si), name, 0x100  # STARTF_USESTDHANDLES
            cmd = C.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
            for index, stream in enumerate((stdin, stdout, stderr)):
                handle = msvcrt.get_osfhandle(stream.fileno())
                os.set_handle_inheritable(handle, True)
                si.std[index] = handle
            checked(api(K, 'CreateProcessW', I, W.LPCWSTR, W.LPWSTR, H, H, I, D, H, W.LPCWSTR, C.POINTER(Startup), C.POINTER(Process))(
                str(exe), cmd, None, None, True, 0x08000400, C.cast(environment, H), str(root), C.byref(si), C.byref(proc)), 'CreateProcessW')
            child_stopped = False
            try:
                result = wait(proc.process, 90000)
                if result != 0:
                    error = C.get_last_error()
                    checked(api(K, 'TerminateProcess', I, H, D)(proc.process, 124), 'TerminateProcess')
                    if wait(proc.process, 5000) != 0:
                        raise RuntimeError('termination not confirmed')
                    if result != 258:
                        raise OSError(f'WaitForSingleObject: {C.WinError(error)}')
                child_stopped = True
                code = D()
                checked(api(K, 'GetExitCodeProcess', I, H, C.POINTER(D))(proc.process, C.byref(code)), 'GetExitCodeProcess')
                report['attempts'].append(dict(label=label, pid=proc.pid, args=args, exit=code.value, timeout=result == 258))
            finally:
                checked(close(proc.thread), 'CloseHandle(thread)')
                checked(close(proc.process), 'CloseHandle(process)')
        return code.value, (out / (label + '.stdout')).read_text(encoding='utf8', errors='replace')

    try:
        code, listing = launch('list', ['--list'])
        if code or hashlib.sha256(listing.strip().encode()).hexdigest() != LIST_SHA256:
            raise RuntimeError(f'listing exit={code} or audited list mismatch')
        code, text = launch('suite', ['--test-threads=1'])
        if code:
            for index, test in enumerate(re.findall(r'^test (\S+) \.\.\. FAILED$', text, re.M)):
                if test + ': test' in listing.splitlines():
                    launch(f'exact-{index}', ['--exact', test, '--test-threads=1'])
        elif '67 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' not in text:
            raise RuntimeError('incomplete suite even though process exited successfully')
        return code
    finally:
        cleanup = report['cleanup'] = dict(child_stopped=child_stopped, desktop_closed=False, copy_removed=False, root_removed=False)
        try:
            checked(api(U, 'CloseDesktop', I, H)(desk), 'CloseDesktop')
            cleanup['desktop_closed'] = True
            # Never traverse a replacement junction or delete unexpected artifacts.
            if root.resolve() == root and root.is_dir():
                if child_stopped and exe.resolve() == exe and exe.is_file() and hashlib.sha256(exe.read_bytes()).hexdigest() == sha256:
                    exe.unlink()
                    cleanup['copy_removed'] = True
                cleanup['remaining'] = sorted(entry.name for entry in root.iterdir())
                if child_stopped and not cleanup['remaining']:
                    root.rmdir()
                    cleanup['root_removed'] = True
            else:
                cleanup['retained'] = 'fixture path changed or disappeared'
        finally:
            (out / 'results.json').write_text(json.dumps(report, indent=2), encoding='utf8')


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('output', type=Path)
    cli.add_argument('--exe', required=True, type=Path)
    cli.add_argument('--sha256', required=True)
    args = cli.parse_args()
    raise SystemExit(execute(args.output.resolve(), args.exe.resolve(strict=True), args.sha256))
