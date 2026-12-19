import io
from contextlib import redirect_stdout, redirect_stderr
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

with patch.object(sys, 'path', [str(Path(__file__).resolve().parents[2] / 'scripts/release'), *sys.path]):
    import pr


class DraftPR(unittest.TestCase):
    def test_preview_never_calls_github(self):
        notes = '## Русский\n- Новое\n## English\n- New'
        with patch.object(sys, 'argv', ['pr.py', '--title', 'Test']), patch.object(pr.subprocess, 'check_output', side_effect=[b'feature/example', notes.encode()]) as git, patch.object(Path, 'read_text', return_value=notes), patch.object(pr.subprocess, 'run') as remote, redirect_stdout(io.StringIO()) as output:
            pr.main()
            remote.assert_not_called()
            self.assertEqual(git.call_count, 2)
            self.assertIn(notes, output.getvalue())

    def test_remote_mismatch_stops_draft(self):
        notes = '## Русский\n- Новое\n## English\n- New'
        with patch.object(sys, 'argv', ['pr.py', '--create', '--title', 'Test']), patch.object(pr.subprocess, 'check_output', side_effect=[b'bugfix/test', notes.encode(), b'', b'abc']), patch.object(Path, 'read_text', return_value=notes), patch.object(pr.subprocess, 'run') as remote, redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            try:
                pr.main()
            finally:
                remote.assert_not_called()
