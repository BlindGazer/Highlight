"""Build-side manifest and trusted, serialized GitHub Release reconciliation."""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib
import zipfile

FILES = ('current/highlight.exe', 'package/Highlight-Setup-x64.exe')
ROOT = Path('target/local-preview')
SHA = re.compile('[0-9a-f]{40}')
VERSION = re.compile(r'\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?', re.ASCII)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def git(*args):
    return subprocess.check_output(['git', *args])


def fetch(ref):
    # Checkout deliberately persists no credentials. Authenticate only github.com, in this process.
    git('-c', 'credential.https://github.com.helper=', '-c', 'credential.https://github.com.helper=!gh auth git-credential',
        'fetch', '--no-tags', 'origin', ref)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def manifest():
    record = dict(commit=git('rev-parse', 'HEAD').decode().strip(), before=os.getenv('BEFORE'),
                  hashes={name: digest((ROOT / name).read_bytes()) for name in FILES})
    (ROOT / 'manifest.json').write_text(json.dumps(record), encoding='utf-8')


def candidate_files(blob, commit, archive_digest):
    require('sha256:' + digest(blob) == archive_digest, 'Artifact digest mismatch')
    with zipfile.ZipFile(io.BytesIO(blob)) as archive:
        entries = [entry for entry in archive.infolist() if not entry.is_dir()]
        require(sorted(x.filename for x in entries) == sorted((*FILES, 'manifest.json')), 'Unexpected artifact members')
        require(all(0 < x.file_size < 512 * 1024**2 for x in entries), 'Unexpected member size')
        record = json.loads(archive.read('manifest.json'))
        require(record['commit'] == commit, 'Artifact HEAD mismatch')
        data = {name: archive.read(name) for name in FILES}
        require(record['hashes'] == {n: digest(b) for n, b in data.items()}, 'Asset digest mismatch')
        return record, {n.split('/')[-1]: b for n, b in data.items()}


class GitHub:
    def __init__(self, repo):
        self.prefix = f'repos/{repo}/'

    def raw(self, path, *args, data=None):
        return subprocess.check_output(['gh', 'api', self.prefix + path, *args], input=data)

    def api(self, path, method='GET', **fields):
        args = ['-X', method]
        if fields:
            args += ['--input', '-']
        out = self.raw(path, *args, data=json.dumps(fields).encode() if fields else None)
        return json.loads(out) if out else None

    def releases(self):
        return [item for page in json.loads(self.raw('releases?per_page=100', '--paginate', '--slurp')) for item in page]

    def upload(self, rid, name, data):
        # Fixed GitHub upload host; never forward a token to an artifact-provided URL.
        import urllib.request
        url = f'https://uploads.github.com/{self.prefix}releases/{rid}/assets?name={name}'
        request = urllib.request.Request(url, data=data, headers={'Authorization': 'Bearer ' + os.environ['GH_TOKEN'],
                                                                  'Content-Type': 'application/octet-stream'})
        with urllib.request.urlopen(request, timeout=180) as result:
            return json.load(result)


def eligible(pr, repo):
    return (pr['head']['repo'] or {}).get('full_name') == repo and pr['head']['ref'].startswith(('feature/', 'bugfix/'))


def current(pr, repo, commit):
    return eligible(pr, repo) and pr['state'] == 'open' and pr['base']['ref'] == 'main' and pr['head']['sha'] == commit


NOTES = 'docs/current-release.md'


def release_notes(text):
    text = text.replace('\r\n', '\n').strip()
    headings = re.findall(r'^## (.+)$', text, re.M)
    require(headings == ['Русский', 'English'] and text.startswith('## Русский\n'), 'Expected Russian and English release notes')
    for section in re.split(r'^## (?:Русский|English)$', text, flags=re.M)[1:]:
        require(re.search(r'^- [^\s].*$', section, re.M), 'Missing release note bullet')
    return text


def owned_preview(body, number):
    return (body or '').partition('\n')[0] == f'Highlight preview for PR #{number}'


def preview_tag(branch):
    category, _, stem = branch.partition('/')
    require(category in ('feature', 'bugfix'), 'Unexpected branch category')
    stem = re.sub(r'^h[0-9]+(?:-|$)', '', stem)
    require(re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._-]*', stem) and '..' not in stem
            and not stem.endswith(('.', '.lock')) and not re.fullmatch('v' + VERSION.pattern, stem),
            'Expected a branch description distinct from a version tag')
    return stem


