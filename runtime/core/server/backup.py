"""Back up a running compiled-row fixture database or restore it to its stopped host."""

import argparse
from contextlib import closing
import fcntl
import os
from pathlib import Path
import sqlite3
import tempfile

from effect_restore import reconcile_effects
from label_restore import reconcile_labels


def connect(path, mode):
    return closing(sqlite3.connect(path.resolve().as_uri() + "?mode=" + mode, uri=True))


def metadata(db):
    if db.execute("PRAGMA user_version").fetchone() != (1,):
        raise ValueError("Unsupported row store format")
    row = db.execute(
        "SELECT store_id,generation,epoch,reserved FROM writer_meta WHERE singleton=1"
    ).fetchone()
    if row is None:
        raise ValueError("Missing row store identity")
    return row


def verify(db):
    if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
        raise ValueError("Database integrity check failed")
    if db.execute("PRAGMA foreign_key_check").fetchone():
        raise ValueError("Broken row store references")
    return metadata(db)


def backup(database, output):
    # Link a closed, checked snapshot into place atomically, preserving any
    # backup another process completed in the meantime.
    with tempfile.TemporaryDirectory(dir=output.parent) as temp:
        stage = Path(temp) / "snapshot.sqlite"
        with connect(database, "ro") as src, connect(stage, "rwc") as dst:
            src.backup(dst)
            verify(dst)
            dst.execute("PRAGMA journal_mode=DELETE")
        stage.chmod(0o600)
        with stage.open("rb") as snapshot:
            os.fsync(snapshot.fileno())
        os.link(stage, output)
        descriptor = os.open(output.parent, os.O_RDONLY)
        try:
            os.fsync(descriptor)
        finally:
            os.close(descriptor)


def restore(snapshot, database):
    database = database.resolve(strict=True)
    if os.path.samefile(snapshot, database) or database.stat().st_nlink != 1:
        raise ValueError("Restore requires a separate snapshot and a single target path")
    with Path(str(database) + ".writer.lock").open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        with connect(database, "rw") as dst, connect(snapshot, "ro") as src, connect(
            Path(str(database) + ".restore.sqlite"), "ro"
        ) as journal, tempfile.TemporaryDirectory(dir=database.parent) as temp:
            store, generation, epoch, primary_bound = verify(dst)
            origin, source_generation, _, snapshot_bound = verify(src)
            if store != origin or source_generation > generation:
                raise ValueError("Snapshot belongs to another host or a later generation")
            row = journal.execute(
                "SELECT max(bound) FROM reservations WHERE store_id=?", (store,)
            ).fetchone()
            if row is None or row[0] is None or row[0] < snapshot_bound:
                raise ValueError("Current restore journal does not cover this snapshot")
            # A crash can leave one primary reservation ahead of the journal.
            # That entry never issued an ID. Preserve even that bound.
            high = max(primary_bound, row[0])
            if generation == 2**63 - 1:
                raise ValueError("Restore generation is exhausted")
            with connect(Path(temp) / "restored.sqlite", "rwc") as stage:
                src.backup(stage)
                with stage:
                    reconcile_labels(stage, dst, journal, store)
                    reconcile_effects(stage, dst, journal, store)
                    stage.execute(
                        "UPDATE writer_meta SET generation=?,epoch=?,reserved=? WHERE singleton=1",
                        (generation + 1, epoch, high),
                    )
                verify(stage)
                dst.execute("PRAGMA synchronous=FULL")
                dst.execute("PRAGMA fullfsync=ON")
                dst.execute("PRAGMA checkpoint_fullfsync=ON")
                # SQLite replaces the destination in one write transaction. A
                # concurrent read sees either committed image, including its WAL.
                stage.backup(dst)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="operation", required=True)
    save = commands.add_parser("backup")
    save.add_argument("database", type=Path)
    save.add_argument("snapshot", type=Path)
    load = commands.add_parser("restore")
    load.add_argument("snapshot", type=Path)
    load.add_argument("database", type=Path)
    args = parser.parse_args()
    if args.operation == "backup":
        backup(args.database, args.snapshot)
    else:
        restore(args.snapshot, args.database)
