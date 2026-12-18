"""Offline model of Inno events and the candidate's process guards.

Use the call order in the recipe. Fake the Win32 answers at those boundaries;
the Rust tests separately exercise the real host's drawing and retry logic.
"""
from dataclasses import dataclass, field
import operator
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
SETUP = (ROOT / 'packaging/Highlight.iss').read_text(encoding='utf-8-sig')
RUNNING = (ROOT / 'packaging/includes/RunningHighlight.iss').read_text(encoding='utf-8-sig')
REGISTRY = (ROOT / 'packaging/includes/RemovalRegistration.iss').read_text(encoding='utf-8-sig')
HOST = (ROOT / 'src/platform/windows/uninstall.rs').read_text(encoding='utf-8')
UNINSTALL = r'C:\My App\unins000.exe'


def plan(recipe):
    # Bind the two real events to the modeled operations. An unfamiliar event
    # or missing step must fail the test rather than disappear from the model.
    init = recipe.split('function InitializeUninstall()', 1)[1].split('procedure PrepareConfirmedRemoval()', 1)[0]
    events = recipe.split('procedure CurUninstallStepChanged(', 1)[1]
    for step, action in [('usAppMutexCheck', 'PrepareConfirmedRemoval'), ('usUninstall', 'DeleteVerifiedFiles')]:
        if f'if Step = {step} then {action}();' not in events:
            raise AssertionError(step)
    if 'if Step = usPostUninstall then ReleaseUninstaller();' not in events or 'Abort();' not in events:
        raise AssertionError('registration or failure route')
    phases = recipe.split('procedure PrepareConfirmedRemoval()', 1)[1].split('procedure CurUninstallStepChanged(', 1)[0]
    calls = (r'GuardUninstaller\(\)|ReleaseUninstaller\(\)|VerifyRemovalFiles\(\w+\)|'
             r'ScanRunning\(\w+\)|RequestRunning\(\d+\)|WaitRunning\(\)|'
             r'StageRegistrationRemoval\(Tx\)|DisposeNative\(Handles\[I\], 4, Yes, 1\)|CommitRemovalTx\(Tx\)|ReleaseHandles\(\)')
    return re.findall(calls, init.split('except')[0]) + ['consent'] + re.findall(calls, phases)


@dataclass
class Process:
    pid: int
    image: str = 'installed'
    session: str = 'own'
    marks: list = field(default_factory=list)
    alive: bool = True
    file_id: tuple = (1, 2, 3)


class Refused(Exception):
    pass


def condition(expr, answers):
    """Only the flat Pascal comparisons below; reject unfamiliar syntax, never eval."""
    expr = ' '.join(expr.split())
    for sep, combine in [(' or ', any), (' and ', all)]:
        if sep in expr:
            return combine([condition(part, answers) for part in expr.split(sep)])
    if expr.startswith('(') and expr.endswith(')'):
        expr = expr[1:-1]
    if expr.startswith('not '):
        return not condition(expr[4:], answers)
    for op, compare in [(' <> ', operator.ne), (' = ', operator.eq), (' > ', operator.gt)]:
        if op in expr:
            a, b = expr.split(op)
            return compare(condition(a, answers), condition(b, answers))
    if expr.isdecimal():
        return int(expr)
    return {**answers, 'True': True, 'False': False}[expr]


def owned(source, proc):
    if proc.image.casefold() != 'installed':
        return False
    same = source.split('function SameRunningFile(', 1)[1].split('end;', 1)[0]
    expr = same.split('Result := ', 1)[1].split(';', 1)[0]
    fields = ('Volume', 'LowPart', 'HighPart')
    return condition(expr, {f'{side}.{field}': value for side, values in
                            [('A', (1, 2, 3)), ('B', proc.file_id)] for field, value in zip(fields, values)})


def guards(body, answers):
    for expr, action in re.findall(r'\bif (.*?) then (exit|RaiseException|RunningUnknown)', body, re.S):
        if condition(expr, answers):
            if action == 'exit':
                return False
            raise Refused
    return True


def inspect_process(source, proc, final, fault):
    # Model a live, opened process; execute the filters between wait and host lookup.
    body = source.split('procedure InspectRunning(', 1)[1].split('FindRunningHost(Pid)', 1)[0]
    return guards(body.split('end;', 1)[1], {
        'RunningOwned(H)': owned(source, proc), 'MustBeGone': final,
        'RunningTimes(H, Created, Stopped, Kernel, UserTime)': 1,
        'Created': 11 if fault == 'reused' else 9, 'BeforeSnapshot': 10,
        'RunningPid(H)': proc.pid, 'Pid': proc.pid, 'RunningSessionId(Pid, Session)': 1,
        'Session': proc.session, 'RunningSession': 'own',
    })


