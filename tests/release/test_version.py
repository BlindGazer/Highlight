"""Release version rules; Git and filesystem mutations are mocked."""

import io
import unittest
from unittest.mock import call, patch
from contextlib import redirect_stderr, redirect_stdout

from scripts.release import version as v

OLD = '1.2.3-alpha.9'
NEW = '1.2.3-alpha.10'
MANIFEST = f"[package]\r\nname = 'highlight'\r\nversion  = '{OLD}' # keep\r\n[dependencies]\r\nfoo = '{OLD}'"
ROW = f'[[package]]\nname = "highlight"\nversion = "{OLD}"\n'
LOCK = 'version = 4\n' + ROW + 'source = "registry+x"\n' + ROW + 'dependencies = [\n "foo",\n]\n'


class Versions(unittest.TestCase):
    def test_precedence(self):
        ordered = ['alpha', 'alpha.1', 'alpha.beta', 'beta', 'beta.2', 'beta.11', 'rc.1']
        keys = [v.precedence('1.0.0-' + item) for item in ordered] + [v.precedence('1.0.0')]
        self.assertTrue(all(a < b for a, b in zip(keys, keys[1:])))
        self.assertEqual(v.precedence('1.0.0+a.00'), v.precedence('1.0.0+b'))
        for bad in ['1.2', '01.2.0', 'v1.0.0', '1.0.0-01', '1.0.0+a..b', '1.0.0-α']:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                v.precedence(bad)

    def test_bump(self):
        for arg, want in [('major', '2.0.0'), ('minor', '1.3.0'), ('patch', '1.2.4'), (NEW, NEW)]:
            self.assertEqual(v.bump(OLD, arg), want)
        for target in ['1.2.2', OLD, OLD + '+build']:
            with self.assertRaises(ValueError):
                v.bump(OLD, target)

    def test_invalid_local_package(self):
        for lock in [LOCK + ROW, LOCK.replace('name = "highlight"', 'name = "other"'),
                     LOCK.replace(OLD, '1.0.0'), 'version = = 4']:
            with self.assertRaises(ValueError):
                v.checked_version((MANIFEST, lock))

    def invoke(self, *args, lock=LOCK):
        with patch.object(v.Path, 'read_bytes', side_effect=[MANIFEST.encode(), lock.encode()]), \
                patch.object(v.Path, 'write_bytes', autospec=True) as write, \
                redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()):
            v.main(args)
        return out.getvalue().strip(), write.call_args_list

    def test_updates_only_local_version_bytes(self):
        output, writes = self.invoke('bump', NEW)
        self.assertEqual(output, NEW)
        self.assertEqual(writes, [call(v.ROOT / 'Cargo.toml', MANIFEST.replace(OLD, NEW, 1).encode()),
                                  call(v.ROOT / 'Cargo.lock', NEW.join(LOCK.rsplit(OLD, 1)).encode())])

    def test_check_base(self):
        for base in [OLD, '1.2.2', NEW]:
            with self.subTest(base=base), patch.object(v.subprocess, 'check_output', side_effect=[
                b'abc123\n', MANIFEST.replace(OLD, base).encode(), LOCK.replace(OLD, base).encode()
            ]) as git:
                if base == NEW:
                    with self.assertRaises(SystemExit) as error:
                        self.invoke('check', '--base', 'main')
                    self.assertEqual(error.exception.code, 1)
                else:
                    self.assertEqual(self.invoke('check', '--base', 'main'), (OLD, []))
                self.assertEqual(git.call_args_list[1].args[0], ['git', 'show', 'abc123:Cargo.toml'])

    def test_preflight_before_write(self):
        # Valid TOML outside the supported Cargo-generated layout: refuse rather than reformat.
        lock = LOCK.replace('version = "', '"version" = "')
        with patch.object(v.Path, 'read_bytes', side_effect=[MANIFEST.encode(), lock.encode()]), \
                patch.object(v.Path, 'write_bytes') as write, redirect_stderr(io.StringIO()), \
                self.assertRaises(SystemExit):
            v.main(['bump', NEW])
        write.assert_not_called()
