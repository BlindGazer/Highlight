"""Resolve the exact internal push build, independently of any PR or its text."""
from dataclasses import dataclass
from datetime import datetime, timezone
import time
from urllib.parse import quote

if __package__:
    from . import publish as p
else:
    import publish as p

WAIT_SECONDS = 3600
POLL_SECONDS = 30


@dataclass(frozen=True)
class Build:
    run: int
    attempt: int
    installer: int
    portable: int

    @property
    def ids(self):
        return dict(installer=self.installer, portable=self.portable)

    def links(self, repo, version):
        names = p.pr_names(version, self.run, self.attempt)
        ids = self.ids
        return '\n'.join(f'- [{label}]({p.artifact_url(repo, self.run, ids[kind])}) — ZIP `{names[kind]}.zip`'
                         for kind, label in (('installer', 'Установщик'), ('portable', 'Portable')))


def positive(value):
    return type(value) is int and value > 0


class RepositoryIdentity:
    """Pin the first available repository ID for one operation, including its rechecks."""
    def __init__(self):
        self.id = None

    def check(self, *values, message='Conflicting repository IDs'):
        for value in values:
            if value is not None:
                p.require(positive(value) and self.id in (None, value), message)
                self.id = value

    def check_pr(self, pr):
        for side in ('head', 'base'):
            self.check(((pr.get(side) or {}).get('repo') or {}).get('id'))

    def check_run(self, run):
        self.check(run['repository'].get('id'), run['head_repository'].get('id'))


def complete_list(api, path, field):
    """Read a per_page=100 endpoint, rejecting partial or shifting pages."""
    page = api.api(path)
    total = page['total_count']
    p.require(type(total) is int and total >= 0, f'Invalid {field} count')
    rows = []
    while True:
        items = page[field]
        p.require(isinstance(items, list) and len(items) == min(100, total - len(rows)),
                  f'Incomplete {field} list')
        rows.extend(items)
        if len(rows) == total:
            break
        page = api.api(f'{path}&page={len(rows) // 100 + 1}')
        p.require(page['total_count'] == total, f'Changed {field} list')
    p.require(all(positive(r['id']) for r in rows) and len({r['id'] for r in rows}) == total,
              f'Incomplete {field} list')
    return rows


def check_head(api, branch, sha):
    p.require(branch.startswith(('feature/', 'bugfix/')) and branch.split('/', 1)[1] and p.SHA.fullmatch(sha),
              'Expected a feature or bugfix branch and full SHA')
    ref = api.api('git/ref/heads/' + quote(branch))
    p.require(ref['ref'] == 'refs/heads/' + branch and ref['object']['type'] == 'commit' and
              ref['object']['sha'] == sha, 'Remote HEAD changed')


def push_key(row, repo, branch, sha):
    source = (row['event'], row['path'], row['head_branch'], row['head_sha'],
              row['repository']['full_name'], row['head_repository']['full_name'])
    p.require(all(isinstance(value, str) and value for value in source), 'Incomplete push source')
    if source != ('push', '.github/workflows/windows-exe.yml', branch, sha, repo, repo):
        return None
    key = row['run_number'], row['id'], row['run_attempt']
    p.require(all(map(positive, key)), 'Invalid push run or attempt')
    return key


def latest(api, repo, branch, sha, wait, identity):
    path = f'actions/runs?event=push&head_sha={sha}&per_page=100'
    deadline = time.monotonic() + WAIT_SECONDS
    pinned = None
    while True:
        check_head(api, branch, sha)
        runs = {}
        for row in complete_list(api, path, 'workflow_runs'):
            key = push_key(row, repo, branch, sha)
            if key:
                p.require(key[0] not in runs, 'Ambiguous push run number')
                runs[key[0]] = key, row
        # Never retreat to an earlier success if a rerun starts or disappears.
        key, row = runs[max(runs)] if runs else (None, None)
        remaining = deadline - time.monotonic()
        p.require(not wait or remaining >= 0, 'Timed out waiting for push build')
        p.require(not pinned or pinned == key, 'Push run or attempt changed while waiting')
        if row:
            identity.check_run(row)
            pinned = key
            if row['status'] == 'completed':
                p.require(row['conclusion'] == 'success', f"Push build unsuccessful: {row['conclusion']}")
                return key
            p.require(row['status'] in ('queued', 'in_progress', 'requested', 'waiting', 'pending') and
                      row['conclusion'] is None, 'Unexpected push build state')
        p.require(wait, 'Push build in progress' if row else 'No matching push build')
        p.require(remaining >= POLL_SECONDS, 'Timed out waiting for push build')
        time.sleep(POLL_SECONDS)


