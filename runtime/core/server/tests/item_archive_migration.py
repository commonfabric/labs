"""Check stopped archive conversion, retaining byte-exact metadata and authority."""

import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from unittest.mock import patch

from http_acceptance import Actor, bootstrap_topics_v6, call, running_server
from shared_chat import backup
from topics_links import copy_database


def migrate(binary, database, count=None, error=None):
    result = subprocess.run([binary, "--migrate-item-archives", database],
                            capture_output=True, text=True, timeout=30)
    if error:
        assert result.returncode and error in result.stderr, result
    else:
        assert not result.returncode and json.loads(result.stdout) == {
            "format": 6, "copied": count,
        }, result


def archive_rows(db):
    return db.execute(
        "SELECT workload,row_key,CAST(summary AS BLOB),CAST(detail AS BLOB) "
        "FROM row_item_archive ORDER BY workload,row_key"
    ).fetchall()


def assert_archive_plan(db):
    plan = db.execute(
        "EXPLAIN QUERY PLAN SELECT detail FROM row_item_archive WHERE workload=? AND row_key=?",
        ("topics", "[1]"),
    ).fetchall()
    assert len(plan) == 1 and "USING PRIMARY KEY" in plan[0][3], plan


def check(binary):
    with TemporaryDirectory(prefix="row-item-archive-") as temp:
        database = Path(temp) / "test.sqlite"
        bootstrap_topics_v6(binary, database)
        with running_server(binary, database) as port:
            writer = Actor(port)
            writer.event("topics", "file", {"title": "Archive candidate", "body": "Durable"})
            migrate(binary, database, error="Another row server owns this database")
        summary = b'{ "authorName" : "Captured", "createdAt": 123 }'
        detail = b' { "comments" : [], "backlinks": [], "commentCount":0 } '
        foreign_detail = b'{"sourceStamp": "\\u00f8"}'
        with closing(sqlite3.connect(database)) as db, db:
            # Reproduce both predecessor layouts and the transitional union.
            db.executescript("""
                CREATE TABLE public_topic_archive(
                    row_key TEXT PRIMARY KEY, summary TEXT NOT NULL, detail TEXT NOT NULL
                ) WITHOUT ROWID;
                CREATE TABLE row_public_item_archives(
                    workload TEXT NOT NULL CHECK(workload <> 'topics'),
                    row_key TEXT NOT NULL, detail TEXT NOT NULL CHECK(json_valid(detail)),
                    PRIMARY KEY(workload,row_key)
                ) WITHOUT ROWID;
                CREATE VIEW row_public_item_archive(workload,row_key,detail) AS
                    SELECT workload,row_key,detail FROM row_public_item_archives
                    UNION ALL SELECT 'topics',row_key,detail FROM public_topic_archive;
                CREATE TRIGGER interrupt_archive_migration BEFORE INSERT ON row_item_archive
                    WHEN NEW.workload='notes'
                    BEGIN SELECT RAISE(ABORT, 'fixture interrupted conversion'); END;
            """)
            db.execute("INSERT INTO public_topic_archive VALUES('[1]',?,?)",
                       (summary.decode(), detail.decode()))
            db.execute("INSERT INTO row_public_item_archives VALUES('notes','[1]',?)",
                       (foreign_detail.decode(),))
            old_format, = db.execute("PRAGMA user_version").fetchone()
        blocked = subprocess.run([binary, database, "0"], capture_output=True, text=True, timeout=10)
        assert blocked.returncode and "--migrate-item-archives" in blocked.stderr, blocked
        migrate(binary, database, error="fixture interrupted conversion")
        with closing(sqlite3.connect(database)) as db, db:
            assert archive_rows(db) == []
            assert db.execute("PRAGMA user_version").fetchone() == (old_format,)
            assert db.execute("SELECT count(*) FROM row_public_item_archive").fetchone() == (2,)
            db.execute("DROP TRIGGER interrupt_archive_migration")
            db.execute("INSERT INTO row_item_archive VALUES('local','[1]',NULL,'{}')")
        migrate(binary, database, count=2)
        migrate(binary, database, count=0)
        with closing(sqlite3.connect(database)) as db, db:
            assert archive_rows(db) == [
                ("local", "[1]", None, b"{}"),
                ("notes", "[1]", None, foreign_detail),
                ("topics", "[1]", summary, detail),
            ]
            assert not db.execute("""
                SELECT 1 FROM sqlite_schema WHERE name IN
                    ('public_topic_archive','row_public_item_archives','row_public_item_archive')
            """).fetchall()
            assert_archive_plan(db)
            db.execute("UPDATE row_item_archive SET summary='{\"createdAt\":456}' WHERE workload='topics'")
            assert db.execute("SELECT archive_at FROM row_topic_activity").fetchone() == (456,)
            db.execute("UPDATE row_item_archive SET summary='{\"createdAt\":999}' WHERE workload='notes'")
            assert db.execute("SELECT archive_at FROM row_topic_activity").fetchone() == (456,)
        with running_server(binary, database, port):
            writer.view("topics")
            path = "/api/topic?" + urlencode({"key": "[1]"})
            view = call(port, path, writer.cookie)[0]["topic"]
            assert view["archive"] == json.loads(detail)
            assert not view.get("canEdit")
            writer.event("topics", "renameTopic", {"topicId": "[1]", "title": "Refused"}, status=422)
            call(port, path, status=401)
            call(port, "/api/item?workload=topics&key=%5B999%5D", writer.cookie, status=404)
    print("Verified both archive formats, exact bytes, interruption rollback, retry, indexed reads and archive authority")


