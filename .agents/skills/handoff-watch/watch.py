"""Read-only detector for a session-owned DSH job. Run from the project root."""
import argparse
import base64
import hashlib
import json
import re
import time
from pathlib import Path

root = Path('.agents/.handoff')
p = argparse.ArgumentParser()
p.add_argument('role', choices=('analyst', 'developer', 'requirements-reviewer', 'code-reviewer'))
p.add_argument('--feature')
p.add_argument('--baseline', help='URL-safe base64 of the reconciled snapshot JSON')
a = p.parse_args()
if a.role != 'analyst' and not re.fullmatch(r'[\w-]+', a.feature or '', re.ASCII):
    p.error('expected a single feature key')


def scope():
    if not root.is_dir():
        raise FileNotFoundError(root)
    if a.role == 'analyst':
        return [f for f in root.rglob('*') if f.is_file() and f.resolve().is_relative_to(root.resolve())]
    if a.role == 'developer':
        names = [f'{a.feature}/analyst-to-developer.md']
    else:
        k = a.role.split('-')[0]
        names = [f'{a.feature}/{k}-{s}.md' for s in ('review', 'response')]
        names += [f'{k}-review-role-{s}.md' for s in ('feedback', 'response')]
    return [root / n for n in names if (root / n).is_file() and (root / n).resolve().is_relative_to(root.resolve())]


def snapshot():
    result = {}
    for f in scope():
        try:
            result[f.relative_to(root).as_posix()] = hashlib.sha256(f.read_bytes()).hexdigest()
        except FileNotFoundError:
            continue
    return result


def incoming(n):
    if a.role == 'analyst':
        return Path(n).name not in ('requirements-response.md', 'analyst-to-developer.md') and not ('/' not in n and n.endswith('-role-response.md'))
    return a.role == 'developer' or n.endswith('response.md')


if a.baseline is None:
    raw = json.dumps(snapshot(), sort_keys=True, separators=(',', ':')).encode()
    print(raw.decode(), base64.urlsafe_b64encode(raw).decode(), sep='\n')
else:
    prev = json.loads(base64.urlsafe_b64decode(a.baseline))
    since = time.monotonic()
    while True:
        now = snapshot()
        changed = sorted(n for n in prev.keys() | now.keys() if prev.get(n) != now.get(n))
        if changed:
            since = time.monotonic()
            events = {n: now.get(n) for n in changed if incoming(n)}
            if events:
                print('HANDOFF', json.dumps(events, sort_keys=True))
                break
        prev = now
        quiet = time.monotonic() - since
        if quiet >= 1800:
            print('HANDOFF_IDLE')
            break
        time.sleep(min(60 if quiet < 300 else 300, 1800 - quiet))
