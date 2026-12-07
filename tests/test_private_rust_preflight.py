"""Negative preflight tests; fixtures are inert bytes, never executable code."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import run_private_rust_suite as runner


class Preflight(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.source = self.base / 'fixture.bin'
        self.source.write_bytes(b'neutral fixture')
        self.out = self.base / 'output'

    def test_wrong_source_hash_creates_no_fixture_or_output(self):
        with patch.object(runner.C.windll.shell32, 'IsUserAnAdmin', return_value=0), \
             patch.object(runner.tempfile, 'mkdtemp') as mkdir, patch.object(runner, 'api') as win32:
            with self.assertRaisesRegex(ValueError, 'source SHA-256 mismatch'):
                runner.execute(self.out, self.source, '0' * 64)
            mkdir.assert_not_called()
            win32.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_wrong_copy_is_logged_preserved_and_never_launched(self):
        root = self.base / 'fixture'
        root.mkdir()
        expected = hashlib.sha256(self.source.read_bytes()).hexdigest()
        with patch.object(runner.C.windll.shell32, 'IsUserAnAdmin', return_value=0), \
             patch.object(runner.tempfile, 'mkdtemp', return_value=str(root)), \
             patch.object(runner.shutil, 'copyfile', side_effect=lambda src, dst: dst.write_bytes(b'changed')), \
             patch.object(runner, 'api') as win32:
            with self.assertRaisesRegex(RuntimeError, 'fixture copy SHA-256 mismatch'):
                runner.execute(self.out, self.source, expected)
            win32.assert_not_called()
        record = json.loads((self.out / 'copy-mismatch.json').read_text())
        self.assertEqual(record['attempts'], [])
        self.assertEqual(record['copy_sha256'], hashlib.sha256(b'changed').hexdigest())
        self.assertEqual(Path(record['retained_copy']).read_bytes(), b'changed')


if __name__ == '__main__':
    unittest.main()
