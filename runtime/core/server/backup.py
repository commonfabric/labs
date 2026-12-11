"""Back up a running compiled-row fixture database or restore it to its stopped host."""

import argparse
from contextlib import closing
import fcntl
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

from effect_restore import reconcile_effects, reconcile_scheduled_effects
from label_restore import reconcile_labels
from review_restore import reconcile_reviews


def connect(path, mode):
    return closing(sqlite3.connect(path.resolve().as_uri() + "?mode=" + mode, uri=True))


def metadata(db):
    if db.execute("PRAGMA user_version").fetchone() not in ((1,), (2,), (3,), (4,), (5,), (6,)):
        raise ValueError("Unsupported row store format")
    row = db.execute(
        "SELECT store_id,generation,epoch,reserved FROM writer_meta WHERE singleton=1"
    ).fetchone()
    if row is None:
        raise ValueError("Missing row store identity")
    return row


def verify(binary, path):
    subprocess.run([binary, "--verify-database", path], check=True)


def backup(database, output, *, binary):
    # Link a closed, checked snapshot into place atomically, preserving any
    # backup another process completed in the meantime.
    with tempfile.TemporaryDirectory(dir=output.parent) as temp:
        stage = Path(temp) / "snapshot.sqlite"
        with connect(database, "ro") as src, connect(stage, "rwc") as dst:
            src.backup(dst)
            metadata(dst)
            dst.execute("PRAGMA journal_mode=DELETE")
        verify(binary, stage)
        stage.chmod(0o600)
        with stage.open("rb") as snapshot:
            os.fsync(snapshot.fileno())
        os.link(stage, output)
        descriptor = os.open(output.parent, os.O_RDONLY)
        try:
            os.fsync(descriptor)
        finally:
            os.close(descriptor)


def preserve_peer_generations(primary, stage):
    table = primary.execute(
        "SELECT sql FROM sqlite_schema WHERE type='table' AND name='row_peer_generations'"
    ).fetchone()
    if table is None:
        return
    stage.execute("""
        CREATE TABLE IF NOT EXISTS row_peer_generations (
            source TEXT NOT NULL, resource TEXT NOT NULL, generation INTEGER NOT NULL CHECK(generation>0),
            PRIMARY KEY(source,resource)
        ) STRICT, WITHOUT ROWID
    """)
    stage.executemany("""
        INSERT INTO row_peer_generations VALUES(?,?,?)
        ON CONFLICT(source, resource) DO UPDATE SET generation=max(generation, excluded.generation)
    """, primary.execute("SELECT source,resource,generation FROM row_peer_generations"))



def preserve_public_rule_receipts(primary, stage):
    if primary.execute(
        "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='row_public_inbox'"
    ).fetchone() is None:
        return
    stage.execute("""
        CREATE TABLE IF NOT EXISTS row_public_inbox (
            source TEXT NOT NULL, position INTEGER NOT NULL, ordinal INTEGER NOT NULL,
            digest BLOB NOT NULL, outcome BLOB NOT NULL, PRIMARY KEY(source,position,ordinal)
        ) STRICT, WITHOUT ROWID
    """)
    for source, position, ordinal, digest, outcome in primary.execute("SELECT * FROM row_public_inbox"):
        key = (source, position, ordinal)
        staged = stage.execute(
            "SELECT digest,outcome FROM row_public_inbox WHERE source=? AND position=? AND ordinal=?", key
        ).fetchone()
        if staged is not None and staged != (digest, outcome):
            raise ValueError("Public rule receipt disagrees with the current target")
        if staged is None:
            stage.execute("INSERT INTO row_public_inbox VALUES(?,?,?,?,?)", (*key,digest,outcome))



def restore(snapshot, database, *, binary):
    database = database.resolve(strict=True)
    if os.path.samefile(snapshot, database) or database.stat().st_nlink != 1:
        raise ValueError("Restore requires a separate snapshot and a single target path")
    with Path(str(database) + ".writer.lock").open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        with connect(database, "rw") as dst, connect(snapshot, "ro") as src, connect(
            Path(str(database) + ".restore.sqlite"), "ro"
        ) as journal, tempfile.TemporaryDirectory(dir=database.parent) as temp:
            verify(binary, database)
            verify(binary, snapshot)
            store, generation, epoch, primary_bound = metadata(dst)
            origin, source_generation, _, snapshot_bound = metadata(src)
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
                    reconcile_reviews(stage, dst, journal, store)
                    reconcile_effects(stage, dst, journal, store)
                    reconcile_scheduled_effects(stage, dst)
                    preserve_peer_generations(dst, stage)
                    preserve_public_rule_receipts(dst, stage)
                    stage.execute(
                        "UPDATE writer_meta SET generation=?,epoch=?,reserved=? WHERE singleton=1",
                        (generation + 1, epoch, high),
                    )
                verify(binary, Path(temp) / "restored.sqlite")
                dst.execute("PRAGMA synchronous=FULL")
                dst.execute("PRAGMA fullfsync=ON")
                dst.execute("PRAGMA checkpoint_fullfsync=ON")
                # SQLite replaces the destination in one write transaction. A
                # concurrent read sees either committed image, including its WAL.
                stage.backup(dst)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", type=Path, required=True, help="Path to the matching row server binary")
    commands = parser.add_subparsers(dest="operation", required=True)
    save = commands.add_parser("backup")
    save.add_argument("database", type=Path)
    save.add_argument("snapshot", type=Path)
    load = commands.add_parser("restore")
    load.add_argument("snapshot", type=Path)
    load.add_argument("database", type=Path)
    args = parser.parse_args()
    if args.operation == "backup":
        backup(args.database, args.snapshot, binary=args.server.resolve(strict=True))
    else:
        restore(args.snapshot, args.database, binary=args.server.resolve(strict=True))