def check_jobs(api, run, attempt, sha):
    path = f'actions/runs/{run}/attempts/{attempt}/jobs?per_page=100'
    jobs = complete_list(api, path, 'jobs')
    # The PR-only job may appear as skipped on a push.
    p.require(sum(j['name'] == 'check' for j in jobs) == 1 and all(
        positive(j['run_id']) and j['run_id'] == run and positive(j['run_attempt']) and j['run_attempt'] == attempt and
        j['head_sha'] == sha and j['status'] == 'completed' and
        j['conclusion'] == ('success' if j['name'] == 'check' else 'skipped')
        for j in jobs), 'Expected one successful push job: check')


def check_artifact(row, kind, run, attempt, branch, sha, identity):
    # The endpoint is run-scoped. Check any additional provenance returned by GitHub.
    source = row.get('workflow_run')
    if source is not None:
        message = f'Artifact identity changed: {kind}'
        p.require(isinstance(source, dict), message)
        identity.check(source.get('repository_id'), source.get('head_repository_id'),
                       message=message + ' (conflicting repository IDs)')
        expected = dict(id=run, run_attempt=attempt, head_sha=sha, head_branch=branch)
        p.require(all(type(source[k]) is type(v) and source[k] == v
                      for k, v in expected.items() if k in source), message)
    expires = datetime.fromisoformat(row['expires_at'])
    p.require(row['expired'] is False and expires.tzinfo and expires > datetime.now(timezone.utc),
              f'Expired artifact: {kind}')


def downloads(api, run, attempt, branch, sha, version, identity):
    rows = complete_list(api, f'actions/runs/{run}/artifacts?per_page=100', 'artifacts')
    names = p.pr_names(version, run, attempt)
    selected = {}
    for kind in p.pr_exes(version):
        matches = [r for r in rows if r['name'] == names[kind]]
        p.require(len(matches) == 1, f'Missing unique live artifact: {kind}')
        selected[kind] = matches[0]
        check_artifact(matches[0], kind, run, attempt, branch, sha, identity)
    # A rerun leaves the immutable ZIPs from earlier attempts on this same endpoint.
    stems = {names[k].rsplit('-a', 1)[0] for k in selected}
    for row in rows:
        p.require(isinstance(row['name'], str), 'Invalid push artifact name')
        stem, _, number = row['name'].rpartition('-a')
        p.require(stem in stems and number.isdecimal() and 0 < int(number) <= attempt and
                  str(int(number)) == number, 'Unexpected push artifact')
    return selected


def resolve(api, repo, branch, sha, version, *, wait=False, download=True, expected=None, identity=None):
    identity = identity or RepositoryIdentity()
    key = latest(api, repo, branch, sha, wait, identity)
    _, run, attempt = key
    detail = api.api(f'actions/runs/{run}')
    p.require(push_key(detail, repo, branch, sha) == key and detail['status'] == 'completed' and
              detail['conclusion'] == 'success', 'Push producer or attempt changed')
    identity.check_run(detail)
    check_jobs(api, run, attempt, sha)
    rows = downloads(api, run, attempt, branch, sha, version, identity)
    build = Build(run, attempt, **{k: row['id'] for k, row in rows.items()})
    p.require(expected is None or expected == build, 'Build identity or attempt changed since approval')
    files = {}
    if download:
        for kind, name in p.pr_exes(version).items():
            row = rows[kind]
            blob = api.raw(f"actions/artifacts/{row['id']}/zip")
            if row.get('digest') is not None:
                p.require(row['digest'] == 'sha256:' + p.digest(blob), f'Artifact digest changed: {kind}')
            files[name] = p.pr_member(blob, name, 512 * 1024**2)
    check_head(api, branch, sha)
    return build, files