def remove_old(api, number, keep, guard, branch_tag, retire=None):
    legacy = re.compile(rf'pr-{number}-v{VERSION.pattern}')
    for item in api.releases():
        tag = item['tag_name']
        match = tag == branch_tag or legacy.fullmatch(tag)
        if not match or tag == keep or not item['prerelease'] or not owned_preview(item['body'], number):
            continue
        require(guard(), 'PR state changed before cleanup')
        # Never delete a manually replaced or annotated tag. Drafts need not have a ref.
        refs = api.api('git/matching-refs/tags/' + tag)
        ref = next((r for r in refs if r['ref'] == 'refs/tags/' + tag), None)
        require(SHA.fullmatch(item['target_commitish']) and (not ref or (ref['object']['type'] == 'commit' and
                ref['object']['sha'] == item['target_commitish'])), 'Tag ownership changed')
        require(guard(), 'PR state changed during cleanup')
        if retire:
            retire(item, guard)
        if ref:
            api.api('git/refs/tags/' + tag, 'DELETE')
        api.api('releases/' + str(item['id']), 'DELETE')


def publish(api, tag, commit, note, prerelease, files, guard, preview_number=None, retire=None):
    wanted = {n: 'sha256:' + digest(b) for n, b in files.items()}
    previous = next((r for r in api.releases() if r['tag_name'] == tag), None)
    ref = next((r for r in api.api('git/matching-refs/tags/' + tag) if r['ref'] == 'refs/tags/' + tag), None)
    if previous and preview_number and (previous['target_commitish'] != commit or previous['body'] != note):
        require(previous['prerelease'] and owned_preview(previous['body'], preview_number) and
                SHA.fullmatch(previous['target_commitish']) and (not ref or (ref['object']['type'] == 'commit' and
                ref['object']['sha'] == previous['target_commitish'])), 'Preview ownership changed')
        require(guard(), 'Superseded before replacing preview')
        if retire:
            retire(previous, guard)
        if ref:
            api.api('git/refs/tags/' + tag, 'DELETE')
        api.api(f"releases/{previous['id']}", 'DELETE')
        previous = ref = None
    require(not ref or (previous and ref['object']['type'] == 'commit' and ref['object']['sha'] == commit), 'Tag collision')
    require(guard(), 'Superseded before publication')
    if previous:
        require(previous['body'] == note and previous['target_commitish'] == commit and previous['prerelease'] == prerelease, 'Release collision')
        if not previous['draft']:
            require(ref and {a['name']: a['digest'] for a in previous['assets']} == wanted, 'Immutable release differs')
            return
        release = previous
    else:
        release = api.api('releases', 'POST', tag_name=tag, target_commitish=commit, draft=True,
                          name=tag, body=note, prerelease=prerelease, make_latest='false')
    rid = release['id']
    existing = {a['name']: a for a in release['assets']}
    require(not existing.keys() - files.keys(), 'Unexpected draft asset')
    for name, data in files.items():
        asset = existing.get(name)
        if asset and asset.get('digest') != wanted[name]:
            api.api(f"releases/assets/{asset['id']}", 'DELETE')
            asset = None
        asset = asset or api.upload(rid, name, data)
        require(asset['digest'] == wanted[name] and asset['state'] == 'uploaded', 'Upload verification failed')
    require(guard(), 'Superseded before releasing draft')
    api.api(f'releases/{rid}', 'PATCH', draft=False, make_latest='false' if prerelease else 'true')


def cargo_version(sha):
    require(SHA.fullmatch(sha), 'Invalid commit')
    value = tomllib.loads(git('show', sha + ':Cargo.toml').decode())['package']['version']
    require(VERSION.fullmatch(value), 'Unsupported package version')
    return value


def load_candidate(api, run, expected_digest=None, expected_id=None):
    name = f"candidate-{int(run['run_attempt'])}"
    rows = api.api(f"actions/runs/{int(run['id'])}/artifacts?name={name}")['artifacts']
    require(len(rows) == 1 and not rows[0]['expired'], 'Missing unique build candidate')
    artifact = rows[0]
    if expected_id is not None:
        require(artifact['id'] == expected_id and artifact['name'] == name, 'Archive identity changed')
    if expected_digest is not None:
        require(expected_digest and artifact['digest'] == expected_digest, 'Not the tested installer archive')
    record, files = candidate_files(api.raw(f"actions/artifacts/{int(artifact['id'])}/zip"),
                                    run['head_sha'], artifact['digest'])
    return record, files, artifact['digest']


def prepare_installer(repo, run_id, commit, *, attempt_env=None):
    api = GitHub(repo)
    run = api.api(f'actions/runs/{int(run_id)}')
    require(run['path'] == '.github/workflows/windows-exe.yml' and (attempt_env is not None or run['conclusion'] == 'success')
            and run['event'] in ('pull_request', 'push') and run['head_repository']['full_name'] == repo
            and SHA.fullmatch(commit) and run['head_sha'] == commit, 'Unexpected installer build')
    if attempt_env is not None:
        require(attempt_env['GITHUB_RUN_ID'] == str(run_id) and run['event'] == 'pull_request' and
                run['status'] == 'in_progress' and run['run_attempt'] == int(attempt_env['GITHUB_RUN_ATTEMPT']),
                'Unexpected installer attempt')
        record, files, archive_digest = load_candidate(api, run, 'sha256:' + attempt_env['ARCHIVE_HASH'],
                                                       int(attempt_env['ARCHIVE_ID']))
    else:
        record, files, archive_digest = load_candidate(api, run)
    # Never extract arbitrary ZIP paths or run scripts from the artifact.
    package = ROOT / FILES[1]
    package.parent.mkdir(parents=True, exist_ok=True)
    with package.open('xb') as stream:
        stream.write(files[package.name])
    with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as output:
        print('archive=' + archive_digest, file=output)
        print('app=' + record['hashes'][FILES[0]], file=output)
        print('setup=' + record['hashes'][FILES[1]], file=output)


