"""Owner-only PR reconciliation from a separately reviewed, pinned checkout."""
import argparse
import base64
import json
import os
from pathlib import Path
import re
import subprocess
import sys

if __name__ == '__main__':
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import publish as p
else:
    from . import publish as p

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


def check_run(api, args, pr):
    run = api.api(f'actions/runs/{args.run}')
    p.require(run['id'] == args.run and run['run_attempt'] == args.attempt and
              run['event'] == 'pull_request' and run['path'] == '.github/workflows/windows-exe.yml' and
              run['head_repository']['full_name'] == args.repo and run['head_branch'] == pr['head']['ref'] and
              run['head_sha'] == args.sha and run['status'] == 'completed' and run['conclusion'] == 'success' and
              [r['number'] for r in run['pull_requests']] == [args.pr] and
              run['pull_requests'][0]['base']['ref'] == 'main' and
              run['pull_requests'][0]['base']['sha'] == pr['base']['sha'], 'Unexpected producer, PR or attempt')
    # Reopening or editing a PR can create a different run without changing HEAD.
    page = api.api(f'actions/runs?event=pull_request&head_sha={args.sha}&per_page=100')
    rows = page['workflow_runs']
    selected = [r for r in rows if r['id'] == args.run]
    p.require(len(rows) == page['total_count'] and len(selected) == 1, 'Incomplete run history')
    # Reruns keep both id and run_number. The list can already show the next attempt.
    p.require(all(selected[0][key] == run[key] for key in
                  ('run_attempt', 'status', 'conclusion', 'run_number', 'event', 'path', 'head_sha', 'head_branch'))
              and selected[0]['head_repository']['full_name'] == args.repo, 'Attempt changed in run history')
    for row in rows:
        if (row['path'] == run['path'] and row['head_branch'] == run['head_branch'] and
                (row['head_repository'] or {}).get('full_name') == args.repo):
            p.require(row['run_number'] <= run['run_number'], 'Newer run for this HEAD')
    return run


def check_jobs(api, args, merge):
    page = api.api(f'actions/runs/{args.run}/attempts/{args.attempt}/jobs?per_page=100')
    jobs = page['jobs']
    p.require(len(jobs) == page['total_count'], 'Incomplete job list')
    for name in ('check', 'package', CANDIDATE, 'qualification / verify'):
        matches = [j for j in jobs if j['name'] == name]
        p.require(len(matches) == 1 and matches[0]['conclusion'] == 'success' and
                  matches[0]['run_id'] == args.run and matches[0]['run_attempt'] == args.attempt,
                  f'Missing successful job: {name}')
        if name == 'check':
            p.require(any(s['name'] == f'Check the proposed merge {merge} and release policy' and
                          s['conclusion'] == 'success' for s in matches[0]['steps']), 'Missing tested merge')
        if name == 'qualification / verify':
            step = f'Test install, shortcut and both removals {args.archive} sha256:{args.digest}'
            successful = {s['name'] for s in matches[0]['steps'] if s['conclusion'] == 'success'}
            p.require({'Verify build identity, archive and both EXE hashes', step} <= successful,
                      'Missing installer verification for these bytes')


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
                        re.fullmatch(rf'PR #{args.pr} · [0-9]+/[0-9]+ · [0-9]+', row['description'])) or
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
                  description=f'PR #{args.pr} · {args.run}/{args.attempt} · {args.archive}')
    latest = preview_status(api, args, args.sha, tag)
    p.require(guard(), 'Superseded before status')
    if not latest or not all(latest.get(k) == v for k, v in wanted.items()):
        api.api(f'statuses/{args.sha}', 'POST', **wanted)
    return url


def reconcile(args):
    p.require(re.fullmatch(r'[A-Za-z0-9-]+/[A-Za-z0-9_.-]+', args.repo) and args.pr > 0, 'Invalid repository or PR')
    require_owner(args.repo)
    api = p.GitHub(args.repo)
    path = f'pulls/{args.pr}'
    pr = api.api(path)
    p.require(p.eligible(pr, args.repo), 'Not an internal feature or bugfix PR')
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
            return (p.eligible(live, args.repo) and live['head']['ref'] == pr['head']['ref'] and
                    (live['state'] == 'closed' or live['base']['ref'] != 'main'))
        p.require(closed(), 'Active PR: do not clean up')
        p.remove_old(api, args.pr, None, closed, tag, retire)
        return 'Cleanup reconciled'

    p.require(p.SHA.fullmatch(args.sha) and p.current(pr, args.repo, args.sha), 'Not the current PR HEAD')
    p.require(min(args.run, args.attempt, args.archive) > 0 and re.fullmatch('[0-9a-f]{64}', args.digest)
              and re.fullmatch('[0-9a-f]{64}', args.inputs), 'Incomplete approval')
    run = check_run(api, args, pr)
    # PR workflows are evaluated on the proposed merge, while packaging uses HEAD.
    verify_inputs(api, args.sha, args.inputs)
    verify_inputs(api, pr['merge_commit_sha'] or '', args.inputs)
    check_jobs(api, args, pr['merge_commit_sha'])
    _, files, _ = p.load_candidate(api, run, 'sha256:' + args.digest, args.archive)
    notes = api.api(f'contents/{p.NOTES}?ref={args.sha}')
    p.require(notes['encoding'] == 'base64', 'Missing release notes')
    text = p.release_notes(base64.b64decode(notes['content']).decode('utf-8'))
    body = (f'Highlight preview for PR #{args.pr}\n\nHEAD: {args.sha}\n\n'
            f'Run: {args.run}/{args.attempt} · Archive: {args.archive} · SHA-256: {args.digest}\n\n{text}')

    def current():
        live = api.api(path)
        if not (p.current(live, args.repo, args.sha) and live['head']['ref'] == pr['head']['ref'] and
                live['base']['sha'] == pr['base']['sha'] and live['merge_commit_sha'] == pr['merge_commit_sha']):
            return False
        check_run(api, args, live)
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
    for name in ('sha', 'run', 'attempt', 'archive', 'digest', 'inputs'):
        approve.add_argument('--' + name, required=True, type=int if name in ('run', 'attempt', 'archive') else str)
    args = parser.parse_args(argv)
    try:
        print(reviewed_inputs(args.revision) if args.action == 'inputs' else reconcile(args))
    except (ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == '__main__':
    main()
