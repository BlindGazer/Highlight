"""Bind two existing push artifacts to a PR. No build, PR edit or release permissions."""
import json
import os
from pathlib import Path
import subprocess
import sys
import zipfile

if __package__:
    from . import candidate as c, publish as p
else:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import candidate as c
    import publish as p


def manifest(repo, number, branch, sha, version, build, run, attempt):
    names = p.pr_names(version, build.run, build.attempt)
    files = {key: dict(name=name, archive=names[key] + '.zip', id=build.ids[key])
             for key, name in p.pr_exes(version).items()}
    return dict(repo=repo, pr=number, base='main', branch=branch, commit=sha, version=version,
                build_run=build.run, build_attempt=build.attempt, run=run, attempt=attempt, files=files)


def matches(pr, repo, number, branch, sha):
    return (pr['number'] == number and p.current(pr, repo, sha) and pr['head']['ref'] == branch
            and pr['base']['repo']['full_name'] == repo)


def text_only(row, number, sha):
    # Only the workflow's reserved run-name identifies an edit, not the PR title.
    return (row.get('display_title') == f'Highlight / Text only PR #{number}' and
            row['event'] == 'pull_request' and row['head_sha'] == sha and
            [r['number'] for r in row['pull_requests']] == [number] and
            row['pull_requests'][0]['base']['ref'] == 'main' and
            row['conclusion'] in (None, 'skipped', 'success'))


def check_run(api, record, identity, *, active):
    """A binding must still be current both when reporting it and when publishing."""
    run_id, number, sha = record['run'], record['pr'], record['commit']
    repo, branch = record['repo'], record['branch']
    run = api.api(f'actions/runs/{run_id}')
    state = ('in_progress', None) if active else ('completed', 'success')
    p.require(run['id'] == run_id and run['run_attempt'] == record['attempt'] and
              run['event'] == 'pull_request' and run['path'] == '.github/workflows/windows-exe.yml' and
              run['repository']['full_name'] == run['head_repository']['full_name'] == repo and
              run['head_branch'] == branch and run['head_sha'] == sha and
              (run['status'], run['conclusion']) == state and c.positive(run['run_number']) and
              [r['number'] for r in run['pull_requests']] == [number] and
              run['pull_requests'][0]['base']['ref'] == 'main' and not text_only(run, number, sha),
              'Unexpected producer, PR or attempt')
    rows = c.complete_list(api, f'actions/runs?event=pull_request&head_sha={sha}&per_page=100', 'workflow_runs')
    selected = next((r for r in rows if r['id'] == run_id), None)
    p.require(selected, 'Incomplete run history')
    # A rerun retains its id and run number; history can already show its next attempt.
    p.require(all(selected[key] == run[key] for key in ('run_attempt', 'status', 'conclusion', 'run_number',
                  'event', 'path', 'head_sha', 'head_branch', 'pull_requests')) and
              selected['repository']['full_name'] == selected['head_repository']['full_name'] == repo and
              not text_only(selected, number, sha), 'Attempt changed in run history')
    for row in rows:
        if (row['id'] != run_id and row['path'] == run['path'] and row['head_branch'] == branch and
                (row['head_repository'] or {}).get('full_name') == repo):
            p.require(row['run_number'] < run['run_number'] or text_only(row, number, sha), 'Newer run for this HEAD')
    for row in (run, selected):
        identity.check_run(row)
        identity.check_pr(row['pull_requests'][0])


def binding(api, event, env, version, *, confirm=False, identity=None):
    p.require(event['action'] in ('opened', 'reopened', 'synchronize', 'edited') and not p.is_text_edit(event),
              'Not a PR candidate event')
    pr = event['pull_request']
    repo, number = env['GITHUB_REPOSITORY'], event['number']
    branch, sha = pr['head']['ref'], pr['head']['sha']
    run, attempt = int(env['GITHUB_RUN_ID']), int(env['GITHUB_RUN_ATTEMPT'])
    p.require(matches(pr, repo, number, branch, sha), 'Unsupported PR or base')
    identity = identity or c.RepositoryIdentity()
    identity.check((event.get('repository') or {}).get('id'))
    identity.check_pr(pr)
    build, _ = c.resolve(api, repo, branch, sha, version, wait=not confirm, download=not confirm, identity=identity)
    live = api.api(f'pulls/{number}')
    p.require(matches(live, repo, number, branch, sha), 'PR changed during binding')
    identity.check_pr(live)
    if event['action'] == 'opened':
        # The description may disprove the match, but never selects the build.
        header = p.opening_header(sha, version, p.download_status(build.links(repo, version)))
        for item in (pr, live):
            body = (item.get('body') or '').replace('\r\n', '\n')
            p.require(body.startswith(header) and body.count(header) == 1,
                      'Opening links do not match the current build')
    return manifest(repo, number, branch, sha, version, build, run, attempt)


