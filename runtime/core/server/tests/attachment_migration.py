"""Verify the stopped physical attachment conversion on disposable store copies."""

import argparse
import json
import os
from pathlib import Path
from shutil import copyfile
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from uuid import uuid4
from unittest.mock import patch

from chat_files import PNG, compose, request
from http_acceptance import Actor, call, running_server
from lunch_card import backup
from shared_chat import rooms


def move_to_historical_format(database):
    with sqlite3.connect(database) as db:
        db.executescript("""
            CREATE TABLE row_chat_files(
              scope TEXT NOT NULL, id TEXT NOT NULL, message_id TEXT NOT NULL,
              workload TEXT AS ('fabrichat') STORED,
              relation TEXT AS ('messages') STORED,
              name TEXT NOT NULL, media_type TEXT NOT NULL, body BLOB NOT NULL,
              size INTEGER NOT NULL CHECK(size=length(body) AND size>0 AND size<=2097152),
              PRIMARY KEY(scope,id),
              FOREIGN KEY(workload,scope,relation,message_id)
                REFERENCES rows(workload,scope,relation,row_key) ON DELETE CASCADE
            ) STRICT;
            INSERT INTO row_chat_files(scope,id,message_id,name,media_type,body,size)
              SELECT scope,id,message_id,name,media_type,body,size
              FROM row_attachment_files ORDER BY rowid;
            DELETE FROM row_attachment_files;
            CREATE VIEW crr_attachment_metadata AS SELECT id FROM row_chat_files;
            CREATE VIEW crr_attachment_records AS SELECT id FROM row_chat_files;
            PRAGMA user_version=4;
        """)


def run(binary, legacy_release):
    old = legacy_release / "commonfabric-row-server" if legacy_release else binary
    environment = {"CF_ROW_RELEASE": str(legacy_release)} if legacy_release else {}

    def migrate(db, expected=None, refusal=None):
        result = subprocess.run(
            [binary, "--migrate-attachments", db], capture_output=True, text=True, timeout=15,
        )
        if refusal:
            assert result.returncode and refusal in result.stderr, result
        else:
            assert not result.returncode, result
            assert json.loads(result.stdout) == {"copied": expected, "format": 5}

    fields = "workload,scope,relation,id,message_id,name,media_type,body,size"
    with TemporaryDirectory(prefix="row-attachment-migration-") as directory:
        source = Path(directory) / "source.sqlite"
        copy = Path(directory) / "copy.sqlite"
        with patch.dict(os.environ, environment), running_server(old, source) as port:
            owner, peer, outsider = [Actor(port) for _ in range(3)]
            room = str(uuid4())
            instance = "shared:" + room
            rooms(owner, {"action": "create", "room": room, "title": "Archive"})
            grant = {"action": "grant", "room": room, "member": peer.id}
            rooms(owner, grant)
            files = [(str(uuid4()), "picture.png", PNG), (str(uuid4()), "notes.txt", b"notes")]
            event_id = str(uuid4())
            args = {"text": ""}
            receipt = compose(owner, instance, "send", args, files, event_id=event_id)
            endpoint = "/api/chat-files?" + urlencode({"instance": instance})
            listing = call(port, endpoint, peer.cookie)[0]
            # The current test executable may be a source-tree binary.
            with patch.dict(os.environ):
                if legacy_release:
                    os.environ.pop("CF_ROW_RELEASE", None)
                migrate(source, refusal="Another row server owns this database")

        with patch.dict(os.environ, environment):
            backup(source, copy, binary=old)
        copyfile(str(source) + ".restore.sqlite", str(copy) + ".restore.sqlite")
        if not legacy_release:
            move_to_historical_format(copy)
        with sqlite3.connect(copy) as db:
            expected = db.execute(f"SELECT {fields} FROM row_chat_files ORDER BY rowid").fetchall()
            receipts = db.execute("SELECT * FROM receipts ORDER BY rowid").fetchall()
            version = db.execute("PRAGMA user_version").fetchone()[0]
            assert [(r[3], r[7]) for r in expected] == [(r[0], r[2]) for r in files]
        blocked = subprocess.run([binary, copy, "0"], capture_output=True, text=True, timeout=15)
        assert blocked.returncode and "--migrate-attachments" in blocked.stderr, blocked
        if not legacy_release:
            # Abort after the first inserted file. The exact older package also
            # exercises creating the destination table in the migration.
            with sqlite3.connect(copy) as db:
                db.executescript("""
                    CREATE TRIGGER fail_next_file BEFORE INSERT ON row_attachment_files
                    WHEN NEW.name='notes.txt'
                    BEGIN SELECT RAISE(ABORT,'attachment test fault'); END;
                """)
            migrate(copy, refusal="attachment test fault")
            with sqlite3.connect(copy) as db:
                assert db.execute("PRAGMA user_version").fetchone() == (version,)
                assert db.execute("SELECT count(*) FROM row_attachment_files").fetchone() == (0,)
                assert db.execute(f"SELECT {fields} FROM row_chat_files ORDER BY rowid").fetchall() == expected
                assert db.execute("SELECT * FROM receipts ORDER BY rowid").fetchall() == receipts
                db.execute("DROP TRIGGER fail_next_file")
        migrate(copy, expected=2)
        migrate(copy, expected=0)
        with sqlite3.connect(copy) as db:
            assert db.execute(f"SELECT {fields} FROM row_attachment_files ORDER BY rowid").fetchall() == expected
            assert db.execute("SELECT * FROM receipts ORDER BY rowid").fetchall() == receipts
            assert db.execute("PRAGMA foreign_key_check").fetchall() == []
            assert db.execute("""
                SELECT name FROM sqlite_schema
                WHERE name IN ('row_chat_files','crr_attachment_records','crr_attachment_metadata')
            """).fetchall() == []

        if legacy_release:
            with patch.dict(os.environ, environment):
                incompatible = subprocess.run(
                    [old, copy, "0"], capture_output=True, text=True, timeout=15,
                )
            assert incompatible.returncode and "Unsupported row database format" in incompatible.stderr, incompatible
        with running_server(binary, copy, port):
            assert call(port, endpoint, peer.cookie)[0] == listing
            download = f"/api/chat-files/{files[0][0]}?" + urlencode({"instance": instance})
            assert request(port, "GET", download, peer.cookie)[1] == PNG
            request(port, "GET", download, outsider.cookie, status=404)
            call(port, endpoint, outsider.cookie, status=404)
            assert compose(owner, instance, "send", args, files, event_id=event_id) == receipt
            rooms(owner, {**grant, "action": "revoke"})
            call(port, endpoint, peer.cookie, status=404)
            request(port, "GET", download, peer.cookie, status=404)
        backup(copy, Path(directory) / "unified.sqlite", binary=binary)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--legacy-release", type=Path)
    options = parser.parse_args()
    run(options.binary.resolve(), options.legacy_release)
    print("Stopped migration preserves exact attachments and receipts, rolls back and retries, and retains room authorization.")
