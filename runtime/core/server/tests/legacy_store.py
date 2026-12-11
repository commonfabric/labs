"""Open a populated pre-ingress fixture and exercise its saved session, link, and receipt."""

import argparse
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import uuid

from http_acceptance import call, running_server


def check(binary):
    # The digest stored by the pre-ingress Home fixture.
    digest = "41c90a246f855427fc5db5ac34988238a00d8b04d49627e8bdd1c49b03976286"
    actor, room, token = str(uuid.uuid4()), str(uuid.uuid4()), uuid.uuid4().hex * 2
    args = {"title": "Existing room"}
    compact = lambda value: json.dumps(value, separators=(",", ":"))
    with tempfile.TemporaryDirectory(prefix="row-legacy-") as temp:
        database = Path(temp) / "rows.sqlite"
        with sqlite3.connect(database) as db:
            db.executescript("""
                CREATE TABLE spaces(workload TEXT,scope TEXT,plan_hash TEXT,revision INTEGER,PRIMARY KEY(workload,scope));
                CREATE TABLE sessions(token_hash TEXT PRIMARY KEY,actor TEXT);
                CREATE TABLE rows(workload TEXT,scope TEXT,relation TEXT,row_key TEXT,body TEXT,PRIMARY KEY(workload,scope,relation,row_key));
                CREATE TABLE receipts(workload TEXT,scope TEXT,actor TEXT,event_id TEXT,request TEXT,status INTEGER,response TEXT,PRIMARY KEY(workload,scope,actor,event_id));
            """)
            db.execute("INSERT INTO sessions VALUES (?,?)", (hashlib.sha256(token.encode()).hexdigest(), actor))
            db.execute("INSERT INTO spaces VALUES (?,?,?,1)", ("home", actor, digest))
            db.execute("INSERT INTO rows VALUES (?,?,?,?,?)", ("home", actor, "privateRooms",
                compact([actor, room]), compact({"id": room, "issuer": actor, **args})))
            db.execute("INSERT INTO receipts VALUES (?,?,?,?,?,?,?)", ("home", actor, actor, room,
                compact(["addRoom", args]), 200, compact({"ok": True, "revision": 1})))
        with running_server(binary, database) as port:
            cookie = f"cf_row_session_{port}={token}"
            observer, _ = call(port, "/api/session?role=reader")
            assert observer["actor"]["role"] == "reader"
            view, _ = call(port, "/api/view?workload=home", cookie)
            assert view["view"]["privateRooms"] == [{"$key": room, **args}]
            call(port, "/api/view?workload=fabrichat&instance=" + room, cookie)
            replay, _ = call(port, "/api/event", cookie, {"workload":"home","action":"addRoom","args":args,"id":room})
            assert replay == {"ok": True, "revision": 1}
            with sqlite3.connect(database) as db:
                assert db.execute("SELECT action,ingress FROM receipts").fetchall() == [("addRoom", None)]
                assert db.execute(
                    "SELECT revision FROM spaces WHERE workload='fabrichat'"
                ).fetchall() == [(0,)]

        # Older servers omitted the new scope's revision on a table without a default.
        with sqlite3.connect(database) as db:
            db.execute("UPDATE spaces SET revision=NULL WHERE workload='fabrichat'")
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "home"], text=True, timeout=10,
        ))
        assert report["from"] == digest and report["addedEvents"] == ["renameRoom"]
        with running_server(binary, database, port):
            call(port, "/api/event", cookie, {
                "workload": "home", "action": "renameRoom",
                "args": {"roomId": room, "title": "Renamed UUID room"},
                "id": str(uuid.uuid4()),
            })
            chat, _ = call(port, "/api/view?workload=fabrichat&instance=" + room, cookie)
            assert chat["view"]["roomTitle"] == "Renamed UUID room"
    print("Passed migration of legacy cookie, UUID room link, rename and verb-scoped retry")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
