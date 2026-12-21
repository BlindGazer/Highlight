"""Exercise branch builds and owner entry points against one in-memory GitHub."""
import base64
from contextlib import redirect_stderr, redirect_stdout
from copy import deepcopy
import io
import json
from pathlib import Path
import unittest
from unittest.mock import patch
import zipfile

from scripts.release import preview, publish as p

REPO = 'example/Highlight'
BASE = '0' * 40
A, B = 'a' * 40, 'b' * 40
URL = f'https://github.com/{REPO}/releases/tag/mvp'
TREES = {name: str(i) * 40 for i, name in enumerate(preview.INPUTS, 1)}
OWNER = ['--repo', REPO, '--pr', '2']


class Model:
    def __init__(self):
        self.writes = []
        self.reads = []
        self.statuses = {}
        self.history = {}
        self.release = self.tag = None
        self.others = [dict(tag_name='v1.0.0', prerelease=False), dict(tag_name='another', prerelease=True)]
        self.identity = b'HTTP/2 200\r\nX-OAuth-Scopes: public_repo\r\n\r\n{"login":"example"}'
        self.repo = dict(full_name=REPO, archived=False, disabled=False, permissions=dict(push=True), visibility='public')
        self.inputs = {sha: TREES.copy() for sha in (A, B)}

    def event(self, sha, action):
        self.pr = dict(state='open', base=dict(ref='main', sha=BASE),
                       head=dict(repo=dict(full_name=REPO), ref='feature/h1-mvp', sha=sha))
        self.run = dict(id=11 if sha == A else 22, head_sha=sha, run_number=5, run_attempt=1, head_branch='feature/h1-mvp',
                        head_repository=dict(full_name=REPO), event='pull_request', path='.github/workflows/windows-exe.yml',
                        status='in_progress', conclusion=None, pull_requests=[dict(number=2, base=dict(ref='main', sha=BASE))])
        self.runs = [self.run]
        self.notes = f'## Русский\n- Сборка {sha}\n\n## English\n- Build {sha}'
        self.files = {name: (name + sha).encode() for name in p.FILES}
        out = io.BytesIO()
        with zipfile.ZipFile(out, 'w') as archive:
            for name, data in self.files.items():
                archive.writestr(name, data)
            archive.writestr('manifest.json', json.dumps(dict(commit=sha)))
        self.blob = out.getvalue()
        archive_id = self.run['id'] + 100
        self.artifact = dict(id=archive_id, name='candidate-1', expired=False)
        self.env = dict(GITHUB_REPOSITORY=REPO, GITHUB_RUN_ID=str(self.run['id']), GITHUB_RUN_ATTEMPT='1',
                        ARCHIVE_ID=str(archive_id), CHECK='success', TESTS='success', PACKAGE='success',
                        ARCHIVE_URL=f"https://github.com/{REPO}/actions/runs/{self.run['id']}/artifacts/{archive_id}")
        self.payload = dict(number=2, action=action, pull_request=self.pr)
        return ['approve', *OWNER, '--sha', sha, '--run', self.env['GITHUB_RUN_ID'], '--attempt', '1',
                '--archive', str(archive_id), '--inputs', preview.fingerprint(TREES)]

    def qualify(self):
        self.jobs = [dict(name=n, conclusion='success') for n in ('check', 'Highlight / Кандидат PR')]
        for job in self.jobs:
            job.update(run_id=self.run['id'], run_attempt=self.run['run_attempt'])
        self.run.update(status='completed', conclusion='success')
        summary = io.StringIO()
        p.candidate_summary(self.payload, self.env, summary)
        return summary.getvalue()

    def raw(self, path):
        if path != f"actions/artifacts/{self.artifact['id']}/zip":
            raise AssertionError(path)
        return self.blob

    def api(self, path, method='GET', **fields):
        if method != 'GET':
            self.writes.append((method, path, fields))
            if (method, path) == ('POST', 'releases'):
                self.release = dict(id=5, assets=[], html_url=URL, **fields)
                return deepcopy(self.release)
            if (method, path) == ('PATCH', 'releases/5'):
                self.release.update(fields)
                self.tag = self.release['target_commitish']
            elif (method, path) == ('DELETE', 'git/refs/tags/mvp'):
                self.tag = None
            elif (method, path) == ('DELETE', 'releases/5'):
                self.release = None
            elif method == 'POST' and path.startswith('statuses/'):
                sha = path.split('/')[1]
                latest = dict(fields, creator=dict(login='example'))
                self.statuses[sha] = latest
                self.history.setdefault(sha, []).insert(0, latest)
            else:
                raise AssertionError((method, path))
            return
        self.reads.append(path)
        run = f"actions/runs/{self.run['id']}"
        if path == 'pulls/2':
            return deepcopy(self.pr)
        if path == run:
            return deepcopy(self.run)
        if path == f"actions/runs?event=pull_request&head_sha={self.run['head_sha']}&per_page=100":
            return dict(total_count=len(self.runs), workflow_runs=deepcopy(self.runs))
        if path == run + '/attempts/1/jobs?per_page=100':
            return dict(total_count=len(self.jobs), jobs=self.jobs)
        if path == run + '/artifacts?name=candidate-1':
            return dict(artifacts=[self.artifact])
        if path.startswith('git/commits/'):
            return dict(tree=dict(sha=path.split('/')[-1]))
        if path.startswith('git/trees/'):
            return dict(truncated=False, tree=[dict(type='tree', path=k, sha=v) for k,v in self.inputs[path.split('/')[-1]].items()])
        if path == f"contents/docs/current-release.md?ref={self.run['head_sha']}":
            return dict(encoding='base64', content=base64.b64encode(self.notes.encode()))
        if path == 'git/matching-refs/tags/mvp':
            return [dict(ref='refs/tags/mvp', object=dict(type='commit', sha=self.tag))] if self.tag else []
        if path == 'git/ref/tags/mvp':
            return dict(object=dict(type='commit', sha=self.tag))
        if path == 'releases/tags/mvp':
            return deepcopy(self.release)
        if path.startswith('commits/') and '/statuses?per_page=100&page=' in path:
            offset = (int(path.split('page=')[-1]) - 1) * 100
            return deepcopy(self.history.get(path.split('/')[1], [])[offset:offset+100])
        raise AssertionError(path)

    def releases(self):
        return deepcopy(self.others + ([self.release] if self.release else []))

    def upload(self, rid, name, data):
        self.writes.append(('UPLOAD', name, data))
        asset = dict(name=name, state='uploaded', digest='sha256:' + p.digest(data))
        self.release['assets'].append(asset)
        return asset


