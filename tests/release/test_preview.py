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

from scripts.release import bind, candidate as c, pr, preview, publish as p

REPO = 'example/Highlight'
BASE = '0' * 40
A, B = 'a' * 40, 'b' * 40
URL = f'https://github.com/{REPO}/releases/tag/mvp'
TREES = {name: str(i) * 40 for i, name in enumerate(preview.INPUTS, 1)}
OWNER = ['--repo', REPO, '--pr', '2']
VERSION = '0.1.0-alpha.7'
BRANCH = 'feature/h1-mvp'
HISTORY = '# Changes\n\n- Earlier release'


def archive(name, data, extra=None):
    out = io.BytesIO()
    with zipfile.ZipFile(out, 'w') as z:
        z.writestr(name, data)
        if extra:
            z.writestr(extra, b'extra')
    return out.getvalue()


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

    def event(self, sha, action, *, create=False):
        previous = getattr(self, 'pr', {}).get('body', '')
        self.pr = dict(number=2, state='open', base=dict(ref='main', sha=BASE, repo=dict(full_name=REPO)),
                       head=dict(repo=dict(full_name=REPO), ref=BRANCH, sha=sha), body=previous)
        self.run = dict(id=11 if sha == A else 22, head_sha=sha, run_number=5, run_attempt=1, head_branch='feature/h1-mvp',
                        repository=dict(full_name=REPO), head_repository=dict(full_name=REPO),
                        event='pull_request', path='.github/workflows/windows-exe.yml',
                        status='in_progress', conclusion=None, pull_requests=[dict(number=2, base=dict(ref='main', sha=BASE))])
        self.push = dict(deepcopy(self.run), id=self.run['id'] + 60, event='push', pull_requests=[],
                         status='completed', conclusion='success')
        self.pushes = [self.push]
        self.runs = [self.run]
        self.notes = f'## Русский\n- Сборка {sha}\n\n## English\n- Build {sha}'
        self.payload = dict(number=2, action=action, pull_request=self.pr)
        self.artifacts = []
        self.manifest_ids = set()
        self.blobs = {}
        return self.build(1, create=create)

    def build(self, attempt, *, create=False):
        self.run.update(run_attempt=attempt, status='in_progress', conclusion=None)
        self.push['run_attempt'] = attempt
        if attempt > 1:
            self.payload['action'] = 'reopened'
        run, sha = self.push['id'], self.push['head_sha']
        self.env = dict(GITHUB_REPOSITORY=REPO, GITHUB_RUN_ID=str(self.run['id']), GITHUB_RUN_ATTEMPT=str(attempt))
        self.push_jobs = [dict(id=41, name='check', status='completed', conclusion='success',
                               run_id=run, run_attempt=attempt, head_sha=sha)]
        output = io.StringIO()
        self.files = {}

        def copy(source, dest):
            self.files[dest.name] = (source.name + sha).encode()

        with patch.object(p, 'git', return_value=sha.encode()), patch.object(p, 'cargo_version', return_value=VERSION), \
                patch.object(p.shutil, 'copyfile', side_effect=copy):
            p.prepare_pr(dict(self.env, GITHUB_RUN_ID=str(run), HEAD_SHA=sha), output)
        prepared = dict(line.split('=', 1) for line in output.getvalue().splitlines())
        self.ids = {}
        args = ['approve', *OWNER, '--branch', BRANCH, '--sha', sha, '--run', str(self.run['id']),
                '--attempt', str(attempt), '--build-run', str(run), '--build-attempt', str(attempt)]

        def upload(kind, name, member, data, producer):
            artifact_id = self.run['id'] + 100 + len(self.artifacts)
            self.artifacts.append(dict(id=artifact_id, name=name, expired=False,
                                       expires_at='2099-01-01T00:00:00Z',
                                       workflow_run=dict(id=producer, head_sha=sha, head_branch=BRANCH)))
            self.blobs[artifact_id] = archive(member, data)
            self.ids[kind] = artifact_id
            if kind == 'manifest':
                self.manifest_ids.add(artifact_id)
            args.extend(['--' + kind, str(artifact_id)])

        for kind in ('installer', 'portable'):
            member = Path(prepared[kind + '_path']).name
            upload(kind, prepared[kind + '_name'], member, self.files[member], run)
        if create:
            self.open_pr(sha)
        elif self.payload['action'] == 'opened':
            links = c.Build(run, attempt, **self.ids).links(REPO, VERSION)
            self.pr['body'] = pr.description(sha, VERSION, self.notes, HISTORY, links)
        self.payload['pull_request'] = deepcopy(self.pr)
        self.record = bind.binding(self, self.payload, self.env, VERSION)
        name = p.pr_names(VERSION, self.run['id'], attempt)['manifest']
        upload('manifest', name, 'manifest.json', bind.encode(self.record), self.run['id'])
        return [*args, '--inputs', preview.fingerprint(TREES)]

    def open_pr(self, sha):
        self.push.update(status='in_progress', conclusion=None)

        def complete(_):
            assert not self.created and len(self.artifacts) == 2
            self.push.update(status='completed', conclusion='success')

        def create(command, **kwargs):
            assert command[:3] == ['gh', 'pr', 'create'] and self.push['conclusion'] == 'success'
            assert len(self.artifacts) == 2 and not self.created
            self.pr['body'] = kwargs['input'].decode()
            self.created.append(deepcopy(self.pr))
            return p.subprocess.CompletedProcess(command, 0, stdout=f'https://github.com/{REPO}/pull/2\n'.encode())

        self.created = []
        with patch.object(c.time, 'sleep', side_effect=complete), patch.object(pr.subprocess, 'run', side_effect=create):
            pr.create(self, REPO, BRANCH, sha, VERSION, self.notes, HISTORY, 'Example')

    def qualify(self):
        self.jobs = [dict(id=42, name=preview.CANDIDATE, status='completed', conclusion='success',
                          run_id=self.run['id'], run_attempt=self.run['run_attempt'])]
        report = bind.confirm(self, self.payload, self.env, VERSION, self.record, self.ids['manifest'])
        self.run.update(status='completed', conclusion='success')
        return report

    def raw(self, path):
        if not path.startswith('actions/artifacts/') or not path.endswith('/zip'):
            raise AssertionError(path)
        return self.blobs[int(path.split('/')[2])]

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
        push = f"actions/runs/{self.push['id']}"
        if path == 'pulls?state=open&head=example%3Afeature%2Fh1-mvp&base=main':
            return deepcopy(self.created)
        if path == 'git/ref/heads/' + BRANCH:
            return dict(ref='refs/heads/' + BRANCH, object=dict(type='commit', sha=self.pr['head']['sha']))
        if path == push:
            return deepcopy(self.push)
        if path == f"actions/runs?event=push&head_sha={self.run['head_sha']}&per_page=100":
            return dict(total_count=len(self.pushes), workflow_runs=deepcopy(self.pushes))
        if path == push + f"/attempts/{self.push['run_attempt']}/jobs?per_page=100":
            return dict(total_count=len(self.push_jobs), jobs=deepcopy(self.push_jobs))
        if path == 'pulls/2':
            return deepcopy(self.pr)
        if path == run:
            return deepcopy(self.run)
        history = f"actions/runs?event=pull_request&head_sha={self.run['head_sha']}&per_page=100"
        if path == history or path.startswith(history + '&page='):
            offset = 0 if path == history else (int(path.split('&page=')[1]) - 1) * 100
            return dict(total_count=len(self.runs), workflow_runs=deepcopy(self.runs[offset:offset + 100]))
        if path == run + f"/attempts/{self.run['run_attempt']}/jobs?per_page=100":
            return dict(total_count=len(self.jobs), jobs=self.jobs)
        if path in (run + '/artifacts?per_page=100', push + '/artifacts?per_page=100'):
            rows = [r for r in self.artifacts if (r['id'] in self.manifest_ids) == path.startswith(run + '/')]
            return dict(total_count=len(rows), artifacts=deepcopy(rows))
        if path.startswith('git/commits/'):
            return dict(tree=dict(sha=path.split('/')[-1]))
        if path.startswith('git/trees/'):
            return dict(truncated=False, tree=[dict(type='tree', path=k, sha=v) for k,v in self.inputs[path.split('/')[-1]].items()])
        if path == f"contents/docs/current-release.md?ref={self.run['head_sha']}":
            return dict(encoding='base64', content=base64.b64encode(self.notes.encode()))
        if path == f"contents/Cargo.toml?ref={self.run['head_sha']}":
            return dict(encoding='base64', content=base64.b64encode(f'[package]\nversion="{VERSION}"'.encode()))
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
        self.assertIn(p.artifact_url(REPO, 71, self.api.ids['installer']), self.api.qualify())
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
        for value in ('PR #2', B, 'попытка 1', 'сборка и упаковка: success', 'вручную'):
            self.assertIn(value, summary)
        self.assertNotIn(URL, summary)
        self.owner(b[1:], 'invalid choice')
        self.owner(a, 'current PR HEAD')
        self.owner(b[:-2], '--inputs')
        self.owner(b[:-4] + b[-2:], '--manifest')
        for obj, key, value, reason in [
            (m.repo, 'archived', True, 'permissions'), (m.repo, 'visibility', 'private', 'permissions'),
            (m.repo, 'permissions', dict(push=False), 'permissions'), (m.repo, 'full_name', 'other/fork', 'permissions'),
            (m.run, 'run_attempt', 2, 'attempt'), (m.artifacts[0], 'id', 999, 'identity'),
            (m.artifacts[1], 'name', 'candidate-2', 'Missing unique'), (m.artifacts[2], 'expired', True, 'Expired'),
            (m.jobs[-1], 'conclusion', 'skipped', 'successful job'), (m.jobs[-1], 'conclusion', 'failure', 'successful job'),
            (m.jobs[0], 'run_id', 11, 'successful job'), (m.jobs[-1], 'run_attempt', 2, 'successful job'),
            (m.push_jobs[0], 'conclusion', 'skipped', 'successful push job'),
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
        self.assertEqual({n:data for op,n,data in m.writes[5:] if op == 'UPLOAD'}, m.files)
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
                if path.startswith('actions/runs?event=pull_request') and m.reads.count(path) == read:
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

    def test_binding_cannot_report_success_after_reopening_on_the_same_head(self):
        m = self.api
        args = m.event(A, 'opened', create=True)
        newer = dict(m.run, id=12, run_number=6)
        m.runs.insert(0, newer)
        for status, conclusion in [('queued', None), ('completed', 'failure')]:
            with self.subTest(status=status), patch.dict(newer, status=status, conclusion=conclusion):
                with self.assertRaisesRegex(ValueError, 'Newer run'):
                    m.qualify()
                self.assertEqual(m.run['status'], 'in_progress')
        with patch.object(m, 'runs', [dict(m.run, run_attempt=2)]), self.assertRaisesRegex(ValueError, 'history'):
            m.qualify()
        self.assertFalse(m.writes)
        newer['display_title'] = 'Highlight / Text only PR #2'
        self.assertIn('/11/artifacts/113', m.qualify())
        self.owner(args)
        self.assertEqual(len(m.writes), 5)

    def test_manifest_and_run_history_must_match_repository_for_binding_and_approval(self):
        m = self.api
        args = m.event(A, 'opened', create=True)
        for run in (m.run, m.push):
            run['repository']['id'] = run['head_repository']['id'] = 8
        for artifact in m.artifacts:
            artifact['workflow_run'].update(repository_id=8, head_repository_id=8)

        def conflicts(check):
            with patch.dict(m.artifacts[2]['workflow_run'], repository_id=9, head_repository_id=9):
                check('Artifact identity changed: manifest')
            for change, reason in [(dict(full_name='other/repo', id=8), 'history'),
                                   (dict(full_name=REPO, id=9), 'repository IDs')]:
                with patch.object(m, 'runs', [dict(m.run, repository=change)]):
                    check(reason)
            with patch.dict(m.push, repository=dict(full_name=REPO, id=9),
                            head_repository=dict(full_name=REPO, id=9)):
                check('repository IDs')
            self.assertFalse(m.writes)

        def report(reason):
            with self.assertRaisesRegex(ValueError, reason):
                m.qualify()

        conflicts(report)
        m.qualify()
        conflicts(lambda reason: self.owner(args, reason))
        self.owner(args)
        self.assertEqual(len(m.writes), 5)

    def test_partial_provenance_pins_the_first_known_id_across_all_three_artifacts(self):
        m = self.api
        for ids in [(8, 9, 8), (8, 8, 9), (None, 8, 9), (8, None, 9), (8, 8, 8), (None, None, None)]:
            with self.subTest(ids=ids):
                args = m.event(A, 'opened')
                original = deepcopy(m.artifacts)
                for row, value in zip(m.artifacts, ids):
                    if value is not None:
                        row['workflow_run'].update(repository_id=value, head_repository_id=value)
                manifest = m.artifacts.pop()
                if ids[0:2] == (8, 9):
                    with self.assertRaisesRegex(ValueError, 'PR not created: .*repository IDs'):
                        m.open_pr(A)
                    self.assertFalse(m.created)
                else:
                    m.open_pr(A)
                    self.assertEqual(len(m.created), 1)
                m.artifacts.append(manifest)
                if 9 in ids:
                    with self.assertRaisesRegex(ValueError, 'repository IDs'):
                        m.qualify()
                    # A contradiction that appears only after successful binding still blocks publication.
                    with patch.object(m, 'artifacts', original):
                        m.qualify()
                    self.owner(args, 'repository IDs')
                    self.assertFalse(m.writes)
                else:
                    m.qualify()
                    self.owner(args)
                    self.assertEqual(m.tag, A)

    def test_manifest_id_checked_against_partial_pr_push_and_owner_metadata(self):
        m = self.api
        args = m.event(A, 'opened', create=True)
        source = m.artifacts[2]['workflow_run']
        for record in (m.pr['head']['repo'], m.payload['pull_request']['base']['repo'],
                       m.push['repository'], m.push['head_repository']):
            with patch.dict(record, id=8), patch.dict(source, repository_id=9), \
                    self.assertRaisesRegex(ValueError, 'repository IDs'):
                m.qualify()
        m.qualify()
        for record in (m.pr['head']['repo'], m.pr['base']['repo'], m.repo, m.push['repository']):
            with patch.dict(record, id=8), patch.dict(source, head_repository_id=9):
                self.owner(args, 'repository IDs')
        self.assertFalse(m.writes)

    def test_recheck_keeps_repository_id_when_the_original_field_disappears(self):
        m = self.api
        args = m.event(A, 'opened')
        m.artifacts[2]['workflow_run']['repository_id'] = 8
        m.qualify()

        def changed(path, *args, **kwargs):
            if path == 'git/matching-refs/tags/mvp':
                del m.artifacts[2]['workflow_run']['repository_id']
                m.artifacts[0]['workflow_run']['head_repository_id'] = 9
            return Model.api(m, path, *args, **kwargs)

        with patch.object(m, 'api', side_effect=changed):
            self.owner(args, 'repository IDs')
        self.assertFalse(m.writes)

    def test_text_edit_does_not_replace_a_build_but_retarget_and_failed_runs_do(self):
        m = self.api
        args = m.event(A, 'opened')
        m.qualify()
        edit = dict(m.run, id=12, run_number=6, display_title='Highlight / Text only PR #2')
        m.runs.append(edit)
        for state, result in [('queued', None), ('in_progress', None), ('completed', 'skipped'), ('completed', 'success')]:
            with self.subTest(state=state, result=result), patch.dict(edit, status=state, conclusion=result):
                self.owner(args)
                self.assertEqual(len(m.writes), 5)
        for change in [dict(display_title='Highlight / pull_request 2/merge'),
                       dict(conclusion='skipped', display_title=''), dict(conclusion='failure'),
                       dict(display_title='Highlight / Text only PR #20'), dict(pull_requests=[]),
                       dict(pull_requests=[dict(number=2, base=dict(ref='other'))])]:
            with self.subTest(change=change), patch.dict(edit, change):
                self.owner(args, 'Newer run')
        with patch.dict(m.run, display_title=edit['display_title']):
            self.owner(args, 'producer')

    def test_text_edits_cannot_hide_build_or_newer_attempt_on_page_two(self):
        m = self.api
        args = m.event(A, 'opened')
        m.qualify()
        edits = [dict(m.run, id=n, run_number=n, display_title='Highlight / Text only PR #2')
                 for n in range(120, 20, -1)]
        m.runs = [*edits, m.run]
        self.owner(args)
        m.runs.insert(100, dict(m.run, id=12, run_number=6))
        self.owner(args, 'Newer run')
        m.runs[100] = edits[-1]
        self.owner(args, 'Incomplete')

    def test_actual_pr_zip_names_members_and_pre_release_assets(self):
        m = self.api
        args = m.event(A, 'opened')
        summary = m.qualify()
        self.assertEqual(len(m.artifacts), 3)
        block = m.pr['body']
        for row, label, variant, source in zip(m.artifacts, ('Установщик', 'Portable', 'Манифест'),
                                                ('Setup', 'Portable', 'Manifest'),
                                                ('Highlight-Setup-x64.exe', 'highlight.exe', None)):
            stem = f'Highlight-{variant}-0.1.0-alpha.7-x64'
            run = 71 if source else 11
            self.assertEqual(row['name'], stem + f'-r{run}-a1')
            link = f"https://github.com/{REPO}/actions/runs/{run}/artifacts/{row['id']}"
            self.assertIn(f"[{label} · {row['name']}.zip]({link}) · ID {row['id']}", summary)
            if source:
                self.assertIn(f'[{label}]({link})', block)
                self.assertIn(row['name'] + '.zip', block)
            else:
                self.assertNotIn(link, block)
            with zipfile.ZipFile(io.BytesIO(m.blobs[row['id']])) as z:
                if source:
                    self.assertEqual(z.namelist(), [stem + '.exe'])
                    self.assertEqual(z.read(stem + '.exe'), (source + A).encode())
                else:
                    self.assertEqual(z.namelist(), ['manifest.json'])
                    self.assertEqual(json.loads(z.read('manifest.json')), dict(
                        repo=REPO, pr=2, branch=BRANCH, base='main', commit=A, version=VERSION,
                        build_run=71, build_attempt=1, run=11, attempt=1,
                        files=dict(installer=dict(id=111, name='Highlight-Setup-0.1.0-alpha.7-x64.exe',
                                                  archive='Highlight-Setup-0.1.0-alpha.7-x64-r71-a1.zip'),
                                   portable=dict(id=112, name='Highlight-Portable-0.1.0-alpha.7-x64.exe',
                                                 archive='Highlight-Portable-0.1.0-alpha.7-x64-r71-a1.zip'))))
        self.owner(args)
        self.assertEqual({a['name'] for a in m.release['assets']}, set(m.files))
        self.assertIn('Installer: 111 · Portable: 112 · Manifest: 113', m.release['body'])
        self.assertEqual(m.statuses[A]['description'], 'PR #2 · 11/1 · 111/112/113')

    def test_downloads_require_the_real_members_even_when_all_ids_match(self):
        m = self.api
        args = m.event(A, 'opened')
        m.qualify()
        for kind in ('portable', 'installer', 'manifest'):
            with self.subTest(kind=kind), patch.dict(m.blobs, {m.ids[kind]: archive('readme.txt', b'no EXE')}):
                self.owner(args, 'ZIP')
                if kind != 'manifest':
                    with self.assertRaisesRegex(ValueError, 'ZIP'):
                        bind.binding(m, m.payload, m.env, VERSION)
        self.assertFalse(m.writes)

    def test_repeated_attempt_same_sha_version_and_exes_never_mixes_ids(self):
        m = self.api
        original = m.event(A, 'opened')
        m.qualify()
        prior = m.ids
        args = m.build(2)
        summary = m.qualify()
        self.assertEqual(len({r['name'] for r in m.artifacts}), 6)
        self.assertIn('-r11-a2.zip', summary)
        self.assertNotIn('-r11-a1.zip', summary)
        self.owner(original, 'attempt')
        for kind in p.PR_KINDS:
            changed = args.copy()
            index = args.index('--' + kind)
            changed[index+1] = str(prior[kind])
            with self.subTest(kind=kind):
                self.owner(changed, 'Manifest' if kind != 'manifest' else 'Missing unique')
                self.owner(args[:index] + args[index+2:], '--' + kind)
        with patch.dict(m.blobs, {m.ids['manifest']: m.blobs[prior['manifest']]}):
            self.owner(args, 'Manifest')
        wrong = deepcopy(m.record)
        wrong['files']['portable']['id'] = prior['portable']
        with patch.dict(m.blobs, {m.ids['manifest']: archive('manifest.json', json.dumps(wrong))}):
            self.owner(args, 'Manifest')
        self.assertFalse(m.writes)
        self.owner(args)
        self.owner(original, 'attempt')
        self.assertEqual(m.statuses[A]['description'], 'PR #2 · 11/2 · 114/115/116')

    def test_missing_expired_foreign_or_corrupt_member_denies_all_writes(self):
        m = self.api
        args = m.event(B, 'synchronize')
        m.qualify()
        for row in m.artifacts:
            with self.subTest(name=row['name']):
                with patch.dict(row, expired=True):
                    self.owner(args, 'Expired')
                with patch.object(m, 'artifacts', [r for r in m.artifacts if r != row]):
                    self.owner(args, 'Missing unique')
                with patch.object(m, 'artifacts', m.artifacts + [row]):
                    self.owner(args, 'Incomplete')
                for change in [dict(id=11), dict(head_sha=A)]:
                    with patch.dict(row['workflow_run'], change):
                        self.owner(args, 'identity')
                for blob in (archive('bad.exe', b'wrong'), b'corrupt'):
                    with patch.dict(m.blobs, {row['id']: blob}):
                        self.owner(args, 'ZIP' if blob != b'corrupt' else 'zip')
        name = p.pr_exes(VERSION)['installer']
        for blob in (archive(name, b'bad', 'manifest.json'), archive(name, b''), m.blobs[m.ids['portable']]):
            with patch.dict(m.blobs, {m.ids['installer']: blob}):
                self.owner(args, 'ZIP')
        for change in [dict(commit=A), dict(repo='another/repo'), dict(pr=3), dict(version='1.0.0'), dict(run=11),
                       dict(branch='feature/other'), dict(base='dev'), dict(build_run=11), dict(build_attempt=2), dict(attempt=2)]:
            modified = archive('manifest.json', json.dumps(dict(m.record, **change)))
            with patch.dict(m.blobs, {m.ids['manifest']: modified}):
                self.owner(args, 'Manifest')

    def test_disappearing_download_at_last_guard_preserves_old_release(self):
        self.publish_a()
        m = self.api
        args = m.event(B, 'synchronize')
        m.qualify()
        def expire(path, *params, **fields):
            if path == 'git/matching-refs/tags/mvp':
                m.artifacts[0]['expired'] = True
            return Model.api(m, path, *params, **fields)
        with patch.object(m, 'api', side_effect=expire):
            self.owner(args, 'Expired')
        self.assertEqual(m.tag, A)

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

    def test_push_create_bind_publish_and_new_commit_without_rewriting(self):
        m = self.api
        with patch.object(p, 'prepare_pr', wraps=p.prepare_pr) as package:
            args = m.event(A, 'opened', create=True)
            self.assertEqual(len(m.created), 1)
            body = m.created[0]['body']
            for part in (HISTORY, m.notes, A, VERSION, '/71/artifacts/111', '/71/artifacts/112'):
                self.assertIn(part, body)
            self.assertNotIn('/11/artifacts/113', body)
            self.owner(args, 'producer')
            self.assertIn('/11/artifacts/113', m.qualify())
            self.owner(args)
            self.assertEqual(package.call_count, 1)
            self.assertEqual(m.pr['body'], body)
            next_args = m.event(B, 'synchronize')
            self.assertIn('/82/artifacts/', m.qualify())
            self.assertEqual(m.pr['body'], body)
            self.assertEqual(package.call_count, 2)
            self.owner(next_args)
            self.assertEqual(m.tag, B)
            self.assertEqual(len(m.created), 1)

    def test_changed_binding_or_push_after_creation_cannot_qualify(self):
        m = self.api
        args = m.event(A, 'opened')
        for obj, change in [(m.pr, dict(number=907)), (m.pr['base'], dict(ref='dev')),
                            (m.pr, dict(body=m.pr['body'].replace('/111', '/911'))),
                            (m.artifacts[0], dict(id=555)), (m.pr['head'], dict(sha=B)),
                            (m.push, dict(run_attempt=2)), (m.push, dict(event='workflow_dispatch'))]:
            with self.subTest(change=change), patch.dict(obj, change), self.assertRaises(ValueError):
                m.qualify()
        self.owner(args, 'producer')
        m.qualify()
        for flag, value in [('--branch', 'feature/other'), ('--build-run','72'), ('--build-attempt','2')]:
            other = args.copy()
            other[other.index(flag)+1] = value
            self.owner(other, 'branch' if flag == '--branch' else 'Manifest')
        for change, reason in [(dict(status='queued', conclusion=None), 'in progress'),
                               (dict(event='workflow_dispatch'), 'No matching'), (dict(head_branch='bugfix/other'), 'No matching')]:
            with patch.dict(m.push, change):
                self.owner(args, reason)
        with patch.dict(m.run, event='push'):
            self.owner(args, 'producer')
        self.assertFalse(m.writes)

    def test_workflow_prepares_only_manifest_and_confirms_after_upload(self):
        m = self.api
        m.event(A, 'opened')
        env = dict(m.env, GITHUB_EVENT_PATH='payload', GITHUB_OUTPUT='outputs',
                   GITHUB_STEP_SUMMARY='summary', MANIFEST_ID='113')
        files = {'payload': json.dumps(m.payload).encode()}
        outputs = {}

        class Output(io.StringIO):
            def __exit__(stream, *_):
                outputs[stream.name] = stream.getvalue()
                stream.close()

        def output(path, mode, encoding):
            self.assertEqual((mode, encoding), ('a', 'utf-8'))
            stream = Output()
            stream.name = path
            return stream

        with patch.object(Path, 'read_bytes', lambda path: files[path.name]), \
                patch.object(Path, 'write_bytes', lambda path, data: files.update({path.name: data})), \
                patch.object(Path, 'mkdir'), patch.object(bind, 'open', output, create=True), \
                patch.object(p, 'git', return_value=A.encode()), patch.object(p, 'cargo_version', return_value=VERSION):
            bind.main('prepare', env)
            self.assertEqual(set(files), {'payload', 'manifest.json'})
            self.assertEqual(outputs, {'outputs': 'manifest_name=' + m.artifacts[2]['name'] + '\n'})
            self.assertEqual(json.loads(files['manifest.json']), m.record)
            m.blobs[113] = archive('manifest.json', files['manifest.json'])
            with patch.dict(m.pr, state='closed'), self.assertRaisesRegex(ValueError, 'PR changed'):
                bind.main('confirm', env)
            with patch.dict(m.artifacts[1], expired=True), self.assertRaisesRegex(ValueError, 'Expired'):
                bind.main('confirm', env)
            self.assertNotIn('summary', outputs)
            bind.main('confirm', env)
        self.assertEqual(outputs['summary'], bind.summary(m.record, 113) + '\n')
        self.assertFalse(m.writes)

    def test_push_rerun_between_package_check_and_first_owner_write(self):
        m = self.api
        args = m.event(A, 'opened')
        m.qualify()
        def changed(path, *args, **kwargs):
            if path == 'git/matching-refs/tags/mvp':
                m.push.update(run_attempt=2, status='queued', conclusion=None)
            return Model.api(m, path, *args, **kwargs)
        with patch.object(m, 'api', side_effect=changed):
            self.owner(args, 'in progress')
        self.assertFalse(m.writes)

    def test_workflow_entry_points(self):
        root = Path(__file__).resolve().parents[2] / '.github/workflows'
        build = (root/'windows-exe.yml').read_text(encoding='utf-8')
        publisher = (root/'publish.yml').read_text(encoding='utf-8')
        self.assertNotIn(': write', build)
        self.assertIn("format('Highlight / Text only PR #{0}', github.event.number)", build)
        self.assertIn('!github.event.changes.base && (github.event.changes.body || github.event.changes.title)', build)
        self.assertIn('github.event.changes.base || !(github.event.changes.body || github.event.changes.title)', build)
        push, binding = build.split('\n  candidate:\n')
        self.assertIn("branches: [main, 'feature/**', 'bugfix/**']", push)
        self.assertIn("github.event_name == 'push' && !github.event.deleted", push)
        self.assertIn('refs/remotes/origin/main', push)
        self.assertEqual(push.count("github.event_name == 'push' && github.ref == 'refs/heads/main'"), 2)
        self.assertIn("github.event_name == 'push' && github.ref != 'refs/heads/main'", push)
        self.assertNotIn('cargo ', binding)
        self.assertNotIn('needs: check', binding)
        self.assertEqual(binding.count('actions/upload-artifact@'), 1)
        self.assertEqual(build.count('actions/upload-artifact@'), 4)
        self.assertNotIn('overwrite:', build)
        self.assertIn("- name: Upload main release inputs\n        if: github.event_name == 'push'", build)
        self.assertIn('name: ${{ steps.bind.outputs.manifest_name }}', binding)
        for kind in ('installer', 'portable'):
            self.assertIn('name: ${{ steps.prepare.outputs.' + kind + '_name }}', build)
            self.assertIn('path: ${{ steps.prepare.outputs.' + kind + '_path }}', build)
        self.assertEqual(build.count('cargo +stable test'), 1)
        for text in ('types: [opened, reopened, synchronize, edited]', 'actions: read',
                        'name: ' + preview.CANDIDATE, 'bind.py confirm', 'publish.py prepare-pr',
                        'bind.py prepare', 'pull-requests: read',
                       'steps.manifest.outputs.artifact-id', "if: github.event_name == 'push'", 'candidate-${{ github.run_attempt }}',
                       'ref: ${{ github.event.pull_request.head.sha }}', 'ref: ${{ github.sha }}',
                      'github.event.pull_request.head.repo.full_name == github.repository',
                      'packaging/build.ps1 -FromBuild', 'publish.py manifest'):
            self.assertIn(text, build)
        for removed in ('installer.yml', 'installer_run_id', 'qualification', 'Get-FileHash', 'artifact-digest',
                        'TESTED_DIGEST', 'Missing embedded license', 'proposed merge'):
            self.assertNotIn(removed, build + publisher)
        self.assertIn("github.event.workflow_run.head_branch == 'main'", publisher)
        self.assertNotIn('pull_request', publisher)
