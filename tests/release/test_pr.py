"""Owner PR preview, single creation and reconciliation; no Git, GitHub or disk writes."""
from contextlib import redirect_stdout, redirect_stderr
from copy import deepcopy
import io
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import Mock, call, patch
import zipfile

from scripts.release import candidate as c, pr, publish as p

REPO = 'example/Highlight'
BRANCH = 'feature/example'
A, B = 'a' * 40, 'b' * 40
VERSION = '0.1.0-alpha.7'
NOTES = '## Русский\n- Новое\n## English\n- New'
HISTORY = '# Изменения\n\n## 0.1.0-alpha.5\n- Исправление'
CARGO = f'name = "highlight"\nversion = "{VERSION}"'
BUILD = c.Build(11, 1, 111, 112)
URL = f'https://github.com/{REPO}/pull/37'
QUERY = 'pulls?state=open&head=example%3Afeature%2Fexample&base=main'


class DraftPR(unittest.TestCase):
    def setUp(self):
        self.api = Mock()
        self.client = self.enterContext(patch.object(p, 'GitHub', return_value=self.api))
        self.resolve = self.enterContext(patch.object(c, 'resolve', return_value=(BUILD, {})))
        result = subprocess.CompletedProcess([], 0, (URL + '\n').encode())
        self.gh = self.enterContext(patch.object(subprocess, 'run', return_value=result))
        self.body = pr.description(A, VERSION, NOTES, HISTORY, BUILD.links(REPO, VERSION))
        self.live = dict(number=37, state='open', body=self.body.replace('\n', '\r\n'),
                         base=dict(ref='main', repo=dict(full_name=REPO)),
                         head=dict(sha=A, ref=BRANCH, repo=dict(full_name=REPO)))
        self.api.api.side_effect = [[], self.live]

    def create(self):
        return pr.create(self.api, REPO, BRANCH, A, VERSION, NOTES, HISTORY, 'Test')

    def invoke(self, create=False, working_notes=NOTES, branch=BRANCH):
        outputs = {
            ('branch', '--show-current'): branch, ('rev-parse', 'HEAD'): A,
            ('show', f'{A}:{p.NOTES}'): NOTES, ('show', f'{A}:CHANGELOG.md'): HISTORY,
            ('show', f'{A}:Cargo.toml'): '[package]\n' + CARGO,
            ('show', f'{A}:Cargo.lock'): '[[package]]\n' + CARGO,
        }
        if create:
            outputs['remote', 'get-url', 'origin'] = f'git@github.com:{REPO}.git'

        def git(command, cwd):
            self.assertEqual(command[0], 'git')
            return (outputs[tuple(command[1:])] + '\n').encode()

        argv = ['pr.py', '--title', 'Test'] + (['--create'] if create else [])
        with patch.object(sys, 'argv', argv), patch.object(subprocess, 'check_output', side_effect=git), \
                patch.object(Path, 'read_text', return_value=working_notes), redirect_stderr(io.StringIO()), \
                redirect_stdout(io.StringIO()) as output:
            pr.main()
        return output.getvalue()

    def test_preview_never_calls_github(self):
        output = self.invoke()
        self.client.assert_not_called()
        self.resolve.assert_not_called()
        self.gh.assert_not_called()
        self.assertIn(pr.description(A, VERSION, NOTES, HISTORY), output)
        self.assertIn(pr.PREVIEW, output)
        self.assertNotIn('/artifacts/', output)

    def test_create_sends_verified_links_history_and_notes_once(self):
        order = Mock()
        order.attach_mock(self.resolve, 'resolve')
        order.attach_mock(self.gh, 'write')
        order.attach_mock(self.api.api, 'read')
        self.assertEqual(self.invoke(create=True), URL + '\n')
        self.client.assert_called_once_with(REPO)
        self.assertEqual([step[0] for step in order.mock_calls],
                         ['resolve', 'read', 'resolve', 'write', 'resolve', 'read'])
        args = self.api, REPO, BRANCH, A, VERSION
        identity = self.resolve.call_args_list[0].kwargs['identity']
        self.assertIsInstance(identity, c.RepositoryIdentity)
        self.assertEqual(self.resolve.call_args_list, [call(*args, wait=True, identity=identity),
                                                       call(*args, download=False, identity=identity),
                                                       call(*args, download=False, identity=identity)])
        self.assertEqual(self.api.api.call_args_list, [call(QUERY), call('pulls/37')])
        self.gh.assert_called_once()
        self.assertEqual(self.gh.call_args.args[0], ['gh', 'pr', 'create', '--repo', f'github.com/{REPO}',
                         '--draft', '--base', 'main', '--head', BRANCH, '--title', 'Test', '--body-file', '-'])
        body = self.gh.call_args.kwargs['input'].decode('utf-8')
        self.assertEqual(body, self.body)
        self.assertIn(f'Highlight {VERSION}', body)
        self.assertIn(f'HEAD: `{A}`', body)
        self.assertLess(body.index(NOTES), body.index('CHANGELOG.md'))
        self.assertIn(HISTORY, body)
        self.assertEqual(body.count('/artifacts/'), 2)
        for label, kind, number in [('Установщик', 'Setup', 111), ('Portable', 'Portable', 112)]:
            self.assertIn(f'- [{label}](https://github.com/{REPO}/actions/runs/11/artifacts/{number})'
                          f' — ZIP `Highlight-{kind}-{VERSION}-x64-r11-a1.zip`', body)
        self.assertTrue(body.endswith(pr.BADGE))
        self.assertNotIn(pr.PREVIEW, body)

    def test_origin_must_be_unambiguous_github_com(self):
        for url in (f'https://github.com/{REPO}', f'git@github.com:{REPO}.git', f'ssh://git@github.com/{REPO}.git'):
            self.assertEqual(pr.origin_repo(url), REPO)
        for url in ('https://github.com.example/a/b', 'git@github.com:a/b/c', 'https://github.com/a/b?c',
                    'https://github.com@other/a/b', 'https://github.com/a/..', 'other'):
            with self.subTest(url=url), self.assertRaises(ValueError):
                pr.origin_repo(url)

    def test_bad_local_inputs_stop_before_network(self):
        for kwargs in (dict(branch='main'), dict(working_notes=NOTES + '\n- Later')):
            with self.subTest(kwargs=kwargs), self.assertRaises(SystemExit):
                self.invoke(create=True, **kwargs)
        with patch.object(sys, 'argv', ['pr.py', '--title', 'Test', '--c']), redirect_stderr(io.StringIO()), \
                self.assertRaises(SystemExit):
            pr.main()
        self.client.assert_not_called()
        self.resolve.assert_not_called()
        self.gh.assert_not_called()

    def test_failed_wait_or_incomplete_download_never_creates(self):
        for problem in (TimeoutError('waiting for push'), ValueError('expired'), zipfile.BadZipFile('broken ZIP')):
            with self.subTest(problem=problem), self.assertRaisesRegex(ValueError, f'PR not created: {problem}'):
                self.resolve.side_effect = problem
                self.create()
        self.gh.assert_not_called()

    def test_existing_or_unknown_pr_stops_before_create(self):
        for result in ([self.live], None, OSError('offline')):
            with self.subTest(result=result), self.assertRaisesRegex(ValueError, 'PR not created'):
                self.api.api.side_effect = [result]
                self.create()
        self.gh.assert_not_called()

    def test_source_changes_before_or_after_write_are_distinguished(self):
        changes = [ValueError('HEAD changed'), ValueError('expired')]
        changes += [(build, {}) for build in (c.Build(12, 1, 111, 112), c.Build(11, 2, 111, 112),
                                              c.Build(11, 1, 113, 112), c.Build(11, 1, 111, 113))]
        for after, message in [(False, 'PR not created'), (True, 'PR #37 already created; publication not authorized')]:
            for changed in changes:
                self.gh.reset_mock()
                self.api.api.side_effect = [[], self.live]
                self.resolve.side_effect = [(BUILD, {})] * (2 if after else 1) + [changed]
                with self.subTest(after=after, changed=changed), self.assertRaisesRegex(ValueError, message):
                    self.create()
                self.assertEqual(self.gh.call_count, int(after))

    def test_repository_id_persists_through_partial_rechecks_and_returned_pr(self):
        for ids, writes in [([8, 9], 0), ([8, None, 9], 1), ([8, None, None], 1)]:
            values = iter(ids)

            def resolve(*args, identity, **options):
                identity.check(next(values))
                return BUILD, {}

            self.gh.reset_mock()
            self.resolve.side_effect = resolve
            self.api.api.side_effect = [[], self.live]
            with self.subTest(ids=ids), patch.dict(self.live['head']['repo'], id=9), \
                    self.assertRaisesRegex(ValueError, 'repository IDs'):
                self.create()
            self.assertEqual(self.gh.call_count, writes)

    def test_rejects_substituted_pr_or_description_without_editing(self):
        for change in (lambda r: r.update(number=38), lambda r: r.update(state='closed'),
                       lambda r: r['base'].update(ref='other'), lambda r: r['head'].update(sha=B),
                       lambda r: r['head'].update(ref='bugfix/other'),
                       lambda r: r['base']['repo'].update(full_name='other/Highlight'),
                       lambda r: r['head']['repo'].update(full_name='other/Highlight'),
                       lambda r: r.update(body=self.body.replace('artifacts/111', 'artifacts/113')),
                       lambda r: r.update(body=self.body.replace(HISTORY, '')),
                       lambda r: r.update(body=None)):
            live = deepcopy(self.live)
            change(live)
            self.gh.reset_mock()
            self.api.api.reset_mock()
            self.api.api.side_effect = [[], live]
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, 'PR #37 already created'):
                self.create()
            self.gh.assert_called_once()
            self.assertEqual(self.api.api.call_args_list, [call(QUERY), call('pulls/37')])

    def test_lost_response_recovers_only_from_actual_verified_pr(self):
        for response in (subprocess.CompletedProcess([], 1, b''), subprocess.CompletedProcess([], 0, b''),
                         subprocess.TimeoutExpired('gh', 120), BrokenPipeError()):
            self.gh.reset_mock()
            self.gh.side_effect = [response]
            self.api.api.reset_mock()
            self.api.api.side_effect = [[], [dict(number=37)], self.live]
            with self.subTest(response=response):
                self.assertEqual(self.create(), self.live)
            self.gh.assert_called_once()
            self.assertEqual(self.api.api.call_args_list, [call(QUERY), call(QUERY), call('pulls/37')])

    def test_uncertain_result_never_retries_or_accepts_conflicting_url(self):
        for output, rows in [(b'', []), (b'', [self.live, self.live]), (b'', OSError('offline')),
                             (b'https://github.com/other/Highlight/pull/37', [self.live]),
                             (b'https://example.com/example/Highlight/pull/37', [self.live])]:
            self.gh.reset_mock()
            self.gh.return_value = subprocess.CompletedProcess([], 0, output)
            self.api.api.side_effect = [[], rows]
            with self.subTest(output=output, rows=rows), self.assertRaisesRegex(ValueError, 'creation uncertain'):
                self.create()
            self.gh.assert_called_once()

    def test_recovered_number_does_not_bypass_pr_checks(self):
        self.gh.return_value = subprocess.CompletedProcess([], 1, b'')
        self.api.api.side_effect = [[], [dict(number=37)], dict(self.live, body='different')]
        with self.assertRaisesRegex(ValueError, 'PR #37 already created.*description'):
            self.create()
        self.gh.assert_called_once()