def check_manifest(api, expected, artifact_id, identity, *, download, active=False):
    run, attempt = expected['run'], expected['attempt']
    check_run(api, expected, identity, active=active)
    name = p.pr_names(expected['version'], run, attempt)['manifest']
    rows = c.complete_list(api, f'actions/runs/{run}/artifacts?per_page=100', 'artifacts')
    found = [r for r in rows if r['name'] == name or r['id'] == artifact_id]
    p.require(len(found) == 1, 'Missing unique live manifest')
    row = found[0]
    p.require(row['name'] == name and row['id'] == artifact_id, 'Manifest identity changed')
    c.check_artifact(row, 'manifest', run, attempt, expected['branch'], expected['commit'], identity)
    if download:
        blob = api.raw(f'actions/artifacts/{artifact_id}/zip')
        if row.get('digest') is not None:
            p.require(row['digest'] == 'sha256:' + p.digest(blob), 'Manifest digest changed')
        record = p.pr_member(blob, 'manifest.json', 64 * 1024)
        # Compare the producer's canonical serialization, including integer types and unique keys.
        p.require(record == encode(expected), 'Manifest does not match confirmed PR and push')


def confirm(api, event, env, version, record, artifact_id):
    identity = c.RepositoryIdentity()
    check_manifest(api, record, artifact_id, identity, download=True, active=True)
    p.require(binding(api, event, env, version, confirm=True, identity=identity) == record,
              'Build changed during binding')
    return summary(record, artifact_id)


def encode(record):
    return json.dumps(record, sort_keys=True).encode('utf-8')


def summary(record, manifest_id):
    repo, run, attempt = record['repo'], record['run'], record['attempt']
    build = record['build_run']
    lines = [f"PR #{record['pr']} · HEAD `{record['commit']}` · {record['version']}",
             f"Сборка {build} · попытка {record['build_attempt']} · тесты, сборка и упаковка: success",
             f"Привязка {run} · попытка {attempt}"]
    for key, label in [('installer', 'Установщик'), ('portable', 'Portable')]:
        file = record['files'][key]
        url = p.artifact_url(repo, build, file['id'])
        lines.append(f"[{label} · {file['archive']}]({url}) · ID {file['id']}")
    name = p.pr_names(record['version'], run, attempt)['manifest']
    lines.append(f'[Манифест · {name}.zip]({p.artifact_url(repo, run, manifest_id)}) · ID {manifest_id}')
    lines.append('Установку и запуск проверяет владелец вручную. Это не выпуск.')
    return '\n\n'.join(lines)


def main(mode, env):
    event = json.loads(Path(env['GITHUB_EVENT_PATH']).read_bytes())
    api = p.GitHub(env['GITHUB_REPOSITORY'])
    sha = event['pull_request']['head']['sha']
    p.require(p.git('rev-parse', 'HEAD').decode().strip() == sha, 'Wrong checkout for binding')
    path = p.ROOT / 'manifest.json'
    if mode == 'prepare':
        record = binding(api, event, env, p.cargo_version(sha))
        p.ROOT.mkdir(parents=True, exist_ok=True)
        path.write_bytes(encode(record))
        name = p.pr_names(record['version'], record['run'], record['attempt'])['manifest']
        with open(env['GITHUB_OUTPUT'], 'a', encoding='utf-8') as out:
            print(f'manifest_name={name}', file=out)
        return
    p.require(mode == 'confirm' and env.get('MANIFEST_ID'), 'Manifest upload not confirmed')
    artifact_id = int(env['MANIFEST_ID'])
    record = json.loads(path.read_bytes())
    p.require(artifact_id > 0 and all(f['id'] != artifact_id for f in record['files'].values()),
              'Invalid manifest ID')
    report = confirm(api, event, env, p.cargo_version(sha), record, artifact_id)
    with open(env['GITHUB_STEP_SUMMARY'], 'a', encoding='utf-8') as out:
        print(report, file=out)


if __name__ == '__main__':
    try:
        main(sys.argv[1], os.environ)
    except (ValueError, TypeError, KeyError, OSError, subprocess.SubprocessError, zipfile.BadZipFile) as error:
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a', encoding='utf-8') as out:
            print(f'Кандидат не подтверждён: {error}', file=out)
        sys.exit(1)
