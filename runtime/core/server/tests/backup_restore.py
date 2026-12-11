"""Exercise a real backup, refused second writer, and restore above a newer reservation."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile
import uuid

from http_acceptance import Actor, call, running_server

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, connect, metadata, restore


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-backup-") as tmp:
        root = Path(tmp)
        db, snap, other = (root / n for n in ("rows.sqlite", "backup.sqlite", "other.sqlite"))
        with running_server(binary, db) as port:
            actor = Actor(port)
            retry = str(uuid.uuid4())
            receipt = actor.event("home", "addRoom", {"title": "Kept"}, event_id=retry)
            kept = actor.view("home")
            actor.event("topics", "file", {"title": "Indexed backup", "body": "Orchard"})
            result, _ = call(port, "/api/search?query=orchard", actor.cookie)
            indexed = result["hits"]
            assert [hit["title"] for hit in indexed] == ["Indexed backup"]
            second = subprocess.run([binary, db, "0"], capture_output=True, timeout=5)
            assert second.returncode and b"Another row server owns" in second.stderr
            backup(db, snap, binary=binary)
            try:
                backup(db, snap, binary=binary)
                raise AssertionError("overwrote existing backup")
            except FileExistsError:
                pass
            try:
                restore(snap, db, binary=binary)
                raise AssertionError("restored over an open server")
            except BlockingIOError:
                pass
        with running_server(binary, db, port):
            actor.event("home", "addRoom", {"title": "After backup"})
            actor.event("topics", "file", {"title": "After backup", "body": "Orchard"})
            lost = {r["$key"] for r in actor.view("home")["privateRooms"]}
            with connect(db, "rw") as conn:
                conn.execute("INSERT INTO row_peer_generations VALUES('fixture-peer','projection',2)")
                conn.commit()
                ident, generation, epoch, bound = metadata(conn)
        with running_server(binary, other):
            backup(other, root / "foreign.sqlite", binary=binary)
        try:
            restore(root / "foreign.sqlite", db, binary=binary)
            raise AssertionError("accepted unrelated snapshot")
        except ValueError:
            pass
        restore(snap, db, binary=binary)
        with connect(db, "ro") as conn:
            assert metadata(conn) == (ident, generation + 1, epoch, bound)
            assert conn.execute("SELECT generation FROM row_peer_generations").fetchall() == [(2,)]
        with running_server(binary, db, port):
            assert actor.view("home") == kept
            result, _ = call(port, "/api/search?query=orchard", actor.cookie)
            assert result["hits"] == indexed
            assert actor.event("home", "addRoom", {"title": "Kept"}, event_id=retry) == receipt
            actor.event("home", "addRoom", {"title": "New"})
            new = next(r for r in actor.view("home")["privateRooms"] if r["title"] == "New")
            assert new["$key"] not in lost
            with connect(db, "ro") as conn:
                assert conn.execute("SELECT max(ingress) FROM receipts").fetchone()[0] > bound
    print("Passed live backup, exclusive writer, restore generation, replay and ingress checks")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
