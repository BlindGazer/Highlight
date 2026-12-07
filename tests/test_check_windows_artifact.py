import hashlib
import json
import stat
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile, ZipInfo


def pe_header(machine=0x8664, magic=0x20B, subsystem=2, flags=0x0022):
    data = bytearray(64 + 24 + 112)
    data[:2] = b'MZ'
    struct.pack_into('<I', data, 0x3C, 64)
    data[64:68] = b'PE\0\0'
    struct.pack_into('<H', data, 68, machine)
    struct.pack_into('<HH', data, 84, 112, flags)
    struct.pack_into('<H', data, 88, magic)
    struct.pack_into('<H', data, 88 + 68, subsystem)
    return bytes(data)


class CheckWindowsArtifactTest(unittest.TestCase):
    def test_cli_checks_revision_attempt_archive_and_contents(self):
        revision = 'b' * 40
        run = {
            'id': 19, 'head_sha': revision, 'path': '.github/workflows/windows-exe.yml',
            'status': 'completed', 'conclusion': 'success', 'run_attempt': 2,
            'repository': {'id': 99, 'full_name': 'BlindGazer/Highlight'},
        }
        artifact = {
            'name': f'highlight-windows-x64-{revision}-2', 'expired': False,
            'workflow_run': {'id': 19, 'repository_id': 99, 'head_sha': revision},
        }
        executable = pe_header()  # Header-only fixture; never run it.
        with tempfile.TemporaryDirectory(prefix='highlight-artifact-') as folder:
            root = Path(folder)
            run_json, artifact_json, archive = (root / p for p in ('run.json', 'artifact.json', 'delivery.zip'))

            def make_archive(extra=None, binary=executable, compression=ZIP_DEFLATED, entry=None):
                with ZipFile(archive, 'w', compression=compression) as package:
                    for name, contents in (('highlight.exe', binary), ('LICENSE.md', 'Example license')):
                        info = entry if entry is not None and entry.filename == name else name
                        package.writestr(info, contents)
                    if extra is not None:
                        package.writestr(extra, 'Unexpected entry')
                return hashlib.sha256(archive.read_bytes()).hexdigest()

            archive_hash = make_archive()
            artifact['digest'] = f'sha256:{archive_hash}'
            script = Path(__file__).with_name('check_windows_artifact.py')

            def execute(status, run_data=run, artifact_data=artifact, extra_args=()):
                run_json.write_text(json.dumps(run_data), encoding='utf-8-sig')
                artifact_json.write_text(json.dumps(artifact_data), encoding='utf-8')
                result = subprocess.run([sys.executable, str(script), revision, str(run_json),
                                         str(artifact_json), str(archive), *extra_args], capture_output=True,
                                        encoding='utf-8', check=False)
                self.assertEqual(result.returncode, status, (result.stdout, result.stderr))
                if status:
                    self.assertEqual(result.stdout, '')
                    self.assertIn('Поставка не подтверждена', result.stderr)
                    return result.stderr
                return json.loads(result.stdout)

            report = execute(0)
            self.assertEqual(report['run_id'], 19)
            self.assertEqual(report['run_attempt'], 2)
            self.assertEqual(report['zip_sha256'], archive_hash)
            self.assertEqual(report['exe_sha256'], hashlib.sha256(executable).hexdigest())
            self.assertNotIn('extracted_exe', report)

            extracted = root / 'Каталог с пробелами' / 'highlight.exe'
            extracted.parent.mkdir()
            options = ('--extracted-exe', str(extracted))
            execute(1, extra_args=options)  # Missing file.
            self.assertIn('нужен распакованный файл EXE',
                          execute(1, extra_args=('--extracted-exe', str(extracted.parent))))
            with ZipFile(archive) as package:
                extracted.write_bytes(package.read('highlight.exe'))
            self.assertEqual(execute(0, extra_args=options),
                             report | {'extracted_exe': str(extracted.resolve())})
            # The copied file still has a valid PE header but its bytes differ.
            extracted.write_bytes(executable + b'stale payload')
            self.assertIn('SHA-256 выбранного EXE не совпадает', execute(1, extra_args=options))

            for change in ({'head_sha': 'a' * 40}, {'path': '.github/workflows/other.yml'},
                           {'status': 'in_progress'}, {'conclusion': 'failure'},
                           {'run_attempt': 1}, {'run_attempt': True},
                           {'repository': {'id': 99, 'full_name': 'someone/Highlight'}}):
                with self.subTest(run=change):
                    execute(1, run | change)
            for change in ({'expired': True}, {'workflow_run': artifact['workflow_run'] | {'id': 20}},
                           {'workflow_run': artifact['workflow_run'] | {'repository_id': 20}},
                           {'digest': ''}):
                with self.subTest(artifact=change):
                    execute(1, artifact_data=artifact | change)
            # ZIP readers accept trailing bytes, but their hash differs from the recorded digest.
            with archive.open('ab') as stream:
                stream.write(b'changed')
            self.assertIn('SHA-256 скачанного ZIP', execute(1))
            # Even matching metadata cannot make an unexpected archive layout acceptable.
            wrong_hash = make_archive('../unexpected.txt')
            self.assertIn('Ожидаются только', execute(1, artifact_data=artifact | {'digest': f'sha256:{wrong_hash}'}))
            for binary, diagnostic in (
                (pe_header(machine=0x014C), 'x64, не DLL'),
                (pe_header(flags=0x2022), 'x64, не DLL'),
                (pe_header(magic=0x10B), 'формат PE32+'),
                (pe_header(subsystem=3), 'подсистему Windows GUI'),
                (executable[:-1], 'Неполный заголовок PE'),
                (b'ZZ' + executable[2:], 'заголовок MZ'),
                (executable[:64] + b'NOPE' + executable[68:], 'сигнатура PE'),
            ):
                with self.subTest(diagnostic=diagnostic):
                    digest = make_archive(binary=binary)
                    self.assertIn(diagnostic, execute(1, artifact_data=artifact | {'digest': f'sha256:{digest}'}))

            for name, system, attributes, accepted in (
                ('highlight.exe', 0, 0x20, True),  # DOS/Windows archive bit
                ('highlight.exe', 3, ((stat.S_IFREG | 0o755) << 16) | 0x20, True),
                ('highlight.exe', 3, ((stat.S_IFREG | 0o755) << 16) | 0x10, False),
                ('LICENSE.md', 3, 0o644 << 16, True),  # no Unix type specified
                ('highlight.exe', 0, 0x10, False),  # directory without trailing slash
                ('LICENSE.md', 3, (stat.S_IFDIR | 0o755) << 16, False),
                ('LICENSE.md', 3, (stat.S_IFLNK | 0o777) << 16, False),
                ('LICENSE.md', 19, (stat.S_IFLNK | 0o777) << 16, False),
                ('highlight.exe', 3, (stat.S_IFIFO | 0o644) << 16, False),
            ):
                with self.subTest(name=name, system=system, attributes=attributes):
                    entry = ZipInfo(name)
                    entry.create_system = system
                    entry.external_attr = attributes
                    digest = make_archive(entry=entry)
                    metadata = artifact | {'digest': f'sha256:{digest}'}
                    if accepted:
                        self.assertEqual(execute(0, artifact_data=metadata)['zip_sha256'], digest)
                    else:
                        self.assertIn('обычные файлы', execute(1, artifact_data=metadata))

            # Put the PE past ZipExtFile's read-ahead so parsing has to seek.
            distant_pe = bytearray(executable[:64] + bytes(8192 - 64) + executable[64:])
            struct.pack_into('<I', distant_pe, 0x3C, 8192)
            binary = bytes(distant_pe) + b'unique tail for CRC test'
            digest = make_archive(binary=binary, compression=ZIP_STORED)
            self.assertEqual(execute(0, artifact_data=artifact | {'digest': f'sha256:{digest}'})['exe_sha256'],
                             hashlib.sha256(binary).hexdigest())
            corrupted = archive.read_bytes().replace(b'unique tail for CRC test', b'Unique tail for CRC test')
            archive.write_bytes(corrupted)
            digest = hashlib.sha256(corrupted).hexdigest()
            self.assertIn('Bad CRC-32', execute(1, artifact_data=artifact | {'digest': f'sha256:{digest}'}))


if __name__ == '__main__':
    unittest.main()
