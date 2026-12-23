"""Owner-only PR reconciliation from a separately reviewed, pinned checkout."""
import argparse
import base64
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib
import zipfile

if __name__ == '__main__':
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import bind
    import candidate as c
    import publish as p
else:
    from . import bind, candidate as c, publish as p

CONTEXT = 'Highlight / Предрелиз'
CANDIDATE = 'Highlight / Кандидат PR'
INPUTS = ('.github', 'packaging', 'scripts', 'tests')


def fingerprint(trees):
    # Pin whole Git trees, including file modes, helpers and newly added scripts.
    return p.digest(''.join(f'{name} {trees[name]}\n' for name in INPUTS).encode())


def reviewed_inputs(revision):
    p.require(p.SHA.fullmatch(revision), 'Use the full reviewed revision')
    rows = p.git('ls-tree', revision, '--', *INPUTS).decode().splitlines()
    return fingerprint({name: sha for mode, kind, sha, name in map(str.split, rows) if kind == 'tree'})


def verify_inputs(api, sha, approved):
    p.require(p.SHA.fullmatch(sha), 'Missing qualification revision')
    tree = api.api(f'git/commits/{sha}')['tree']['sha']
    rows = api.api(f'git/trees/{tree}')
    actual = {r['path']: r['sha'] for r in rows['tree'] if r['type'] == 'tree'}
    p.require(not rows['truncated'] and set(INPUTS) <= actual.keys() and fingerprint(actual) == approved,
              'Unreviewed qualification inputs')


def require_owner(repo):
    # Check the identity and grants of the same credential used for both REST and uploads.
    p.require(os.getenv('GH_TOKEN') and os.getenv('GH_HOST', 'github.com') == 'github.com',
              'Expected owner credential for github.com')
    raw = subprocess.check_output(['gh', 'api', '--hostname', 'github.com', '--include', 'user'])
    headers, _, data = raw.replace(b'\r\n', b'\n').partition(b'\n\n')
    scopes = re.search(rb'^x-oauth-scopes: *(.*)$', headers, re.I | re.M)
    grants = set(scopes[1].replace(b' ', b'').split(b',')) if scopes else set()
    p.require(json.loads(data)['login'] == repo.split('/')[0], 'Not the repository owner')
    info = json.loads(subprocess.check_output(['gh', 'api', '--hostname', 'github.com', 'repos/' + repo]))
    p.require(info['full_name'] == repo and not info['archived'] and not info['disabled'] and
              info.get('permissions', {}).get('push') and
              (b'repo' in grants or (b'public_repo' in grants and info['visibility'] == 'public')),
              'Cannot verify release and status permissions')
    return info.get('id')


def check_jobs(api, args):
    jobs = c.complete_list(api, f'actions/runs/{args.run}/attempts/{args.attempt}/jobs?per_page=100', 'jobs')
    matches = [j for j in jobs if j['name'] == CANDIDATE]
    p.require(len(matches) == 1 and matches[0]['status'] == 'completed' and matches[0]['conclusion'] == 'success' and
              matches[0]['run_id'] == args.run and matches[0]['run_attempt'] == args.attempt,
              f'Missing successful job: {CANDIDATE}')


def content(api, path, sha):
    item = api.api(f'contents/{path}?ref={sha}')
    p.require(item['encoding'] == 'base64', f'Missing {path}')
    return base64.b64decode(item['content']).decode('utf-8')


def preview_status(api, args, sha, tag):
    # The combined status omits the creator. Read newest first, never revive an older success.
    page = 1
    while True:
        rows = api.api(f'commits/{sha}/statuses?per_page=100&page={page}')
        for row in rows:
            if row['context'].casefold() != CONTEXT.casefold():
                continue
            p.require(row['creator']['login'] == args.repo.split('/')[0] and
                      row['context'] == CONTEXT and
                      ((row['state'] == 'success' and
                        row['target_url'] == f'https://github.com/{args.repo}/releases/tag/{tag}' and
                        re.fullmatch(rf'PR #{args.pr} · [0-9]+/[0-9]+ · [0-9]+(?:/[0-9]+/[0-9]+)?', row['description'])) or
                       (row['state'] == 'pending' and not row.get('target_url') and
                        row['description'] == withdrawn(args.pr))), 'Preview status ownership changed')
            return row
        if len(rows) < 100:
            return None
        page += 1


def withdrawn(number):
    return f'PR #{number} · Предрелиз снят, нужна новая сверка'


