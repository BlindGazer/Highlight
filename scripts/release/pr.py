"""Prepare a feature PR locally; only the owner runs --create after pushing."""
import argparse
import subprocess

from publish import NOTES, release_notes
from version import ROOT


def pr_args(branch, title):
    if not branch.startswith(('feature/', 'bugfix/')) or not title.strip():
        raise ValueError('Expected a feature/ or bugfix/ branch and a nonempty title')
    return ['gh', 'pr', 'create', '--draft', '--base', 'main', '--head', branch,
            '--title', title, '--body-file', '-']


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--title', required=True)
    parser.add_argument('--create', action='store_true', help='Open the draft PR on GitHub (owner operation)')
    args = parser.parse_args()
    def git(*parts):
        return subprocess.check_output(['git', *parts], cwd=ROOT).decode('utf-8').strip()
    branch = git('branch', '--show-current')
    command = pr_args(branch, args.title)
    body = release_notes(git('show', 'HEAD:' + NOTES))
    if body != release_notes((ROOT / NOTES).read_text(encoding='utf-8')):
        parser.error('Commit the current release notes before preparing the PR')
    body += '\n\n[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)\n'
    if args.create:
        if git('ls-remote', '--heads', 'origin', 'refs/heads/' + branch).split()[:1] != [git('rev-parse', 'HEAD')]:
            parser.error('Push this exact commit to origin first')
        subprocess.run(command, input=body.encode('utf-8'), cwd=ROOT, check=True)
    else:
        print(f'Draft: {branch} -> main\n{args.title}\n\n{body}')


if __name__ == '__main__':
    main()