def populated(binary, archive_db, release):
    with TemporaryDirectory(prefix="row-archive-copy-") as temp:
        database = Path(temp) / "copy.sqlite"
        copy_database(archive_db, database)
        with closing(sqlite3.connect(database)) as db:
            old = db.execute("""
                SELECT 'topics',row_key,CAST(summary AS BLOB),CAST(detail AS BLOB)
                FROM public_topic_archive ORDER BY row_key
            """).fetchall()
            assert len(old) == 4222
            archive_activity = db.execute(
                "SELECT row_key,archive_at FROM row_topic_activity ORDER BY row_key"
            ).fetchall()
            sample = next(key for _, key, _, detail in old
                          if json.loads(detail).get("comments") and json.loads(detail).get("mentions"))
        path = "/api/topic?" + urlencode({"key": sample})
        with patch.dict(os.environ, {"CF_ROW_RELEASE": str(release)}):
            with running_server(release / "commonfabric-row-server", database) as port:
                actor = Actor(port)
                before, _ = call(port, path, actor.cookie)
                board = actor.view("topics")
        migrate(binary, database, count=len(old))
        migrate(binary, database, count=0)
        with closing(sqlite3.connect(database)) as db:
            assert archive_rows(db) == old
            assert db.execute(
                "SELECT row_key,archive_at FROM row_topic_activity ORDER BY row_key"
            ).fetchall() == archive_activity
            assert_archive_plan(db)
        with patch.dict(os.environ, {"CF_ROW_RELEASE": str(release)}):
            rejected = subprocess.run(
                [release / "commonfabric-row-server", database, "0"],
                capture_output=True, text=True, timeout=10,
            )
        assert rejected.returncode and "Unsupported row database format" in rejected.stderr
        backup(database, Path(temp) / "verified-v6.sqlite", binary=binary)
        for _ in range(2):
            with running_server(binary, database, port):
                assert call(port, path, actor.cookie)[0] == before
                assert actor.view("topics") == board
                call(port, path, status=401)
        checksum = hashlib.sha256()
        for workload, key, summary, detail in old:
            for value in (workload.encode(), key.encode(), summary, detail):
                checksum.update(len(value).to_bytes(8, "big") + value)
        print(json.dumps({"archiveRows": len(old), "archiveSha256": checksum.hexdigest(),
                          "archivePayloadBytes": sum(len(r[2])+len(r[3]) for r in old)}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--snapshot", type=Path)
    parser.add_argument("--legacy-release", type=Path)
    args = parser.parse_args()
    if bool(args.snapshot) != bool(args.legacy_release):
        parser.error("--snapshot and --legacy-release must be provided together")
    check(args.binary.resolve())
    if args.snapshot:
        populated(args.binary.resolve(), args.snapshot.resolve(), args.legacy_release.resolve())
