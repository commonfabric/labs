"""Verify attachment metadata and exact bytes for an unrelated authored collection."""

import argparse
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from urllib.parse import urlencode
from uuid import uuid4

from chat_files import PNG, request
from http_acceptance import Actor, call
from installed_pattern import SERVER, host, loader

SOURCE = Path(__file__).parent / "fixtures/specimen-notebook.ts"
WORKLOAD = "specimen-notebook"
NEIGHBOR = "neighbor-notebook"


def files_url(workload, **params):
    return "/api/chat-files?" + urlencode({"workload": workload, **params})


def download_url(workload, file_id, **params):
    return "/api/chat-files/" + file_id + "?" + urlencode({"workload": workload, **params})


def check(binary):
    lock = SOURCE.with_suffix(".lock.json")
    artifact = json.loads(loader.compile_source(SOURCE, lock, "Specimen Notebook"))
    projection = {"relation": "specimens", "source": "entries", "output": "photographs"}
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-files-") as folder:
        folder = Path(folder)
        db, operator = folder / "rows.sqlite", folder / "op"
        descriptor = folder / "projection.json"
        descriptor.write_text(json.dumps(projection))
        with host(binary, db, operator, 0) as (_, port):
            for index, invalid in enumerate((
                {**projection, "output": "entries"}, {**projection, "relation": "other"},
            )):
                candidate = {**artifact, "attachmentView": invalid}
                try:
                    loader.install(operator, "default", f"invalid-{index}", json.dumps(candidate))
                    raise AssertionError("Invalid attachment projection installed")
                except ValueError as failure:
                    assert "attachment projection" in str(failure)
            accepted = json.loads(subprocess.check_output([
                sys.executable, "-B", SERVER / "install-pattern.py", "--operator-dir", operator,
                "--id", WORKLOAD, "--title", "Specimen Notebook", "--attachment-view", descriptor,
                SOURCE.resolve(), lock.resolve(),
            ], text=True))
            assert accepted["installed"]
            loader.install(operator, "default", NEIGHBOR, json.dumps({**artifact, "attachmentView": projection}))
            owner, peer = Actor(port), Actor(port)
            _, reader = call(port, "/api/session?role=reader")
            reader = reader.split(";")[0]
            for workload in (WORKLOAD, NEIGHBOR):
                owner.event(workload, "record", {"label": "Quartz"})
            owner.event(WORKLOAD, "record", {"label": "Mica"})
            quartz, mica = [row["$key"] for row in owner.view(WORKLOAD)["entries"]]
            neighbor = owner.view(NEIGHBOR)["entries"][0]["$key"]
            first, second, failed = [str(uuid4()) for _ in range(3)]
            photo_route = files_url(WORKLOAD, message=quartz, id=first, name="quartz.png")
            request(port, "POST", photo_route, peer.cookie, PNG, status=404)
            request(port, "POST", photo_route, reader, PNG, status=403)
            request(port, "POST", photo_route, owner.cookie, PNG)
            request(port, "POST", photo_route, owner.cookie, PNG)
            request(port, "POST", photo_route, owner.cookie, b"changed", status=409)
            request(port, "GET", download_url(NEIGHBOR, first), reader, status=404)
            request(port, "POST", files_url(NEIGHBOR, message=neighbor, id=first, name="raw.bin"),
                    owner.cookie, b"elsewhere")
            request(port, "POST", files_url(WORKLOAD, message=mica, id=second, name="field.bin"),
                    owner.cookie, b"\x00\x80\xff")
            with sqlite3.connect(db) as connection:
                connection.execute("""CREATE TRIGGER abort_file BEFORE INSERT ON row_attachment_files
                                   WHEN NEW.name='fail.bin' BEGIN SELECT RAISE(ABORT,'fixture rollback'); END""")
                revision = connection.execute("SELECT revision FROM spaces WHERE workload=?", (WORKLOAD,)).fetchone()
            request(port, "POST", files_url(WORKLOAD, message=mica, id=failed, name="fail.bin"),
                    owner.cookie, b"never visible", status=500)
            with sqlite3.connect(db) as connection:
                assert connection.execute("SELECT revision FROM spaces WHERE workload=?", (WORKLOAD,)).fetchone() == revision
                assert connection.execute("SELECT count(*) FROM row_attachment_files WHERE workload=?", (WORKLOAD,)).fetchone() == (2,)
                assert connection.execute("SELECT count(*) FROM sqlite_schema WHERE name='row_chat_files'").fetchone() == (0,)
            expected = [
                {"id": first, "messageId": quartz, "name": "quartz.png", "mediaType": "image/png", "size": len(PNG)},
                {"id": second, "messageId": mica, "name": "field.bin", "mediaType": "application/octet-stream", "size": 3},
            ]
            assert call(port, files_url(WORKLOAD), reader)[0]["files"] == expected
            assert peer.view(WORKLOAD)["photographs"] == expected
            detail = "/api/collection-thread?" + urlencode({"workload": WORKLOAD, "relation": "specimens", "root": quartz})
            assert call(port, detail, reader)[0]["view"]["photographs"] == expected[:1]
        with host(binary, db, operator, port):
            assert call(port, files_url(WORKLOAD), reader)[0]["files"] == expected
            assert call(port, detail, reader)[0]["view"]["photographs"] == expected[:1]
            response, data = request(port, "GET", download_url(WORKLOAD, first, preview="true"), reader)
            assert data == PNG and response.headers["Content-Type"] == "image/png"
            assert response.headers["Content-Disposition"].startswith("inline;")
            assert request(port, "GET", download_url(WORKLOAD, second), reader)[1] == b"\x00\x80\xff"
            assert request(port, "GET", download_url(NEIGHBOR, first), reader)[1] == b"elsewhere"
            request(port, "GET", download_url(WORKLOAD, failed), reader, status=404)
    print("Verified independent attachment projection, ownership, partition isolation, rollback and byte-exact reopen")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