def candidate_summary(event, env, output):
    pr = event['pull_request']
    require(event['action'] in ('opened', 'reopened', 'synchronize', 'edited') and
            pr['base']['ref'] == 'main', 'Not a PR candidate event')
    print(f"PR #{event['number']} · HEAD `{pr['head']['sha']}` · run {env['GITHUB_RUN_ID']} · "
          f"попытка {env['GITHUB_RUN_ATTEMPT']}\n", file=output)
    print(f"Проверки: {env['CHECK']}; упаковка: {env['PACKAGE']}; установка: {env['INSTALLER']}.\n", file=output)
    if env['ARCHIVE_URL']:
        print(f"[Архив {env['ARCHIVE_ID']}]({env['ARCHIVE_URL']}) · SHA-256 `{env['ARCHIVE_HASH']}`\n", file=output)
    if not eligible(pr, env['GITHUB_REPOSITORY']):
        print('Выдача недоступна: нужна внутренняя ветка feature/ или bugfix/.', file=output)
        return
    if not all(env[k] for k in ('ARCHIVE_URL', 'ARCHIVE_ID', 'ARCHIVE_HASH')) or not all(
            env[k] == 'success' for k in ('CHECK', 'PACKAGE', 'INSTALLER')):
        print('Кандидат не подтверждён. Проверьте пропущенные и упавшие шаги, повторите весь запуск.', file=output)
        raise ValueError('Incomplete PR qualification')
    print('Это не выпуск. Нужна независимая сверка владельцем. Ссылка появится в «Highlight / Предрелиз».', file=output)


def reconcile(event, repo, tested_digest=''):
    # Only the owner entry point can change a PR release, including cleanup.
    run = event.get('workflow_run', {})
    if run.get('event') != 'push' or run.get('head_branch') != 'main':
        return
    api = GitHub(repo)
    require(run['path'] == '.github/workflows/windows-exe.yml' and run['conclusion'] == 'success', 'Unexpected producer')
    if run['head_repository']['full_name'] != repo:
        return
    commit = run['head_sha']
    require(SHA.fullmatch(commit), 'Unexpected verified commit')

    def guard():
        tip = api.api('git/ref/heads/main')['object']['sha']
        if tip == commit:
            return True
        # A subsequent docs-only push must not lose the pending version release.
        require(SHA.fullmatch(tip), 'Invalid main tip')
        fetch('refs/heads/main')
        return (cargo_version(tip) == cargo_version(commit) and
                git('merge-base', tip, commit).decode().strip() == commit)

    if not guard():
        return
    version = cargo_version(commit)
    require(tested_digest, 'Missing installer verification')
    record, files, _ = load_candidate(api, run, tested_digest)
    before = record['before']
    require(before != '0' * 40, 'No previous main version to compare')
    if cargo_version(before) == version:
        return
    notes = release_notes(git('show', commit + ':' + NOTES).decode('utf-8'))
    publish(api, 'v' + version, commit, notes, '-' in version, files, guard)


if __name__ == '__main__':
    if sys.argv[1:] == ['check-notes']:
        release_notes(Path(NOTES).read_text(encoding='utf-8'))
    elif sys.argv[1:] == ['manifest']:
        manifest()
    elif sys.argv[1:] == ['prepare-installer']:
        prepare_installer(os.environ['GITHUB_REPOSITORY'], os.environ['BUILD_RUN_ID'], os.environ['BUILD_SHA'],
                          attempt_env=os.environ if os.getenv('GITHUB_EVENT_NAME') == 'pull_request' else None)
    elif sys.argv[1:] == ['candidate']:
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a', encoding='utf-8') as output:
            candidate_summary(json.loads(Path(os.environ['GITHUB_EVENT_PATH']).read_bytes()), os.environ, output)
    elif sys.argv[1:] == ['reconcile']:
        reconcile(json.loads(Path(os.environ['GITHUB_EVENT_PATH']).read_text()), os.environ['GITHUB_REPOSITORY'],
                  os.getenv('TESTED_DIGEST', ''))
    else:
        sys.exit('usage: publish.py check-notes|manifest|prepare-installer|candidate|reconcile')
