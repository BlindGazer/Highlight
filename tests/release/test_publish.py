import io
import json
import unittest
import zipfile
from unittest.mock import Mock, patch

from scripts.release import bind, publish as p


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
    def test_editing_text_never_creates_a_build_or_candidate_summary(self):
        event = dict(action='edited', pull_request=dict(base=dict(ref='main')))
        for changes in [dict(body={'from': ''}), dict(title={'from': 'Title'}),
                        dict(body={'from': 'Text'}, title={'from': 'Title'})]:
            payload = dict(event, changes=changes)
            self.assertTrue(p.is_text_edit(payload))
            with self.assertRaisesRegex(ValueError, 'Not a PR candidate'):
                bind.binding(Mock(), payload, {}, '1.0.0')
            self.assertFalse(p.is_text_edit(dict(payload, action='reopened')))
            changes['base'] = dict(ref={'from': 'other'}, sha={'from': SHA})
            self.assertFalse(p.is_text_edit(payload))
        self.assertFalse(p.is_text_edit(event))

    def test_non_head_pr_checkout_is_rejected_before_staging(self):
        output = io.StringIO()
        with patch.object(p, 'git', return_value=b'a' * 40), patch.object(p.shutil, 'copyfile') as copy:
            with self.assertRaisesRegex(ValueError, 'Wrong checkout'):
                p.prepare_pr(dict(HEAD_SHA=SHA), output)
            self.assertFalse(output.getvalue())
            copy.assert_not_called()

    def test_exact_members_and_commit(self):
        record = dict(commit=SHA)
        self.assertEqual(set(p.candidate_files(bundle(record), SHA)[1]), {'highlight.exe', 'Highlight-Setup-x64.exe'})
        with self.assertRaisesRegex(ValueError, 'members'):
            p.candidate_files(bundle(record, extra=True), SHA)
        with self.assertRaisesRegex(ValueError, 'HEAD'):
            p.candidate_files(bundle(record), '0' * 40)

    def test_manifest_records_only_branch_commit_and_previous_revision(self):
        with patch.object(p, 'git', return_value=(SHA + '\n').encode()), patch.dict(p.os.environ, BEFORE='a' * 40), \
                patch.object(p.Path, 'write_text') as write:
            p.manifest()
        self.assertEqual(json.loads(write.call_args.args[0]), dict(commit=SHA, before='a' * 40))

    def test_candidate_uses_run_and_attempt_without_installing(self):
        api = Mock()
        api.api.return_value = dict(artifacts=[dict(id=7, name='candidate-3', expired=False)])
        api.raw.return_value = bundle(dict(commit=SHA))
        _, files = p.load_candidate(api, dict(id=42, run_attempt=3, head_sha=SHA), 7)
        api.api.assert_called_once_with('actions/runs/42/artifacts?name=candidate-3')
        api.raw.assert_called_once_with('actions/artifacts/7/zip')
        self.assertEqual(files, {name.split('/')[-1]: data for name, data in FILES.items()})

    def test_missing_duplicate_or_expired_archive_cannot_publish(self):
        run = dict(id=42, run_attempt=1, head_sha=SHA, head_branch='main', head_repository=dict(full_name=REPO),
                   event='push', conclusion='success', path='.github/workflows/windows-exe.yml')
        item = dict(id=7, name='candidate-1', expired=False)
        for rows in ([], [item, item], [dict(item, expired=True)]):
            with self.subTest(rows=rows), patch.object(p, 'GitHub') as gh, patch.object(p, 'cargo_version'), \
                    patch.object(p, 'publish') as publish:
                api = gh.return_value
                api.api.side_effect = [{'object': {'sha': SHA}}, {'artifacts': rows}]
                with self.assertRaisesRegex(ValueError, 'Missing unique'):
                    p.reconcile(dict(workflow_run=run), REPO)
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

    def test_automatic_event_cannot_act_for_the_owner(self):
        with patch.object(p, 'GitHub') as gh:
            p.reconcile(dict(number=2, action='closed'), REPO)
            p.reconcile(dict(workflow_run=dict(event='pull_request', conclusion='success')), REPO)
            gh.assert_not_called()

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
            with self.subTest(version=version, prior=prior), patch.object(p, 'GitHub') as gh, \
                    patch.object(p, 'publish') as write, patch.object(p, 'cargo_version', side_effect=[version, prior]):
                gh.return_value.api.side_effect = [{'object': {'sha': SHA}}, {'artifacts': [dict(id=3, name='candidate-1', expired=False)]}]
                gh.return_value.raw.return_value = bundle(dict(commit=SHA, before='a' * 40))
                p.reconcile(dict(workflow_run=run), REPO)
                gh.return_value.raw.assert_called_once_with('actions/artifacts/3/zip')
                if expected is None:
                    write.assert_not_called()
                else:
                    git.assert_called_with('show', SHA + ':' + p.NOTES)
                    args = write.call_args.args
                    self.assertEqual(args[3], git.return_value.decode())
                    self.assertEqual((args[1], args[4]), ('v' + version, expected))
                    self.assertEqual(args[5], {name.split('/')[-1]: data for name, data in FILES.items()})

    def test_completed_preview_or_alpha_is_never_latest(self):
        for pre in (True, False):
            api = Mock()
            api.releases.return_value = []
            api.api.side_effect = [[], {'id': 4, 'assets': []}, {}]
            api.upload.side_effect = lambda rid, name, data: dict(digest='sha256:' + p.digest(data), state='uploaded')
            p.publish(api, 'tag', SHA, 'note', pre, FILES, lambda: True)
            api.api.assert_called_with('releases/4', 'PATCH', draft=False, make_latest='false' if pre else 'true')
