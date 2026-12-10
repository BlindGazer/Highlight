"""Check or update the Highlight package version (Python 3.11+)."""

import argparse
from pathlib import Path
import re
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
FILES = ('Cargo.toml', 'Cargo.lock')
NUMBER = r'(0|[1-9][0-9]*)'
IDS = r'[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*'
SEMVER = re.compile(rf'{NUMBER}\.{NUMBER}\.{NUMBER}(?:-({IDS}))?(?:\+{IDS})?')


def precedence(version):
    match = SEMVER.fullmatch(version) if isinstance(version, str) else None
    if not match:
        raise ValueError(f'invalid SemVer: {version!r}')
    pre = match[4]
    parts = []
    for item in pre.split('.') if pre else ():
        if item.isdigit() and len(item) > 1 and item.startswith('0'):
            raise ValueError(f'leading zero in prerelease: {version}')
        parts.append((0, int(item)) if item.isdigit() else (1, item))
    return tuple(map(int, match.groups()[:3])), pre is None, tuple(parts)


def package(doc, lock):
    rows = doc.get('package') if lock else [doc.get('package')]
    if not isinstance(rows, list):
        raise ValueError('missing Cargo.lock package list')
    local = [row for row in rows if isinstance(row, dict) and row.get('name') == 'highlight'
             and 'source' not in row]
    if len(local) != 1 or 'version' not in local[0]:
        raise ValueError('expected exactly one local highlight package with a version')
    return local[0]


def checked_version(texts):
    versions = [package(tomllib.loads(text), lock)['version'] for lock, text in enumerate(texts)]
    if versions[0] != versions[1]:
        raise ValueError(f'Cargo.toml and Cargo.lock disagree: {versions!r}')
    precedence(versions[0])
    if '+' in versions[0]:
        raise ValueError('Windows release versions must not contain SemVer build metadata')
    return versions[0]


def bump(current, target):
    core, _, _ = precedence(current)
    if target in ('major', 'minor', 'patch'):
        index = ('major', 'minor', 'patch').index(target)
        numbers = list(core)
        numbers[index] += 1
        numbers[index + 1:] = [0] * (2 - index)
        target = '.'.join(map(str, numbers))
    if '+' in target:
        raise ValueError('Windows release versions must not contain SemVer build metadata')
    if precedence(target) <= precedence(current):
        raise ValueError(f'{target} must be newer than {current}')
    return target


def replace_version(text, lock, target):
    expected = tomllib.loads(text)
    row = package(expected, lock)
    old = row['version']
    row['version'] = target
    header = r'\[\[package\]\]' if lock else r'\[package\]'
    section = rf'(?m)^[ \t]*{header}[ \t]*(?:#[^\n]*)?\r?\n(?P<body>(?s:.*?))(?=^[ \t]*\[|\Z)'
    field = rf'''(?m)^([ \t]*version[ \t]*=[ \t]*)(["']){re.escape(old)}\2(?=[ \t]*(?:#[^\n]*)?\r?$)'''
    for block in re.finditer(section, text):
        body = block['body']
        if not re.search(r'''(?m)^[ \t]*name[ \t]*=[ \t]*(["'])highlight\1[ \t]*(?:#[^\n]*)?\r?$''', body):
            continue
        for match in re.finditer(field, body):
            start = block.start('body') + match.end(2)
            candidate = text[:start] + target + text[start + len(old):]
            if tomllib.loads(candidate) == expected:
                return candidate
    raise ValueError('cannot safely locate the highlight version field')


def base_version(ref):
    def git(*args):
        return subprocess.check_output(['git', *args], cwd=ROOT).decode('utf-8')
    commit = git('rev-parse', '--verify', '--end-of-options', ref + '^{commit}').strip()
    return checked_version([git('show', f'{commit}:{name}') for name in FILES])


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('check').add_argument('--base', metavar='REF')
    commands.add_parser('bump').add_argument('target', metavar='major|minor|patch|SEMVER')
    args = parser.parse_args(argv)
    try:
        paths = [ROOT / name for name in FILES]
        texts = [path.read_bytes().decode('utf-8') for path in paths]
        version = checked_version(texts)
        if args.command == 'check' and args.base is not None:
            base = base_version(args.base)
            if precedence(version) < precedence(base):
                raise ValueError(f'version regressed from {base} to {version}')
        elif args.command == 'bump':
            version = bump(version, args.target)
            changed = [replace_version(text, lock, version) for lock, text in enumerate(texts)]
            for path, text in zip(paths, changed):
                path.write_bytes(text.encode('utf-8'))
    except (ValueError, OSError, subprocess.CalledProcessError) as exc:
        parser.exit(1, f'version: {exc}\n')
    print(version)


if __name__ == '__main__':
    main()
