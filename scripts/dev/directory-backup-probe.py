# SPDX-License-Identifier: MPL-2.0

"""Opt-in archive isolation probe over a copied, completed gateway fixture.

No cleanup, daemon, or real user state. Invoke through directory-roots-acceptance.ps1.
All SQLite/file/subprocess work is deliberately outside cargo test.
"""

import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import stat
import subprocess
import zipfile


KEYS = {
    "directory_roots.registry.v1": "DIRECTORY_BACKUP_LOCAL_SENTINEL_corrupt_v1",
    "directory_roots.registry.v99": "DIRECTORY_BACKUP_LOCAL_SENTINEL_future_v99",
}
KEEP_KEY = "directory_backup_probe.unrelated"
KEEP_VALUE = "DIRECTORY_BACKUP_KEEP_UNRELATED"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def checked_tree(root):
    paths = [root, *root.rglob("*")]
    for path in paths:
        attributes = getattr(path.lstat(), "st_file_attributes", 0)
        if path.is_symlink() or attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise RuntimeError("Refusing a reparse point in a Store fixture")
    return {str(path.relative_to(root)): digest(path) for path in paths if path.is_file()}


def state(path):
    with closing(sqlite3.connect(f"{path.as_uri()}?mode=ro", uri=True)) as connection:
        return dict(connection.execute("SELECT key, value FROM store_state"))


def seed(path):
    with closing(sqlite3.connect(path)) as connection:
        connection.execute("PRAGMA journal_mode=DELETE")
        connection.executemany(
            "INSERT OR REPLACE INTO store_state(key, value) VALUES (?, ?)",
            [*KEYS.items(), (KEEP_KEY, KEEP_VALUE)],
        )
        connection.commit()


def run(executable, root, command, archive):
    scratch = root.parent / "temporary"
    scratch.mkdir(exist_ok=True)
    environment = dict(os.environ)
    environment.update({name: str(scratch) for name in ("TEMP", "TMP", "TMPDIR", "SQLITE_TMPDIR")})
    completed = subprocess.run(
        [str(executable), "--root", str(root), command, str(archive)],
        capture_output=True, text=True, errors="replace", timeout=60, check=False, env=environment,
    )
    if completed.returncode:
        raise RuntimeError(f"Store {command} failed ({completed.returncode}): {completed.stderr}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--run", required=True, type=Path)
    parser.add_argument("--store-exe", required=True, type=Path)
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[2]
    acceptance = (repo / "target/directory-roots-acceptance").resolve()
    fixture = args.run.resolve(strict=True)
    fixture.relative_to(acceptance)
    executable = args.store_exe.resolve(strict=True)
    executable.relative_to((repo / "target").resolve())
    receipt = json.loads((fixture / "acceptance-root.json").read_text(encoding="utf-8"))
    if Path(receipt["root"]).resolve() != fixture:
        raise RuntimeError("Acceptance receipt does not name this fixture")
    # A successful gateway example exits only after both explicit Store joins.
    # Require its completed receipt before copying anything it owned.
    completed = False
    for path in (fixture / "evidence").glob("*-D1-D5-backend-gateway-*.json"):
        evidence = json.loads(path.read_text(encoding="utf-8"))
        completed |= evidence["status"] == "Passed" and evidence["details"]["exit_code"] == 0
    if not completed:
        raise RuntimeError("Require a successfully completed GatewayProbe before copying its stopped Store")
    original = fixture / "gateway-backend/store"
    before_original = checked_tree(original)
    work = fixture / "backup-checks"
    work.mkdir()  # Refuse reuse; retained fixtures are never overwritten.
    source = work / "source"
    shutil.copytree(original, source)
    seed(source / "catalog.db")
    before_source = state(source / "catalog.db")
    archive = work / "sanitized.koru-store"
    run(executable, source, "backup", archive)
    assert state(source / "catalog.db") == before_source, "backup changed source state"

    with zipfile.ZipFile(archive) as zipped:
        entries = {name: zipped.read(name) for name in zipped.namelist()}
    for name, content in entries.items():
        assert not name.endswith(("-wal", "-shm", "-journal")), "archive retained a SQLite sidecar"
        for value in KEYS.values():
            assert value.encode() not in content, "removed path bytes survived in archive"
        assert b"directory_roots.registry." not in content, "registry family survived in archive"
    clean_catalog = work / "clean-catalog.db"
    clean_catalog.write_bytes(entries["catalog.db"])
    clean = state(clean_catalog)
    assert clean.get(KEEP_KEY) == KEEP_VALUE
    assert all(key not in clean for key in KEYS)

    # Construct an older archive inside this unique fixture, including a large
    # removed value so scrubbing is checked across overflow/free pages too.
    legacy_catalog = work / "legacy-catalog.db"
    legacy_catalog.write_bytes(entries["catalog.db"])
    seed(legacy_catalog)
    with closing(sqlite3.connect(legacy_catalog)) as connection:
        connection.execute("UPDATE store_state SET value=? WHERE key=?", (KEYS["directory_roots.registry.v1"] * 2000, "directory_roots.registry.v1"))
        connection.commit()
    entries["catalog.db"] = legacy_catalog.read_bytes()
    legacy = work / "older-with-local-state.koru-store"
    with zipfile.ZipFile(legacy, "w", zipfile.ZIP_DEFLATED) as zipped:
        for name, content in entries.items():
            zipped.writestr(name, content)
    archive_before = digest(legacy)
    destination = work / "destination"
    shutil.copytree(source, destination)
    old_state = state(destination / "catalog.db")
    run(executable, destination, "restore", legacy)
    restored = state(destination / "catalog.db")
    assert restored.get(KEEP_KEY) == KEEP_VALUE
    assert all(not key.startswith("directory_roots.registry.") for key in restored)
    previous = list(work.glob("destination.before-restore-*"))
    assert len(previous) == 1 and state(previous[0] / "catalog.db") == old_state
    for path in destination.glob("catalog.db*"):
        for value in KEYS.values():
            assert value.encode() not in path.read_bytes(), "removed bytes survived restored catalog/sidecar"
    assert digest(legacy) == archive_before, "restore changed its archive"
    assert state(source / "catalog.db") == before_source
    assert checked_tree(original) == before_original, "original stopped fixture changed"
    print(json.dumps({
        "status": "passed", "checks": ["backup removes all registry versions and raw sentinel bytes",
        "older archive restore scrubs local state", "unrelated state retained", "prior Store preserved",
        "original fixture, source state and input archive unchanged"], "fixtures": "retained",
    }))


if __name__ == "__main__":
    main()
