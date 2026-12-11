"""Exercise an independent authored composer, exact replay and atomic rollback."""

import argparse
import json
from pathlib import Path
from types import SimpleNamespace
import sqlite3
import tempfile
from uuid import uuid4

from attachment_view import SOURCE, WORKLOAD, NEIGHBOR, download_url, files_url
from chat_files import PNG, request
from http_acceptance import Actor, call
from installed_pattern import host, loader


def compose(actor, workload, action, event_id, file_id, body=PNG, *, name="quartz.png", status=200):
    envelope = json.dumps({
        "event": {
            "id": event_id, "workload": workload, "action": action, "args": {"label": "Quartz"},
        },
        "files": [{"id": file_id, "name": name, "size": len(body)}],
    }).encode()
    packet = len(envelope).to_bytes(4, "big") + envelope + body
    return json.loads(request(actor.port, "POST", "/api/chat-compose", actor.cookie, packet, status)[1])


def check(binary):
    artifact = json.loads(loader.compile_source(SOURCE, SOURCE.with_suffix(".lock.json"), "Notebook"))
    attachment = {"relation": "specimens", "source": "entries", "output": "photographs"}
    attachment["compose"] = {"record": {"verb": "recordPhotographed"}}
    artifact["attachmentView"] = attachment
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="atomic-attachment-") as folder:
        folder = Path(folder)
        db, operator = folder / "rows.sqlite", folder / "op"
        with host(binary, db, operator, 0) as (_, port):
            invalid = {**artifact, "attachmentView": {
                **attachment, "compose": {"record": {"verb": "record"}},
            }}
            try:
                loader.install(operator, "default", "invalid-notebook", json.dumps(invalid))
                raise AssertionError("A composer accepted its own public action as the private target")
            except ValueError as failure:
                assert "attachment composer" in str(failure)
            for workload in (WORKLOAD, NEIGHBOR):
                loader.install(operator, "default", workload, json.dumps(artifact))
            owner, peer = Actor(port), Actor(port)
            _, reader = call(port, "/api/session?role=reader")
            reader = reader.split(";")[0]
            event, file_id, failed, second = [str(uuid4()) for _ in range(4)]
            assert owner.view(WORKLOAD)["composeFiles"] is True
            compose(SimpleNamespace(port=port, cookie=reader), WORKLOAD, "record", event, file_id, status=403)
            owner.event(WORKLOAD, "recordPhotographed", {"label": "Unbundled"}, status=422)
            compose(owner, WORKLOAD, "recordPhotographed", event, file_id, status=422)
            receipt = compose(owner, WORKLOAD, "record", event, file_id)
            assert compose(owner, WORKLOAD, "record", event, file_id) == receipt
            compose(owner, WORKLOAD, "record", event, file_id, b"changed", status=409)
            assert len(owner.view(WORKLOAD)["entries"]) == 1
            peer_file = str(uuid4())
            peer_receipt = compose(peer, WORKLOAD, "record", event, peer_file, b"peer")
            assert compose(peer, WORKLOAD, "record", event, peer_file, b"peer") == peer_receipt
            neighbor_receipt = compose(owner, NEIGHBOR, "record", event, file_id, b"neighbor")
            assert len(owner.view(NEIGHBOR)["entries"]) == 1
            with sqlite3.connect(db) as connection:
                connection.execute("""CREATE TRIGGER abort_composed_file BEFORE INSERT ON row_attachment_files
                                   WHEN NEW.name='fail.bin' BEGIN SELECT RAISE(ABORT,'fixture rollback'); END""")
            before = owner.view(WORKLOAD)
            compose(owner, WORKLOAD, "record", failed, second, b"atomic", name="fail.bin", status=500)
            assert owner.view(WORKLOAD) == before
            with sqlite3.connect(db) as connection:
                assert connection.execute("SELECT count(*) FROM receipts WHERE event_id=?", (failed,)).fetchone() == (0,)
                connection.execute("DROP TRIGGER abort_composed_file")
            compose(owner, WORKLOAD, "record", failed, second, b"atomic", name="fail.bin")
            assert len(owner.view(WORKLOAD)["entries"]) == 3
            files = call(port, files_url(WORKLOAD), reader)[0]["files"]
            assert [file["id"] for file in files] == [file_id, peer_file, second]
            keys = {row["$key"] for row in owner.view(WORKLOAD)["entries"]}
            assert {file["messageId"] for file in files} == keys
        with host(binary, db, operator, port):
            assert compose(owner, WORKLOAD, "record", event, file_id) == receipt
            assert compose(owner, NEIGHBOR, "record", event, file_id, b"neighbor") == neighbor_receipt
            assert request(port, "GET", download_url(WORKLOAD, file_id), reader)[1] == PNG
            assert request(port, "GET", download_url(NEIGHBOR, file_id), reader)[1] == b"neighbor"
            assert call(port, files_url(WORKLOAD), reader)[0]["files"] == files
            assert len(owner.view(WORKLOAD)["entries"]) == 3

    print("Independent atomic composer verified private verb, scoped receipts, rollback and exact reopened bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
