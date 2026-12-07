"""Check saved GitHub Actions metadata against a local Windows EXE ZIP."""

import argparse
import hashlib
import json
import re
import stat
import struct
import sys
from pathlib import Path
from zipfile import BadZipFile, ZipFile
from zlib import error as ZlibError


REPOSITORY = "BlindGazer/Highlight"
WORKFLOW = ".github/workflows/windows-exe.yml"
FILES = {"highlight.exe", "LICENSE.md"}


def sha256(stream):
    digest = hashlib.sha256()
    for block in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(block)
    return digest.hexdigest()


def check_windows_gui_header(stream, size):
    def read_at(offset, count):
        if offset < 0 or offset + count > size:
            raise ValueError("Неполный заголовок PE в highlight.exe")
        stream.seek(offset)
        data = stream.read(count)
        if len(data) != count:
            raise ValueError("Неполный заголовок PE в highlight.exe")
        return data

    dos = read_at(0, 64)
    if dos[:2] != b"MZ":
        raise ValueError("В highlight.exe отсутствует заголовок MZ")
    pe_offset, = struct.unpack_from("<I", dos, 0x3C)
    if pe_offset < len(dos):
        raise ValueError("Некорректное смещение заголовка PE в highlight.exe")
    coff = read_at(pe_offset, 24)
    if coff[:4] != b"PE\0\0":
        raise ValueError("В highlight.exe отсутствует сигнатура PE")
    machine, = struct.unpack_from("<H", coff, 4)
    optional_size, flags = struct.unpack_from("<HH", coff, 20)
    if machine != 0x8664 or flags & 0x2002 != 0x0002:
        raise ValueError("highlight.exe должен быть исполняемым файлом x64, не DLL")
    if optional_size < 112:
        raise ValueError("Неполный дополнительный заголовок PE32+ в highlight.exe")
    optional = read_at(pe_offset + 24, optional_size)
    magic, = struct.unpack_from("<H", optional)
    subsystem, = struct.unpack_from("<H", optional, 68)
    if magic != 0x20B or subsystem != 2:
        raise ValueError("highlight.exe должен иметь формат PE32+ и подсистему Windows GUI")


def is_regular_zip_entry(entry):
    # The trailing slash and DOS directory bit are independent. Unix-origin
    # entries may also carry a file type in the high word; zero is unspecified.
    if entry.is_dir() or entry.external_attr & 0x10:
        return False
    if entry.create_system in (3, 19):  # Unix, macOS
        return stat.S_IFMT(entry.external_attr >> 16) in (0, stat.S_IFREG)
    return True


def check(revision, run, artifact, archive, extracted_exe=None):
    attempt = run.get("run_attempt")
    run_id = run.get("id")
    repository = run.get("repository")
    if (not isinstance(repository, dict) or repository.get("full_name") != REPOSITORY
            or type(repository.get("id")) is not int or repository["id"] < 1
            or run.get("head_sha") != revision or run.get("path") != WORKFLOW
            or run.get("status") != "completed" or run.get("conclusion") != "success"
            or type(attempt) is not int or attempt < 1
            or type(run_id) is not int or run_id < 1):
        raise ValueError("Запуск не подтверждает успешную сборку указанного SHA")
    name = f"highlight-windows-x64-{revision}-{attempt}"
    origin = artifact.get("workflow_run")
    if (artifact.get("name") != name or artifact.get("expired") is not False
            or not isinstance(origin, dict) or type(origin.get("id")) is not int
            or origin["id"] != run_id or type(origin.get("repository_id")) is not int
            or origin["repository_id"] != repository["id"] or origin.get("head_sha") != revision):
        raise ValueError("Артефакт не соответствует запуску, ревизии и номеру попытки")
    digest = artifact.get("digest")
    if not isinstance(digest, str) or re.fullmatch(r"sha256:[0-9a-f]{64}", digest) is None:
        raise ValueError("В метаданных нет SHA-256 архива")
    with archive.open("rb") as stream:
        archive_hash = sha256(stream)
        if digest != f"sha256:{archive_hash}":
            raise ValueError("SHA-256 скачанного ZIP не совпадает с метаданными")
        stream.seek(0)
        with ZipFile(stream) as package:
            entries = package.infolist()
            if (len(entries) != len(FILES) or {entry.filename for entry in entries} != FILES
                    or any(not is_regular_zip_entry(entry)
                           or entry.file_size <= 0 or entry.file_size > 128 * 1024 * 1024
                           for entry in entries)):
                raise ValueError("Ожидаются только непустые обычные файлы highlight.exe и LICENSE.md в корне ZIP")
            with package.open("highlight.exe") as executable:
                check_windows_gui_header(executable, package.getinfo("highlight.exe").file_size)
            # Seeking in a stored ZIP member can disable its CRC verification.
            with package.open("highlight.exe") as executable:
                exe_hash = sha256(executable)
            with package.open("LICENSE.md") as license_file:
                sha256(license_file)  # Read through EOF to check the ZIP CRC.
    report = {"revision": revision, "run_id": run_id, "run_attempt": attempt,
              "artifact": name, "zip_sha256": archive_hash, "exe_sha256": exe_hash}
    if extracted_exe is not None:
        path = extracted_exe.resolve(strict=True)
        if not path.is_file():
            raise ValueError("Для сверки нужен распакованный файл EXE")
        with path.open("rb") as stream:
            if sha256(stream) != exe_hash:
                raise ValueError("SHA-256 выбранного EXE не совпадает с highlight.exe в ZIP")
        report["extracted_exe"] = str(path)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("revision", help="Полный SHA проверяемого кандидата")
    parser.add_argument("run", type=Path, help="JSON отдельного запуска Actions")
    parser.add_argument("artifact", type=Path, help="JSON отдельного артефакта Actions")
    parser.add_argument("archive", type=Path, help="Скачанный ZIP без перепаковки")
    parser.add_argument("--extracted-exe", type=Path, help="Распакованный EXE для сверки перед запуском")
    args = parser.parse_args()
    try:
        if re.fullmatch(r"[0-9a-f]{40}", args.revision) is None:
            raise ValueError("Нужен полный SHA из 40 строчных шестнадцатеричных знаков")
        run, artifact = (json.loads(path.read_text(encoding="utf-8-sig"))
                         for path in (args.run, args.artifact))
        if not isinstance(run, dict) or not isinstance(artifact, dict):
            raise ValueError("Метаданные запуска и артефакта должны быть JSON-объектами")
        result = check(args.revision, run, artifact, args.archive, args.extracted_exe)
    except (OSError, ValueError, BadZipFile, RuntimeError, ZlibError) as error:
        print(f"Поставка не подтверждена: {error}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    sys.stderr.reconfigure(encoding="utf-8", errors="backslashreplace")
    sys.exit(main())
