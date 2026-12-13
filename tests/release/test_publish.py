import io
import json
import unittest
import zipfile
from unittest.mock import Mock, patch

from scripts.release import publish as p


SHA = 'f' * 40
REPO = 'example/Highlight'
FILES = {name: name.encode() for name in p.FILES}


def bundle(record, extra=False):
    out = io.BytesIO()
    with zipfile.ZipFile(out, 'w') as z:
        z.writestr('manifest.json', json.dumps(record))
        for name, data in FILES.items():
            z.writestr(name, data)
        if extra:
            z.writestr('../publish.py', b'unexpected')
    return out.getvalue()


class ReleasePolicy(unittest.TestCase):
    def test_qualified_exact_members_commit_and_digests(self):
        record = dict(commit=SHA, hashes={n: p.digest(b) for n, b in FILES.items()})
        def read(blob, commit=SHA):
            return p.candidate_files(blob, commit, 'sha256:' + p.digest(blob))
        self.assertEqual(set(read(bundle(record))[1]), {'highlight.exe', 'Highlight-Setup-x64.exe'})
        with self.assertRaisesRegex(ValueError, 'members'):
            read(bundle(record, extra=True))
        with self.assertRaisesRegex(ValueError, 'HEAD'):
            read(bundle(record), '0' * 40)
        with self.assertRaisesRegex(ValueError, 'Artifact digest'):
            p.candidate_files(bundle(record), SHA, 'incorrect')
        record['hashes'].clear()
        with self.assertRaisesRegex(ValueError, 'Asset digest'):
            read(bundle(record))

    def test_installer_receives_only_setup_and_verified_hashes(self):
        run = dict(id=42, run_attempt=3, head_sha=SHA, head_repository=dict(full_name=REPO),
                   event='pull_request', conclusion='success', path='.github/workflows/windows-exe.yml')
        hashes = {n: p.digest(b) for n, b in FILES.items()}
        blob = bundle(dict(commit=SHA, hashes=hashes))
        archive = 'sha256:' + p.digest(blob)
        with patch.object(p, 'GitHub') as gh, patch.object(p.Path, 'mkdir'), patch.object(p.Path, 'open') as setup, \
                patch.dict(p.os.environ, GITHUB_OUTPUT='output'), patch('builtins.open') as output:
            api = gh.return_value
            api.api.side_effect = [run, dict(artifacts=[dict(id=7, digest=archive, expired=False)])]
            api.raw.return_value = blob
            p.prepare_installer(REPO, '42', SHA)
            api.api.assert_called_with('actions/runs/42/artifacts?name=candidate-3')
            api.raw.assert_called_once_with('actions/artifacts/7/zip')
            setup.assert_called_once_with('xb')
            setup.return_value.__enter__.return_value.write.assert_called_once_with(FILES[p.FILES[1]])
            lines = ''.join(c.args[0] for c in output.return_value.__enter__.return_value.write.call_args_list)
            self.assertEqual(lines.splitlines(), ['archive=' + archive, 'app=' + hashes[p.FILES[0]],
                                                  'setup=' + hashes[p.FILES[1]]])

    def test_installer_rejects_wrong_source_before_download(self):
        run = dict(head_sha=SHA, head_repository=dict(full_name=REPO), event='push',
                   conclusion='success', path='.github/workflows/windows-exe.yml')
        for change in [dict(head_sha='b' * 40), dict(head_repository=dict(full_name='fork/Highlight')),
                       dict(conclusion='failure'), dict(path='other'), dict(event='workflow_dispatch')]:
            with self.subTest(change=change), patch.object(p, 'GitHub') as gh:
                gh.return_value.api.return_value = dict(run, **change)
                with self.assertRaisesRegex(ValueError, 'Unexpected installer build'):
                    p.prepare_installer(REPO, '42', SHA)
                gh.return_value.raw.assert_not_called()

    def test_green_build_alone_or_replaced_archive_cannot_publish(self):
        run = dict(id=42, run_attempt=1, head_sha=SHA, head_branch='main', head_repository=dict(full_name=REPO),
                   event='push', conclusion='success', path='.github/workflows/windows-exe.yml')
        for tested in ['', 'other-digest']:
            with self.subTest(tested=tested), patch.object(p, 'GitHub') as gh, patch.object(p, 'cargo_version'), \
                    patch.object(p, 'publish') as publish:
                api = gh.return_value
                api.api.side_effect = [{'object': {'sha': SHA}}, {'artifacts': [dict(id=7, digest='digest', expired=False)]}]
                with self.assertRaisesRegex(ValueError, 'Missing installer verification|Not the tested installer archive'):
                    p.reconcile(dict(workflow_run=run), REPO, tested)
                api.raw.assert_not_called()
                publish.assert_not_called()

    def test_preview_requires_current_internal_head(self):
        def current(repo=REPO, sha=SHA, branch='feature/test', base='main', state='open'):
            pr = dict(head=dict(repo=dict(full_name=repo), sha=sha, ref=branch), base=dict(ref=base), state=state)
            return p.current(pr, REPO, SHA)
        self.assertTrue(current())
        self.assertTrue(current(branch='bugfix/test'))
        for invalid in [dict(repo='someone/fork'), dict(sha='a' * 40), dict(branch='main'), dict(base='other'), dict(state='closed')]:
            self.assertFalse(current(**invalid))

    def test_branch_tag_omits_task_pr_and_version(self):
        self.assertEqual(p.preview_tag('feature/h1-mvp'), 'mvp')
        self.assertEqual(p.preview_tag('bugfix/h92-save-file'), 'save-file')
        self.assertEqual(p.preview_tag('feature/mvp'), 'mvp')
        for branch in ('feature/h17', 'feature/h2-v1.2.3', 'main'):
            with self.assertRaises(ValueError):
                p.preview_tag(branch)

    def test_merge_removes_preview_tag_and_release_only(self):
        head = dict(ref='feature/h1-mvp', repo=dict(full_name=REPO))
        pr = dict(head=head, state='closed', merged=True, base=dict(ref='main'))
        with patch.object(p, 'GitHub') as gh:
            api = gh.return_value
            owned = dict(id=5, prerelease=True, body='Highlight preview for PR #2', target_commitish=SHA)
            api.releases.return_value = [dict(owned, tag_name='mvp'), dict(owned, tag_name='v1.2.3-alpha.1')]
            api.api.side_effect = [pr, pr, [dict(ref='refs/tags/mvp', object=dict(type='commit', sha=SHA))], None, None]
            p.reconcile(dict(number=2, pull_request=pr), REPO)
            deletes = [c.args[0] for c in api.api.call_args_list if c.args[1:] == ('DELETE',)]
            self.assertEqual(deletes, ['git/refs/tags/mvp', 'releases/5'])

    def test_cleanup_respects_marker_namespace_and_live_state(self):
        api = Mock()
        tag = 'mvp'
        owned = dict(tag_name=tag, prerelease=True, body='Highlight preview for PR #2', id=5, target_commitish=SHA)
        api.releases.return_value = [dict(owned, body='manual'), dict(owned, prerelease=False), dict(owned, tag_name='v1.0.0'), owned]
        api.api.return_value = []
        with self.assertRaisesRegex(ValueError, 'state changed'):
            p.remove_old(api, 2, None, lambda: False, tag)
        api.api.assert_not_called()
        p.remove_old(api, 2, None, lambda: True, tag)
        self.assertEqual(api.api.call_count, 2)
        api.api.assert_called_with('releases/5', 'DELETE')

    def test_never_publish_stale_draft(self):
        api = Mock()
        api.releases.return_value = []
        api.api.side_effect = [[], {'id': 5, 'assets': []}]
        api.upload.side_effect = lambda rid, name, data: dict(digest='sha256:' + p.digest(data), state='uploaded')
        with self.assertRaisesRegex(ValueError, 'Superseded'):
            p.publish(api, 'v1.0.0', SHA, 'note', False, FILES, Mock(side_effect=[True, False]))
        self.assertEqual(api.upload.call_count, 2)
        self.assertEqual(api.api.call_count, 2)

    def test_new_head_replaces_same_preview_tag_and_both_assets(self):
        old = 'a' * 40
        tag = 'mvp'
        note = 'Highlight preview for PR #2'
        api = Mock()
        api.releases.return_value = [dict(tag_name=tag, id=4, target_commitish=old, prerelease=True, body=note)]
        api.api.side_effect = [[dict(ref='refs/tags/' + tag, object=dict(type='commit', sha=old))],
                               None, None, dict(id=8, assets=[]), None]
        api.upload.side_effect = lambda rid, name, data: dict(digest='sha256:' + p.digest(data), state='uploaded')
        p.publish(api, tag, SHA, note, True, FILES, lambda: True, preview_number=2)
        calls = api.api.call_args_list
        self.assertEqual(calls[1].args, ('git/refs/tags/' + tag, 'DELETE'))
        self.assertEqual(calls[2].args, ('releases/4', 'DELETE'))
        self.assertEqual((calls[3].kwargs['tag_name'], calls[3].kwargs['target_commitish']), (tag, SHA))
        self.assertEqual(api.upload.call_count, 2)

    def test_two_pushes_use_matching_notes_and_binaries_and_ignore_late_run(self):
        first, second = 'a' * 40, 'b' * 40
        branch = 'feature/h1-mvp'
        def notes(sha):
            return f'## Русский\n- Сборка {sha}\n\n## English\n- Build {sha}'
        def assets(sha):
            return {name.split('/')[-1]: (name + sha).encode() for name in FILES}
        def event(sha, result='success'):
            return dict(workflow_run=dict(path='.github/workflows/windows-exe.yml', conclusion=result,
                        head_repository=dict(full_name=REPO), event='pull_request', pull_requests=[dict(number=2)],
                        head_sha=sha, head_branch=branch, id=1 if sha == first else 2, run_attempt=1))
        def read_git(cmd, *args):
            if cmd == 'diff':
                return b''
            self.assertEqual((cmd, args), ('show', (head + ':' + p.NOTES,)))
            return notes(head).encode()
        with patch.object(p, 'GitHub') as gh, patch.object(p, 'git', side_effect=read_git), patch.object(p, 'fetch'), patch.object(p, 'cargo_version', return_value='1.0.0'), patch.object(p, 'candidate_files') as qualify, patch.object(p, 'publish') as publish, patch.object(p, 'remove_old'):
            api = gh.return_value
            def query(path):
                if path == 'pulls/2':
                    return dict(head=dict(repo=dict(full_name=REPO), ref=branch, sha=head), state='open', base=dict(ref='main'))
                self.assertEqual(path, f'actions/runs/{1 if head == first else 2}/artifacts?name=candidate-1')
                return dict(artifacts=[dict(id=3, digest='digest', expired=False)])
            api.api.side_effect = query
            for head in (first, second):
                qualify.return_value = ({}, assets(head))
                if head == second:
                    with self.assertRaisesRegex(ValueError, 'Unexpected producer'):
                        p.reconcile(event(head, 'failure'), REPO)
                    self.assertEqual(publish.call_count, 1)
                p.reconcile(event(head), REPO, 'digest')
                self.assertEqual(publish.call_args.args[1:6], ('mvp', head, 'Highlight preview for PR #2\n\n' + notes(head), True, assets(head)))
            p.reconcile(event(first), REPO)
            self.assertEqual(publish.call_count, 2)
            self.assertEqual(qualify.call_count, 2)

    def test_do_not_replace_moved_tag_or_foreign_preview(self):
        tag = 'mvp'
        for note, ref_sha in [('manual', 'a' * 40), ('Highlight preview for PR #2', 'b' * 40)]:
            api = Mock()
            api.releases.return_value = [dict(tag_name=tag, id=4, target_commitish='a' * 40, prerelease=True, body=note)]
            api.api.return_value = [dict(ref='refs/tags/' + tag, object=dict(type='commit', sha=ref_sha))]
            with self.assertRaisesRegex(ValueError, 'ownership'):
                p.publish(api, tag, SHA, 'Highlight preview for PR #2', True, FILES, lambda: True, preview_number=2)
            self.assertEqual(api.api.call_count, 1)
            api.upload.assert_not_called()

    def test_fork_does_not_read_assets(self):
        event = dict(workflow_run=dict(path='.github/workflows/windows-exe.yml', conclusion='success', head_repository=dict(full_name='fork/other')))
        with patch.object(p, 'GitHub') as api:
            p.reconcile(event, REPO)
            self.assertFalse(api.return_value.mock_calls)

    def test_notes_require_nonempty_both_languages(self):
        text = '## Русский\n- Исправлено\n\n## English\n- Fixed'
        self.assertEqual(p.release_notes(text.replace('\n', '\r\n')), text)
        for bad in (text.replace('- Fixed', '- '), text.replace('Русский', 'RU'), '## Русский'):
            with self.assertRaises(ValueError):
                p.release_notes(bad)
        self.assertTrue(p.owned_preview('Highlight preview for PR #2\n\n' + text, 2))
        self.assertFalse(p.owned_preview('Highlight preview for PR #20\n\n' + text, 2))

    @patch.object(p, 'git', return_value='## Русский\n- Исправлено\n\n## English\n- Fixed'.encode())
    def test_main_push_only_publishes_changed_version(self, git):
        run = dict(path='.github/workflows/windows-exe.yml', conclusion='success', head_repository=dict(full_name=REPO),
                   head_sha=SHA, event='push', head_branch='main', id=5, run_attempt=1)
        for version, prior, expected in [('1.0.0', '1.0.0', None), ('1.0.0', '0.9.9', False), ('1.0.0-alpha.1', '0.9.9', True)]:
            with self.subTest(version=version, prior=prior), patch.object(p, 'GitHub') as gh, patch.object(p, 'publish') as write, patch.object(p, 'cargo_version', side_effect=[version, prior]), patch.object(p, 'candidate_files', return_value=({'before': 'a' * 40}, FILES)):
                gh.return_value.api.side_effect = [{'object': {'sha': SHA}}, {'artifacts': [dict(id=3, digest='digest', expired=False)]}]
                p.reconcile(dict(workflow_run=run), REPO, 'digest')
                if expected is None:
                    write.assert_not_called()
                else:
                    git.assert_called_with('show', SHA + ':' + p.NOTES)
                    args = write.call_args.args
                    self.assertEqual(args[3], git.return_value.decode())
                    self.assertEqual((args[1], args[4]), ('v' + version, expected))

    def test_completed_preview_or_alpha_is_never_latest(self):
        for pre in (True, False):
            api = Mock()
            api.releases.return_value = []
            api.api.side_effect = [[], {'id': 4, 'assets': []}, {}]
            api.upload.side_effect = lambda rid, name, data: dict(digest='sha256:' + p.digest(data), state='uploaded')
            p.publish(api, 'tag', SHA, 'note', pre, FILES, lambda: True)
            api.api.assert_called_with('releases/4', 'PATCH', draft=False, make_latest='false' if pre else 'true')