def check_target(source, proc, fault):
    body = source.split('FindRunningHost(Target.Pid);', 1)[1].split('Reply :=', 1)[0]
    guards(body, {'FoundHost': 42 if fault == 'host changed' else 41, 'Target.Host': 41,
                  'FoundThread': 8, 'Target.Tid': 8, 'Target.Pid': proc.pid,
                  'RunningPid(Target.ProcessHandle)': proc.pid + int(fault == 'pid changed'),
                  'RunningOwned(Target.ProcessHandle)': owned(source, proc) and fault != 'image changed',
                  'RunningWait(Target.ProcessHandle, 0)': 258})


def guard_uninstaller(recipe, locked):
    body = recipe.split('procedure GuardUninstaller();', 1)[1].split('end;', 1)[0]
    call = re.search(r"H := OpenFileNative\(ExpandConstant\('([^']+)'\), \$([0-9A-F]+), (\d+), 0, 3, \$00200000, 0\);", body)
    path, access, share = call.groups()
    # A reader of the installed EXE shares only READ. The mapped first phase
    # alone does not conflict. The later Inno DeleteFile needs SHARE_DELETE.
    conflict = locked and path == '{uninstallexe}' and (int(access, 16) & 0x10000 or not int(share) & 1)
    guard = ' '.join(body.split('UninstallerGuard := H;', 1)[0].split())
    guards(guard, {'H': -1 if conflict else 42, 'THandle(-1)': -1})
    if not int(share) & 4:
        raise AssertionError('guard prevents Inno self-removal')


def check_reply(source, reply):
    branches = source.split('case Reply of', 1)[1].split('else', 1)[0]
    actions = dict(re.findall(r'(\d+): (\w+)\(', branches))
    if actions[str(reply)] == 'RaiseException':
        raise Refused
    if actions[str(reply)] != 'Log':
        raise AssertionError('unknown reply handler')


def exercise(route, processes, *, consent=True, fault='', steps=None, source=None, recipe=None):
    if source is None:
        source = RUNNING
    if recipe is None:
        recipe = SETUP
    command = {'direct': UNINSTALL, 'registered': f'"{UNINSTALL}"'}[route]
    if command.strip('"') != UNINSTALL:
        raise AssertionError('wrong uninstaller')
    targets, log = [], []
    try:
        for step in steps if steps is not None else plan(recipe):
            if step == 'VerifyRemovalFiles(False)':
                log.append('read')
                if fault == 'foreign file':
                    raise Refused
            elif step == 'consent':
                if not consent:
                    raise Refused
                log.append('yes')
            elif step == 'GuardUninstaller()':
                guard_uninstaller(recipe, fault == 'uninstaller locked')
                log.append('guard')
            elif step == 'ScanRunning(False)':
                targets = [p for p in processes if p.alive and inspect_process(source, p, False, fault)]
                if fault == 'unknown host':
                    raise Refused
            elif step in ('RequestRunning(0)', 'RequestRunning(1)'):
                commit = step == 'RequestRunning(1)'
                for p in targets:
                    check_target(source, p, fault if commit else '')
                    log.append(('quit' if commit else 'probe', p.pid))
                    if commit and fault == 'new stroke' and p is targets[-1]:
                        p.marks.append('first')
                    if fault == 'unsafe reset':
                        p.marks.clear()
                    if fault == 'no reply':
                        raise Refused
                    check_reply(source, 2 if p.marks else 3 if fault == 'busy' else 1)
            elif step == 'WaitRunning()':
                for p in targets:
                    if ('quit', p.pid) not in log or (fault == 'timeout' and p == targets[-1]):
                        raise Refused
                    p.alive = False
                    if fault == 'bad exit':
                        raise Refused
                    log.append(('exit', p.pid))
            elif step == 'VerifyRemovalFiles(True)':
                log.append('exclusive')
                if fault in ('file changed', 'locked'):
                    raise Refused
            elif step == 'ScanRunning(True)':
                for p in processes + ([Process(50)] if fault == 'restart' else []):
                    if p.alive:
                        inspect_process(source, p, True, fault)
                log.append('rescan')
            elif step == 'StageRegistrationRemoval(Tx)':
                if fault in ('denied', 'value failure', 'key failure'):
                    raise Refused
                log.append('staged')
            elif step.startswith('DisposeNative'):
                log.append('mark')
                if fault == 'disposition':
                    log.append('undo')
                    raise Refused
            elif step == 'CommitRemovalTx(Tx)':
                if fault == 'commit':
                    log.append('undo')
                    raise Refused
                log.append('unregister')
            elif step == 'ReleaseHandles()':
                log.append('delete')
            else:
                raise AssertionError(step)
    except Refused:
        log.append('stop')
    return log


