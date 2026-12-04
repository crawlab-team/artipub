#!/usr/bin/env python3
"""Offline backup/restore of the SQLite business database and referenced files.

Stop Kirzner first. Never overwrite a live database.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["backup", "restore"])
    parser.add_argument("archive", type=Path)
    parser.add_argument("--data-dir", type=Path)
    parser.add_argument("--sqlite-db", type=Path)
    args = parser.parse_args()
    data_dir = args.data_dir
    if data_dir is None:
        configured = os.environ.get("KIRZNER_DATA_DIR")
        xdg_data_home = os.environ.get("XDG_DATA_HOME")
        home = os.environ.get("HOME")
        if configured and configured.strip():
            data_dir = Path(configured)
        elif xdg_data_home and xdg_data_home.strip():
            data_dir = Path(xdg_data_home) / "kirzner"
        elif home and home.strip():
            data_dir = Path(home) / ".local/share/kirzner"
        else:
            data_dir = Path("data")
    database = args.sqlite_db or data_dir / "kirzner.sqlite3"
    archive = args.archive
    if args.action == "backup":
        archive.mkdir(parents=True, exist_ok=False)
        try:
            with sqlite3.connect(f"file:{database.resolve()}?mode=ro", uri=True) as source:
                with sqlite3.connect(archive / "business.sqlite3") as destination:
                    source.backup(destination)
            files = data_dir / "files"
            if files.is_dir():
                shutil.copytree(files, archive / "files")
            checksums = {str(p.relative_to(archive)): sha256(p) for p in sorted(archive.rglob("*")) if p.is_file()}
            (archive / "manifest.json").write_text(json.dumps({"format": 1, "backend": "sqlite", "sha256": checksums}, indent=2) + "\n")
        except BaseException:
            shutil.rmtree(archive)
            raise
        print(f"Backup created at {archive}.")
    else:
        manifest = json.loads((archive / "manifest.json").read_text())
        if manifest["format"] != 1 or manifest["backend"] != "sqlite":
            parser.error("Backup format/backend mismatch")
        for name, digest in manifest["sha256"].items():
            path = (archive / name).resolve()
            if not path.is_relative_to(archive.resolve()) or sha256(path) != digest:
                parser.error("Backup checksum/path validation failed")
        if (data_dir / "files").exists() or database.exists():
            parser.error("Restore requires a fresh data directory and absent SQLite database")
        data_dir.mkdir(parents=True, exist_ok=True)
        database.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(archive / "business.sqlite3", database)
        if (archive / "files").is_dir():
            shutil.copytree(archive / "files", data_dir / "files")
        print(f"Restored business database and referenced files into {data_dir}.")


if __name__ == "__main__":
    main()
