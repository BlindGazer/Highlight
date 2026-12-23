"""Exact push-build discovery; in-memory REST pages and ZIPs only."""
import io
import unittest
from unittest.mock import Mock, patch
import zipfile

from scripts.release import candidate as c, publish as p

REPO, BRANCH, SHA, VERSION = 'example/Highlight', 'feature/x/#1+2', 'a' * 40, '0.1.0-alpha.7'
HEAD = 'git/ref/heads/feature/x/%231%2B2'
HISTORY = f'actions/runs?event=push&head_sha={SHA}&per_page=100'
RUN = 'actions/runs/11'
JOBS = RUN + '/attempts/2/jobs?per_page=100'
ARTIFACTS = RUN + '/artifacts?per_page=100'


def archive(*names):
    output = io.BytesIO()
    with zipfile.ZipFile(output, 'w') as z:
        for name in names:
            z.writestr(name, name.encode())
    return output.getvalue()


class PushBuild(unittest.TestCase):
    def setUp(self):
        self.run = dict(id=11, run_number=7, run_attempt=2, event='push', path='.github/workflows/windows-exe.yml',
                        repository=dict(id=8, full_name=REPO), head_repository=dict(id=8, full_name=REPO), head_branch=BRANCH,
                        head_sha=SHA, status='completed', conclusion='success')
        self.job = dict(id=31, run_id=11, run_attempt=2, name='check', head_sha=SHA,
                        status='completed', conclusion='success')
        self.artifacts, self.blobs = [], {}
        names = p.pr_names(VERSION, 11, 2)
        for i, (kind, name) in enumerate(p.pr_exes(VERSION).items(), 111):
            self.artifacts.append(dict(id=i, name=names[kind], expired=False, expires_at='2099-01-01T00:00:00Z',
                                       workflow_run=dict(id=11, head_sha=SHA, head_branch=BRANCH)))
            self.blobs[f'actions/artifacts/{i}/zip'] = archive(name)
        self.pages = {
            HEAD: dict(ref='refs/heads/' + BRANCH, object=dict(type='commit', sha=SHA)),
            HISTORY: dict(total_count=1, workflow_runs=[self.run.copy()]), RUN: self.run,
            JOBS: dict(total_count=2, jobs=[self.job, dict(self.job, id=32, name='PR only', conclusion='skipped')]),
            ARTIFACTS: dict(total_count=2, artifacts=self.artifacts),
        }
        self.api = Mock(spec_set=['api', 'raw'])
        self.api.api.side_effect = self.pages.__getitem__
        self.api.raw.side_effect = self.blobs.__getitem__
        self.sleep = self.enterContext(patch.object(c.time, 'sleep'))

    def resolve(self, **options):
        return c.resolve(self.api, REPO, BRANCH, SHA, VERSION, **options)

    def test_latest_pair_and_links_ignore_earlier_attempt_and_unrelated_runs(self):
        rows = [dict(self.run, id=i, run_number=i, **change) for i, change in enumerate([
            dict(event='workflow_dispatch'), dict(path='other.yml'), dict(head_branch='feature/y'),
            dict(head_repository=dict(full_name='fork/Highlight')), dict(head_sha='b' * 40),
        ], 21)]
        self.pages[HISTORY].update(total_count=len(rows) + 1, workflow_runs=rows + [self.run])
        self.artifacts.append(dict(id=91, name=p.pr_names(VERSION, 11, 1)['installer'], expired=True))
        self.pages[ARTIFACTS]['total_count'] = 3
        del self.artifacts[1]['workflow_run']  # The endpoint itself is scoped to this run.
        build, files = self.resolve()
        self.assertEqual(build, c.Build(11, 2, 111, 112))
        self.assertEqual(build.ids, dict(installer=111, portable=112))
        self.assertEqual(files, {name: name.encode() for name in p.pr_exes(VERSION).values()})
        self.assertEqual(build.links(REPO, VERSION),
                         f'- [Установщик]({p.artifact_url(REPO, 11, 111)}) — ZIP `Highlight-Setup-{VERSION}-x64-r11-a2.zip`\n'
                         f'- [Portable]({p.artifact_url(REPO, 11, 112)}) — ZIP `Highlight-Portable-{VERSION}-x64-r11-a2.zip`')
        self.api.raw.reset_mock()
        self.assertEqual(self.resolve(download=False), (build, {}))
        self.api.raw.assert_not_called()

    def test_history_page_two_supersedes_success_or_invalidates_snapshot(self):
        rows = [self.run] + [dict(self.run, id=i, path='other.yml') for i in range(100, 199)]
        self.pages[HISTORY].update(total_count=101, workflow_runs=rows)
        for last, message in [(dict(self.run, id=12, run_number=8, conclusion='failure'), 'unsuccessful'),
                              (dict(self.run, id=12, run_number=8, status='queued', conclusion=None), 'in progress'),
                              (dict(self.run, id=12), 'Ambiguous'), (self.run, 'Incomplete')]:
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                self.pages[HISTORY + '&page=2'] = dict(total_count=101, workflow_runs=[last])
                self.resolve()
        self.pages[HISTORY + '&page=2']['total_count'] = 102
        with self.assertRaisesRegex(ValueError, 'Changed'):
            self.resolve()
        self.pages[HISTORY + '&page=2'] = dict(total_count=101, workflow_runs=[dict(self.run, id=12, path=None)])
        with self.assertRaisesRegex(ValueError, 'Incomplete push source'):
            self.resolve()
        self.api.raw.assert_not_called()

    def test_wait_for_missing_then_in_progress_rechecking_head(self):
        self.pages[HISTORY] = dict(total_count=0, workflow_runs=[])
        pending = dict(self.run, status='in_progress', conclusion=None)
        transitions = iter([pending, self.run])

        def advance(seconds):
            self.assertEqual(seconds, 30)
            self.pages[HISTORY].update(total_count=1, workflow_runs=[next(transitions)])

        self.sleep.side_effect = advance
        self.assertEqual(self.resolve(wait=True)[0].run, 11)
        self.assertEqual([call.args[0] for call in self.api.api.call_args_list].count(HEAD), 4)

    def test_timeout_changed_attempt_or_head_while_waiting(self):
        with patch.object(c.time, 'monotonic', side_effect=[0, c.WAIT_SECONDS + 1]), self.assertRaisesRegex(ValueError, 'Timed out'):
            self.resolve(wait=True)
        pending = dict(self.run, status='queued', conclusion=None)
        self.pages[HISTORY]['workflow_runs'] = [pending]
        with patch.object(c, 'WAIT_SECONDS', 1), self.assertRaisesRegex(ValueError, 'Timed out'):
            self.resolve(wait=True)
        self.sleep.assert_not_called()
        self.sleep.side_effect = lambda _: pending.update(run_attempt=3)
        with self.assertRaisesRegex(ValueError, 'attempt changed'):
            self.resolve(wait=True)
        self.sleep.side_effect = lambda _: self.pages[HEAD]['object'].update(sha='b' * 40)
        with self.assertRaisesRegex(ValueError, 'HEAD changed'):
            self.resolve(wait=True)
        self.api.raw.assert_not_called()

    def test_detail_and_jobs_must_confirm_history_even_without_download(self):
        for change in (dict(event='pull_request'), dict(path='other.yml'), dict(head_sha='b' * 40),
                       dict(head_repository=dict(full_name='fork/Highlight')), dict(repository=dict(full_name='elsewhere')),
                       dict(run_attempt=3), dict(run_number=8), dict(id=12), dict(conclusion='cancelled')):
            with self.subTest(change=change), patch.dict(self.run, change), self.assertRaisesRegex(ValueError, 'producer'):
                self.resolve(download=False)
        for change in (dict(run_id=10), dict(run_attempt=1), dict(head_sha='b' * 40), dict(name='other'),
                       dict(status='queued'), dict(conclusion='skipped')):
            with self.subTest(change=change), patch.dict(self.job, change), self.assertRaisesRegex(ValueError, 'job'):
                self.resolve(download=False)
        with patch.dict(self.pages[JOBS]['jobs'][1], name='check'), self.assertRaisesRegex(ValueError, 'job'):
            self.resolve(download=False)
        with patch.dict(self.run, head_repository=dict(id=9, full_name=REPO)), self.assertRaisesRegex(ValueError, 'IDs'):
            self.resolve(download=False)
        self.api.raw.assert_not_called()

    def test_missing_mixed_duplicate_expired_or_foreign_artifacts(self):
        old = p.pr_names(VERSION, 11, 1)['installer']
        for change in (dict(name=old), dict(id=112), dict(id=0), dict(id=True), dict(expired=True),
                       dict(expires_at='2000-01-01T00:00:00Z'), dict(expires_at='2099-01-01'),
                       dict(workflow_run=dict(id=12)), dict(workflow_run=dict(head_sha='b' * 40)),
                       dict(workflow_run=dict(repository_id=9, head_repository_id=9)),
                       dict(workflow_run=dict(head_branch='main')), dict(workflow_run=dict(run_attempt=1))):
            with self.subTest(change=change), patch.dict(self.artifacts[0], change), self.assertRaises(ValueError):
                self.resolve(download=False)
        for rows in (self.artifacts[:1], [*self.artifacts, dict(self.artifacts[0], id=123)],
                     [*self.artifacts, dict(self.artifacts[0], id=123, name=None)],
                     [*self.artifacts, dict(self.artifacts[0], id=123, name='unrelated')]):
            with patch.dict(self.pages[ARTIFACTS], total_count=len(rows), artifacts=rows), self.assertRaises(ValueError):
                self.resolve()
        self.api.raw.assert_not_called()

    def test_approval_precedes_any_download(self):
        approved = c.Build(11, 2, 111, 112)
        with patch.dict(self.artifacts[1], id=113), self.assertRaisesRegex(ValueError, 'changed since approval'):
            self.resolve(expected=approved)
        self.api.raw.assert_not_called()
        self.assertEqual(self.resolve(expected=approved)[0], approved)

    def test_wrong_member_digest_and_head_change_during_download(self):
        path = 'actions/artifacts/111/zip'
        with patch.dict(self.artifacts[0], digest='sha256:' + '0' * 64), self.assertRaisesRegex(ValueError, 'digest'):
            self.resolve()
        for blob in (archive('other.exe'), archive(p.pr_exes(VERSION)['installer'], 'extra')):
            with patch.dict(self.blobs, {path: blob}), self.assertRaisesRegex(ValueError, 'ZIP contents'):
                self.resolve()

        def changed(path):
            self.pages[HEAD]['object']['sha'] = 'b' * 40
            return self.blobs[path]

        self.api.raw.side_effect = changed
        with self.assertRaisesRegex(ValueError, 'HEAD changed'):
            self.resolve()