class Removal(unittest.TestCase):
    routes = ('direct', 'registered')

    def test_recipe_and_host_contract(self):
        self.assertIn("PutText('UninstallString','\"'+ExpandConstant('{uninstallexe}')+'\"')", SETUP)
        self.assertIn('WM_APP + 17;', HOST)
        self.assertIn('RunningSend(Target.Host, $8011, Target.Pid, Phase, 3, 2000, Reply)', RUNNING)
        self.assertNotIn('TerminateProcess', RUNNING + SETUP)
        self.assertIn('RunningWait(H, 5000) <> 0', RUNNING)
        self.assertIn('not Eq(Receipts[I], Actual)', SETUP)
        self.assertIn('if ForDelete then begin A:=A or $10000;Share:=0;end', SETUP)
        self.assertIn('if not Eq(Path, Owned(0)) then exit;', RUNNING)
        self.assertIn('Result := SameRunningFile(RunningId(Handles[0]), RunningId(Image));', RUNNING)
        self.assertIn('if RunningFileInfo(H, 18, Result, 24) = 0 then RunningUnknown();', RUNNING)
        self.assertIn('if not SameRunningFile(InstalledImage, RunningId(Handles[0])) then RunningUnknown();', SETUP)

    def test_registration_is_reversible_until_commit(self):
        self.assertIn('if OpenRemovalKey(-2147483647, Key, 0, $10103, H, Tx, 0) <> 0 then RegistrationFailure()', REGISTRY)
        self.assertIn('if RegDropHeld(H, Name) <> 0 then RegistrationFailure()', REGISTRY)
        self.assertIn('if (Subkeys = 0) and (Values = 0) then', REGISTRY)
        self.assertIn('if DeleteRemovalKey(-2147483647, Key, $100, 0, Tx, 0) <> 0 then RegistrationFailure()', REGISTRY)
        self.assertEqual(set(re.findall(r"RemoveOwnedValue\(H, '([A-Za-z]+)'", REGISTRY)),
                         set(re.findall(r"Put(?:Text|Number)\('([A-Za-z]+)'", SETUP)))
        self.assertRegex(SETUP, r'if CommitRemovalTx\(Tx\) = 0 then RegistrationFailure\(\);\s+except')
        self.assertRegex(SETUP, r'for I := 0 to Marked - 1 do\s+if DisposeNative\(Handles\[I\], 4, No, 1\) = 0')
        for route in self.routes:
            for fault in ('denied', 'value failure', 'key failure', 'disposition', 'commit'):
                log = exercise(route, [], fault=fault)
                self.assertEqual(log[-1], 'stop')
                self.assertTrue({'delete', 'unregister'}.isdisjoint(log))
                self.assertEqual('mark' in log, fault in ('disposition', 'commit'))
                self.assertEqual('mark' in log, 'undo' in log)
                self.assertEqual(exercise(route, [])[-2:], ['unregister', 'delete'])

    def test_empty_cancel_and_multiple(self):
        for route in self.routes:
            for count in (0, 1, 2):
                own = [Process(i + 1) for i in range(count)]
                foreign = Process(7, image='other directory')
                collisions = [Process(8 + i, image='INSTALLED', file_id=key) for i, key in
                              enumerate([(9, 2, 3), (1, 9, 3), (1, 2, 9)])]
                all_procs = own + [foreign] + collisions
                self.assertEqual(exercise(route, all_procs, consent=False), ['read', 'stop'])
                self.assertTrue(all(p.alive for p in all_procs))
                events = [(action, p.pid) for action in ('probe', 'quit', 'exit') for p in own]
                self.assertEqual(exercise(route, all_procs), ['read', 'yes', 'guard', *events, 'exclusive', 'rescan',
                                                              'staged', 'mark', 'unregister', 'delete'])
                self.assertTrue(all(p.alive for p in [foreign] + collisions))

    def test_installed_uninstaller_locked_after_dialog(self):
        self.assertIn('UninstallerGuard := H;', SETUP)
        self.assertIn("OpenFileNative(ExpandConstant('{uninstallexe}'), $10080, 4,", SETUP)
        self.assertIn('if UninstallerGuard <> 0 then CloseNative(UninstallerGuard);', SETUP)
        self.assertRegex(SETUP, r'procedure DeinitializeUninstall\(\);\s+begin\s+ReleaseUninstaller\(\);')
        for route in self.routes:
            proc = Process(1)
            self.assertEqual(exercise(route, [proc], fault='uninstaller locked'), ['read', 'yes', 'stop'])
            self.assertTrue(proc.alive)
            self.assertEqual(exercise(route, [proc])[-2:], ['unregister', 'delete'])
            for mutant in [SETUP.replace('  GuardUninstaller();', ''),
                           SETUP.replace("ExpandConstant('{uninstallexe}'), $10080", "ExpandConstant('{srcexe}'), $10080"),
                           SETUP.replace('$10080, 4, 0, 3', '$80, 7, 0, 3')]:
                self.assertEqual(exercise(route, [], fault='uninstaller locked', recipe=mutant)[-1], 'delete')

    def test_faults_stop_before_deletion_and_allow_retry(self):
        for route in self.routes:
            for fault in ('foreign file', 'other session', 'unknown host', 'pid changed', 'host changed',
                          'busy', 'no reply', 'timeout', 'bad exit', 'file changed', 'locked', 'restart',
                          'image changed', 'reused'):
                with self.subTest(route=route, fault=fault):
                    pair = [Process(1), Process(2)]
                    if fault == 'other session':
                        pair[1].session = 'other'
                    log = exercise(route, pair, fault=fault)
                    self.assertEqual(log[-1], 'stop')
                    self.assertTrue({'mark', 'delete', 'unregister'}.isdisjoint(log))
                    if fault == 'timeout':
                        self.assertEqual([p.alive for p in pair], [False, True])
                    if fault in ('other session', 'unknown host', 'pid changed', 'host changed'):
                        self.assertNotIn(('quit', 1), log)
                    pair[1].session = 'own'
                    self.assertEqual(exercise(route, pair)[-2:], ['unregister', 'delete'])

    def test_guard_mutations_expose_unsafe_progress(self):
        for guard, fault in [('Session <> RunningSession', 'other session'),
                             ('RunningPid(Target.ProcessHandle) <> Target.Pid', 'pid changed'),
                             ('not RunningOwned(Target.ProcessHandle)', 'image changed'),
                             ('Created > BeforeSnapshot', 'reused'), ('MustBeGone then', 'restart')]:
            mutant = RUNNING.replace(guard, 'False then' if fault == 'restart' else 'False')
            for route in self.routes:
                for source, expected in [(RUNNING, 'stop'), (mutant, 'delete')]:
                    p = Process(1, session='other' if fault == 'other session' else 'own')
                    self.assertEqual(exercise(route, [p], fault=fault, source=source)[-1], expected, guard)

    def check_preserved(self, route, fault, source=None):
        drawing = Process(2, marks=[] if fault == 'new stroke' else ['first'])
        log = exercise(route, [Process(1), drawing], fault=fault, source=source)
        self.assertTrue(drawing.alive)
        self.assertEqual(log[-1], 'stop')
        self.assertNotIn('delete', log)
        if fault != 'new stroke':
            self.assertNotIn(('quit', 1), log)
        drawing.marks.append('second')
        drawing.marks.pop()
        self.assertEqual(drawing.marks, ['first'])
        saved = drawing.marks.copy()
        drawing.marks.clear()  # explicit save and end of session, not uninstall
        self.assertEqual(exercise(route, [drawing])[-2:], ['unregister', 'delete'])
        self.assertEqual(saved, ['first'])

    def test_work_survives_and_negative_controls_are_detected(self):
        for route in self.routes:
            self.check_preserved(route, '')
            self.check_preserved(route, 'new stroke')
            with self.assertRaises(AssertionError):
                self.check_preserved(route, '', RUNNING.replace('2: RaiseException(', '2: Log('))
            with self.assertRaises(AssertionError):
                self.check_preserved(route, 'unsafe reset')
            early = plan(SETUP)
            early.insert(early.index('WaitRunning()'), early.pop())
            log = exercise(route, [Process(1), Process(2)], steps=early, fault='timeout')
            with self.assertRaises(AssertionError):
                self.assertTrue({'delete', 'unregister'}.isdisjoint(log))


if __name__ == '__main__':
    unittest.main()