def status(api, args, tag, files, body, guard):
    # Re-read the published objects. A successful upload alone is not a release.
    release = api.api('releases/tags/' + tag)
    ref = api.api('git/ref/tags/' + tag)['object']
    assets = {a['name']: a['digest'] for a in release['assets'] if a['state'] == 'uploaded'}
    url = f'https://github.com/{args.repo}/releases/tag/{tag}'
    p.require(ref['type'] == 'commit' and ref['sha'] == release['target_commitish'] == args.sha and
              release['body'] == body and release['prerelease'] and not release['draft'] and
              release['html_url'] == url and len(release['assets']) == len(files) and
              assets == {n: 'sha256:' + p.digest(b) for n, b in files.items()}, 'Published preview not confirmed')
    wanted = dict(context=CONTEXT, state='success', target_url=url,
                  description=f'PR #{args.pr} · {args.run}/{args.attempt} · {args.installer}/{args.portable}/{args.manifest}')
    latest = preview_status(api, args, args.sha, tag)
    p.require(guard(), 'Superseded before status')
    if not latest or not all(latest.get(k) == v for k, v in wanted.items()):
        api.api(f'statuses/{args.sha}', 'POST', **wanted)
    return url


def reconcile(args):
    p.require(re.fullmatch(r'[A-Za-z0-9-]+/[A-Za-z0-9_.-]+', args.repo) and args.pr > 0, 'Invalid repository or PR')
    identity = c.RepositoryIdentity()
    identity.check(require_owner(args.repo))
    api = p.GitHub(args.repo)
    path = f'pulls/{args.pr}'
    pr = api.api(path)
    p.require(p.eligible(pr, args.repo), 'Not an internal feature or bugfix PR')
    identity.check_pr(pr)
    tag = p.preview_tag(pr['head']['ref'])

    def retire(item, guard):
        if item['tag_name'] != tag:  # Legacy versioned previews never used this status.
            return
        sha = item['target_commitish']
        latest = preview_status(api, args, sha, tag)
        p.require(guard(), 'PR state changed before retiring preview')
        if latest and latest['state'] == 'success':
            api.api('statuses/' + sha, 'POST', context=CONTEXT, state='pending', description=withdrawn(args.pr))

    if args.action == 'cleanup':
        def closed():
            live = api.api(path)
            identity.check_pr(live)
            return (p.eligible(live, args.repo) and live['head']['ref'] == pr['head']['ref'] and
                    (live['state'] == 'closed' or live['base']['ref'] != 'main'))
        p.require(closed(), 'Active PR: do not clean up')
        p.remove_old(api, args.pr, None, closed, tag, retire)
        return 'Cleanup reconciled'

    p.require(p.SHA.fullmatch(args.sha) and bind.matches(pr, args.repo, args.pr, args.branch, args.sha),
              'Not the current PR HEAD or branch')
    ids = {kind: getattr(args, kind) for kind in p.PR_KINDS}
    p.require(min(args.run, args.attempt, args.build_run, args.build_attempt, *ids.values()) > 0 and
              args.run != args.build_run and len(set(ids.values())) == 3 and re.fullmatch('[0-9a-f]{64}', args.inputs),
              'Incomplete approval')
    verify_inputs(api, args.sha, args.inputs)
    version = tomllib.loads(content(api, 'Cargo.toml', args.sha))['package']['version']
    approved = c.Build(args.build_run, args.build_attempt, args.installer, args.portable)
    expected = bind.manifest(args.repo, args.pr, args.branch, args.sha, version, approved, args.run, args.attempt)

    def checked_files(download):
        bind.check_manifest(api, expected, args.manifest, identity, download=download)
        check_jobs(api, args)
        _, files = c.resolve(api, args.repo, args.branch, args.sha, version, download=download,
                             expected=approved, identity=identity)
        return files

    files = checked_files(True)
    text = p.release_notes(content(api, p.NOTES, args.sha))
    body = (f'Highlight preview for PR #{args.pr}\n\nHEAD: {args.sha}\n\n'
            f'Build: {args.build_run}/{args.build_attempt} · Binding: {args.run}/{args.attempt} · '
            f'Installer: {args.installer} · Portable: {args.portable} · '
            f'Manifest: {args.manifest}\n\n{text}')

    def current():
        checked_files(False)
        live = api.api(path)
        if not bind.matches(live, args.repo, args.pr, args.branch, args.sha):
            return False
        identity.check_pr(live)
        return True

    preview_status(api, args, args.sha, tag)  # Reject a foreign context before changing the release.
    p.publish(api, tag, args.sha, body, True, files, current, args.pr, retire)
    return status(api, args, tag, files, body, current)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest='action', required=True)
    modes.add_parser('inputs').add_argument('revision')
    approve = modes.add_parser('approve')
    for sub in (modes.add_parser('cleanup'), approve):
        sub.add_argument('--repo', required=True)
        sub.add_argument('--pr', required=True, type=int)
    for name in ('branch', 'sha', 'build-run', 'build-attempt', 'run', 'attempt', *p.PR_KINDS, 'inputs'):
        approve.add_argument('--' + name, required=True, type=str if name in ('branch', 'sha', 'inputs') else int)
    args = parser.parse_args(argv)
    try:
        print(reviewed_inputs(args.revision) if args.action == 'inputs' else reconcile(args))
    except (ValueError, KeyError, TypeError, zipfile.BadZipFile, subprocess.SubprocessError) as error:
        parser.error(str(error))


if __name__ == '__main__':
    main()
