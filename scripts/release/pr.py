"""Preview a feature PR locally; only the owner runs --create after pushing."""
import argparse
import re
import subprocess
from urllib.parse import urlencode

if __package__:
    from . import candidate as c, publish as p
    from .version import ROOT, FILES, checked_version
else:
    import candidate as c
    import publish as p
    from version import ROOT, FILES, checked_version


BEGIN = '<!-- highlight:candidate:start -->'
END = '<!-- highlight:candidate:end -->'
BADGE = ('[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)]'
         '(https://github.com/deepseek-ai/deepseek-harness)')
PREVIEW = 'Ссылки появятся при создании PR. / Download links are added on creation.'


def description(sha, version, notes, history, links=None):
    p.require(p.SHA.fullmatch(sha) and p.VERSION.fullmatch(version), 'Invalid PR revision')
    p.require(history.strip() and not any(m in text for m in (BEGIN, END) for text in (notes, history)),
              'Missing history or reserved PR marker in release text')
    history = history.replace('\r\n', '\n').rstrip('\n')
    status = p.download_status(links) if links else PREVIEW
    return (p.opening_header(sha, version, status) +
            f'# Текущие изменения / Current changes\n\n{p.release_notes(notes)}\n\n'
            f'---\n\n**История / Changelog · CHANGELOG.md**\n\n{history}\n\n{END}\n\n{BADGE}')


def origin_repo(url):
    match = re.fullmatch(r'(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)'
                         r'([A-Za-z0-9-]+/[A-Za-z0-9_.-]+?)(?:\.git)?/?', url)
    p.require(match and match[1].split('/')[1] not in ('.', '..'), 'Expected a github.com origin')
    return match[1]


def check_request(branch, title):
    p.require(re.fullmatch(r'(feature|bugfix)/.+', branch) and title.strip(),
              'Expected a feature/ or bugfix/ branch and a nonempty title')


def request_once(api, query, repo, branch, title, body):
    command = ['gh', 'pr', 'create', '--repo', f'github.com/{repo}', '--draft', '--base', 'main',
               '--head', branch, '--title', title, '--body-file', '-']
    prefix = f'https://github.com/{repo}/pull/'
    url = ''
    try:
        result = subprocess.run(command, input=body.encode('utf-8'), cwd=ROOT, stdout=subprocess.PIPE, timeout=120)
        url = result.stdout.decode('utf-8', errors='replace').strip()
        match = re.fullmatch(re.escape(prefix) + r'([1-9][0-9]*)', url)
        if result.returncode == 0 and match:
            return int(match[1])
        reason = f'gh exited with {result.returncode} without a verified PR URL'
    except (OSError, subprocess.SubprocessError, KeyboardInterrupt) as exc:
        reason = f'gh interrupted: {exc}'

    # A failed or interrupted client may already have created the PR. Only read back;
    # never repeat the write or follow an untrusted URL from the CLI.
    rows = api.api(query)
    p.require(isinstance(rows, list) and len(rows) == 1, f'{reason}; no unique open PR found')
    number = rows[0]['number']
    p.require(c.positive(number) and (not url or url == prefix + str(number)),
              'Cannot reconcile gh output with the open PR')
    return number


def create(api, repo, branch, sha, version, notes, history, title):
    """Return the live PR only after checking what GitHub stored and the source again."""
    phase = 'PR not created'
    try:
        check_request(branch, title)
        # Verify both EXEs, but keep only their immutable build identity.
        identity = c.RepositoryIdentity()
        build = c.resolve(api, repo, branch, sha, version, wait=True, identity=identity)[0]
        body = description(sha, version, notes, history, build.links(repo, version))
        query = 'pulls?' + urlencode(dict(state='open', head=f'{repo.split("/")[0]}:{branch}', base='main'))
        existing = api.api(query)
        p.require(isinstance(existing, list), 'Cannot check for existing PRs')
        p.require(not existing, 'An open PR already exists for this branch into main')

        def recheck():
            current, _ = c.resolve(api, repo, branch, sha, version, download=False, identity=identity)
            p.require(current == build, 'Build run, attempt or download IDs changed')

        recheck()
        phase = 'PR creation uncertain; check GitHub before retrying; publication not authorized'
        number = request_once(api, query, repo, branch, title, body)
        phase = f'PR #{number} already created; publication not authorized'
        recheck()
        pr = api.api(f'pulls/{number}')
        p.require(c.positive(pr['number']) and pr['number'] == number and p.current(pr, repo, sha)
                  and pr['head']['ref'] == branch and pr['base']['repo']['full_name'] == repo,
                  'Unexpected PR, state, repository, branch, base or HEAD')
        identity.check_pr(pr)
        p.require((pr['body'] or '').replace('\r\n', '\n').rstrip('\n') == body,
                  'PR description or download links changed')
        return pr
    except Exception as exc:
        raise ValueError(f'{phase}: {exc}') from exc


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument('--title', required=True)
    parser.add_argument('--create', action='store_true', help='Open the draft PR on GitHub (owner operation)')
    args = parser.parse_args()

    def git(*parts):
        return subprocess.check_output(['git', *parts], cwd=ROOT).decode('utf-8').rstrip('\r\n')

    try:
        branch = git('branch', '--show-current')
        check_request(branch, args.title)
        sha = git('rev-parse', 'HEAD')

        def at_head(path):
            return git('show', f'{sha}:{path}')

        notes = at_head(p.NOTES)
        p.require(p.release_notes(notes) == p.release_notes((ROOT / p.NOTES).read_text(encoding='utf-8')),
                  'Commit the current release notes before preparing the PR')
        version = checked_version([at_head(name) for name in FILES])
        history = at_head('CHANGELOG.md')
        if not args.create:
            print(f'Draft: {branch} -> main\n{args.title}\n\n{description(sha, version, notes, history)}')
            return
        repo = origin_repo(git('remote', 'get-url', 'origin'))
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        parser.error(f'PR not created: {exc}')

    try:
        pr = create(p.GitHub(repo), repo, branch, sha, version, notes, history, args.title)
    except ValueError as exc:
        parser.error(str(exc))
    print(f'https://github.com/{repo}/pull/{pr["number"]}')


if __name__ == '__main__':
    main()