class PreviewRoute(unittest.TestCase):
    def setUp(self):
        self.api = Model()
        self.enterContext(patch.object(p, 'GitHub', return_value=self.api))
        self.enterContext(patch.dict(p.os.environ, GH_TOKEN='model', GH_HOST='github.com'))
        def identity(command):
            if command == ['gh', 'api', '--hostname', 'github.com', 'repos/' + REPO]:
                return json.dumps(self.api.repo).encode()
            self.assertEqual(command, ['gh', 'api', '--hostname', 'github.com', '--include', 'user'])
            return self.api.identity
        self.enterContext(patch.object(p.subprocess, 'check_output', side_effect=identity))

    def owner(self, argv, reason=None):
        out = io.StringIO()
        with redirect_stdout(out), redirect_stderr(out):
            if reason:
                before = deepcopy((self.api.writes, self.api.release, self.api.tag, self.api.statuses))
                with self.assertRaises(SystemExit):
                    preview.main(argv)
                self.assertIn(reason, out.getvalue())
                self.assertEqual(before, (self.api.writes, self.api.release, self.api.tag, self.api.statuses))
            else:
                preview.main(argv)
        return out.getvalue()

    def publish_a(self):
        args = self.api.event(A, 'opened')
        self.assertIn(self.api.env['ARCHIVE_URL'], self.api.qualify())
        self.assertFalse(self.api.writes)
        self.assertIn(URL, self.owner(args))
        self.assertEqual(self.api.tag, A)
        self.assertEqual(len(self.api.writes), 5)
        self.owner(args)
        self.assertEqual(len(self.api.writes), 5)
        return args

    def test_from_open_to_new_head_then_late_completion(self):
        a = self.publish_a()
        m = self.api
        b = m.event(B, 'synchronize')
        summary = m.qualify()
        for value in ('PR #2', B, 'попытка 1', 'сборка и упаковка: success', m.env['ARCHIVE_URL'], 'вручную'):
            self.assertIn(value, summary)
        self.assertNotIn(URL, summary)
        self.owner(b[1:], 'invalid choice')
        self.owner(a, 'current PR HEAD')
        self.owner(b[:-2], '--inputs')
        self.owner(b[:-4] + b[-2:], '--archive')
        for obj, key, value, reason in [
            (m.repo, 'archived', True, 'permissions'), (m.repo, 'visibility', 'private', 'permissions'),
            (m.repo, 'permissions', dict(push=False), 'permissions'), (m.repo, 'full_name', 'other/fork', 'permissions'),
            (m.run, 'run_attempt', 2, 'attempt'), (m.artifact, 'id', 999, 'identity'),
            (m.artifact, 'name', 'candidate-2', 'identity'), (m.artifact, 'expired', True, 'Missing unique'),
            (m.jobs[-1], 'conclusion', 'skipped', 'successful job'), (m.jobs[-1], 'conclusion', 'failure', 'successful job'),
            (m.jobs[0], 'run_id', 11, 'successful job'), (m.jobs[-1], 'run_attempt', 2, 'successful job'),
            (m.jobs[0], 'conclusion', 'skipped', 'successful job'),
            (m.run, 'head_repository', dict(full_name='fork/other'), 'producer'),
            (m.pr['head'], 'repo', dict(full_name='fork/other'), 'internal'),
            (m.run, 'pull_requests', [dict(number=3)], 'producer'), (m.run, 'conclusion', 'failure', 'producer'),
            (m.inputs[B], '.github', 'other', 'Unreviewed'), (m.inputs[B], 'tests', '2', 'Unreviewed'),
            (m.release, 'body', 'Highlight preview for PR #20', 'ownership')]:
            with self.subTest(key=key, value=value), patch.dict(obj, {key:value}):
                self.owner(b, reason)
        for key, value, reason in [('identity', m.identity.replace(b'public_repo', b'read:user'), 'permissions'),
                                   ('identity', m.identity.replace(b'example', b'other'), 'owner'),
                                   ('tag', 'c' * 40, 'ownership')]:
            with self.subTest(key=key), patch.object(m, key, value):
                self.owner(b, reason)
        self.assertNotIn(B, m.statuses)
        self.assertEqual(m.tag, A)
        m.identity = m.identity.replace(b'\r\n', b'\n').replace(b'public_repo', b'repo, read:user')
        self.owner(b)
        self.owner(a, 'current PR HEAD')
        self.assertEqual(m.tag, B)
        self.assertIn(m.notes, m.release['body'])
        self.assertTrue(m.release['prerelease'])
        self.assertEqual(m.release['make_latest'], 'false')
        self.assertEqual({n:data for op,n,data in m.writes[5:] if op == 'UPLOAD'},
                         {name.split('/')[-1]: data for name,data in m.files.items()})
        self.assertEqual(m.statuses[B]['target_url'], URL)
        self.assertEqual(m.statuses[B]['context'], 'Highlight / Предрелиз')
        self.assertEqual(m.writes[-1][:2], ('POST', 'statuses/' + B))
        m.event(A, 'synchronize')
        self.assert_withdrawn(A)
        self.assertEqual(m.tag, B)

    def assert_withdrawn(self, sha):
        latest = self.api.statuses[sha]
        self.assertEqual(latest['context'], preview.CONTEXT)
        self.assertEqual(latest['state'], 'pending')
        self.assertFalse(latest.get('target_url'))
        self.assertEqual(self.api.history[sha][1]['state'], 'success')

    def test_rerun_appears_only_in_last_history_before_replacement(self):
        self.publish_a()
        m = self.api
        b = m.event(B, 'synchronize')
        m.qualify()
        for read, change in [(2, dict(run_attempt=2, status='queued', conclusion=None)),
                             (3, dict(run_attempt=2)), (3, dict(status='in_progress')), (3, dict(conclusion='failure'))]:
            m.reads.clear()
            def rerun(path, *args, **kwargs):
                result = Model.api(m, path, *args, **kwargs)
                if path.startswith('actions/runs?') and m.reads.count(path) == read:
                    result['workflow_runs'][0].update(change)
                return result
            with self.subTest(change=change), patch.object(m, 'api', side_effect=rerun):
                self.owner(b, 'Attempt changed in run history')
            self.assertEqual(m.tag, A)
            self.assertEqual(m.statuses[A]['target_url'], URL)

    def test_foreign_status_blocks_replacement_and_cleanup(self):
        self.publish_a()
        m = self.api
        b = m.event(B, 'synchronize')
        m.qualify()
        for change in (dict(creator=dict(login='other')), dict(description='PR #20 · 11/1 · 111'),
                       dict(target_url=URL+'-other')):
            with self.subTest(change=change), patch.dict(m.statuses[A], change):
                self.owner(b, 'status ownership')
                with patch.dict(m.pr, state='closed'):
                    self.owner(['cleanup', *OWNER], 'status ownership')
        m.history[B] = [dict(m.statuses[A], creator=dict(login='other'))]
        self.owner(b, 'status ownership')

    def test_cleanup_resumes_after_withdrawal_without_repeating_status(self):
        self.publish_a()
        m = self.api
        m.pr['state'] = 'closed'
        m.history[A][:0] = [dict(context='other')] * 100
        def interrupted(path, method='GET', **kwargs):
            if method == 'DELETE':
                raise ValueError('interrupted before delete')
            return Model.api(m, path, method, **kwargs)
        with patch.object(m, 'api', side_effect=interrupted), redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            preview.main(['cleanup', *OWNER])
        self.assertEqual(m.tag, A)
        self.assertEqual(m.statuses[A]['state'], 'pending')
        self.assertFalse(m.statuses[A].get('target_url'))
        self.assertEqual(m.writes[-1][:2], ('POST', 'statuses/' + A))
        count = len(m.writes)
        self.owner(['cleanup', *OWNER])
        self.assertEqual([op for op, _, _ in m.writes[count:]], ['DELETE', 'DELETE'])

    def test_new_run_invalidates_approval_but_main_advancing_does_not(self):
        self.publish_a()
        m = self.api
        b = m.event(B, 'synchronize')
        m.qualify()
        m.runs.append(dict(m.run, id=23, run_number=6, conclusion=None, status='queued'))
        self.owner(b, 'Newer run')
        m.runs.pop()
        m.pr['base']['sha'] = 'd' * 40
        self.owner(b)
        self.assertEqual(m.tag, B)

    def test_no_direct_link_until_both_assets_and_tag_are_confirmed(self):
        m = self.api
        a = m.event(A, 'opened')
        m.qualify()
        def incomplete(path, *args, **kwargs):
            result = Model.api(m, path, *args, **kwargs)
            if path == 'releases/tags/mvp':
                result['assets'].pop()
            return result
        with patch.object(m, 'api', side_effect=incomplete), redirect_stderr(io.StringIO()) as error, self.assertRaises(SystemExit):
            preview.main(a)
        self.assertIn('not confirmed', error.getvalue())
        self.assertFalse(m.statuses)
        self.assertEqual(len(m.writes), 4)
        self.owner(a)
        self.assertEqual(len(m.writes), 5)
        self.assertEqual(m.statuses[A]['target_url'], URL)

    def test_reopen_while_reading_tag_prevents_cleanup(self):
        self.publish_a()
        m = self.api
        m.pr['state'] = 'closed'
        def reopen(path, *args, **kwargs):
            if path == 'git/matching-refs/tags/mvp':
                m.pr['state'] = 'open'
            return Model.api(m, path, *args, **kwargs)
        with patch.object(m, 'api', side_effect=reopen):
            self.owner(['cleanup', *OWNER], 'state changed')

    def test_cleanup_rechecks_pr_and_preserves_foreign_objects(self):
        m = self.api
        cleanup = ['cleanup', *OWNER]
        a = self.publish_a()
        for state, merged, base in [('closed', False, 'main'), ('closed', True, 'main'), ('open', False, 'other')]:
            with self.subTest(state=state, merged=merged, base=base):
                m.pr.update(state=state, merged=merged)
                m.pr['base']['ref'] = base
                m.reads.clear()
                self.owner(cleanup)
                self.assertEqual([w[:2] for w in m.writes[-2:]], [('DELETE','git/refs/tags/mvp'), ('DELETE','releases/5')])
                count = len(m.writes)
                self.owner(cleanup)
                self.assertEqual(len(m.writes), count)
                self.assertGreaterEqual(m.reads.count('pulls/2'), 3)
                self.assertFalse(any(r.startswith('actions/') for r in m.reads))
                self.owner(a, 'current PR HEAD')
                self.assertIsNone(m.tag)
                self.assertIsNone(m.release)
                a = m.event(A, 'reopened')
                self.assert_withdrawn(A)
                self.assertIn('PR #2', m.qualify())
                self.owner(a)
                self.assertEqual(m.statuses[A]['state'], 'success')
                self.assertEqual(m.statuses[A]['target_url'], URL)
                self.owner(cleanup, 'Active PR')
                self.assertEqual(m.tag, A)

    def test_incomplete_build_or_missing_archive_cannot_qualify(self):
        m = self.api
        m.event(A, 'reopened')
        for key, value in [('CHECK', 'failure'), ('TESTS', 'failure'), ('PACKAGE', 'skipped'),
                           ('ARCHIVE_ID', ''), ('ARCHIVE_URL', '')]:
            with self.subTest(key=key), patch.dict(m.env, {key: value}):
                output = io.StringIO()
                with self.assertRaisesRegex(ValueError, 'Incomplete'):
                    p.candidate_summary(m.payload, m.env, output)
                self.assertIn('повторите весь запуск', output.getvalue())
                self.assertNotIn(URL, output.getvalue())
        self.assertFalse(m.writes)

    def test_workflow_entry_points(self):
        root = Path(__file__).resolve().parents[2] / '.github/workflows'
        build = (root/'windows-exe.yml').read_text(encoding='utf-8')
        publisher = (root/'publish.yml').read_text(encoding='utf-8')
        self.assertNotIn(': write', build)
        self.assertEqual(build.count('cargo +stable test'), 1)
        for text in ('types: [opened, reopened, synchronize, edited]', 'needs: check',
                      'name: ' + preview.CANDIDATE, 'publish.py candidate', 'steps.archive.outputs.artifact-url',
                      'ref: ${{ github.event.pull_request.head.sha || github.sha }}',
                      'github.event.pull_request.head.repo.full_name == github.repository',
                      'packaging/build.ps1 -FromBuild', 'publish.py manifest'):
            self.assertIn(text, build)
        for removed in ('installer.yml', 'installer_run_id', 'qualification', 'Get-FileHash', 'artifact-digest',
                        'TESTED_DIGEST', 'Missing embedded license', 'proposed merge'):
            self.assertNotIn(removed, build + publisher)
        self.assertIn("github.event.workflow_run.head_branch == 'main'", publisher)
        self.assertNotIn('pull_request', publisher)
