"""Exercise field-locked FabriChat reactions in an admitted thread."""

import argparse
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from shared_chat import rooms

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, restore

TABLE = "r_f512c5101d95c2f9d0a8c4705d0ccb400ad6e843144fbcb69a97cf10fd2557ba"


def marks(port, actor, room, root, status=200):
    route = "/api/collection-thread?" + urlencode({
        "workload": "fabrichat", "relation": "messages", "root": root, "instance": room,
    })
    reply, _ = call(port, route, actor.cookie, status=status)
    return reply.get("view", {}).get("reactions")


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-typed-reactions-") as temp:
        directory = Path(temp)
        database, snapshot = directory / "chat.sqlite", directory / "mixed.sqlite"
        legacy_snapshot = directory / "format-2.sqlite"
        room_id = str(uuid4())
        instance = "shared:" + room_id
        with running_server(binary, database) as port:
            owner, member, outsider = [Actor(port) for _ in range(3)]
            rooms(owner, {"action": "create", "room": room_id, "title": "Storage fixture"})
            grant = {"action": "grant", "room": room_id, "member": member.id}
            rooms(owner, grant)
            for text in ("Thread root", "Other root"):
                owner.event("fabrichat", "send", {"text": text}, instance=instance)
            root, other = [
                row["$key"] for row in owner.view("fabrichat", instance=instance)["messages"]
            ]
            mark = {"messageId": root, "emoji": "👍", "present": True}
            legacy_receipt = owner.event("fabrichat", "setReaction", mark, instance=instance)

        # Simulate a populated schema from before the new physical binding.
        with sqlite3.connect(database) as conn:
            legacy = conn.execute("SELECT * FROM row_values WHERE relation='reactions'").fetchall()
            assert len(legacy) == 1
            guards = conn.execute(
                "SELECT name FROM sqlite_schema WHERE type='trigger' AND tbl_name='rows' AND instr(sql,?)>0",
                (TABLE,),
            ).fetchall()
            assert len(guards) == 2
            for (name,) in guards:
                assert name.replace("_", "").isalnum()
                conn.execute(f'DROP TRIGGER "{name}"')
            conn.executescript(f"""
                DROP VIEW row_values;
                DROP TABLE {TABLE};
                DELETE FROM crr_locked_text_layout;
                PRAGMA user_version=2;
            """)
            conn.executemany("INSERT INTO rows VALUES (?,?,?,?,?)", legacy)
        backup(database, legacy_snapshot, binary=binary)

        with running_server(binary, database, port):
            assert marks(port, member, instance, root) == [{
                "issuer": owner.id, "messageId": root, "emoji": "👍",
            }]
            assert owner.event("fabrichat", "setReaction", mark, instance=instance) == legacy_receipt
            member_mark = {**mark, "emoji": "🎉"}
            member.event("fabrichat", "setReaction", member_mark, instance=instance)
            owner.event("fabrichat", "setReaction", {**mark, "messageId": other}, instance=instance)
            outsider.event("fabrichat", "setReaction", mark, instance=instance, status=404)
            assert marks(port, outsider, instance, root, status=404) is None
            expected = {(owner.id, "👍"), (member.id, "🎉")}
            assert {
                (row["issuer"], row["emoji"]) for row in marks(port, member, instance, root)
            } == expected
            with sqlite3.connect(database) as conn:
                assert conn.execute("PRAGMA user_version").fetchone() == (3,)
                assert conn.execute("""
                    SELECT count(*) FROM rows WHERE workload='fabrichat' AND relation='reactions'
                """).fetchone() == (1,)
                assert conn.execute(f"""
                    SELECT DISTINCT visibility,typeof(f_messageId),typeof(f_issuer),typeof(f_emoji)
                    FROM {TABLE}
                """).fetchall() == [(0, "blob", "blob", "blob")]
                conn.execute(f"""
                    CREATE TRIGGER test_abort_reaction BEFORE INSERT ON {TABLE}
                    BEGIN SELECT RAISE(ABORT,'Test typed reaction write refusal'); END
                """)
            member.event("fabrichat", "setReaction", {**mark, "emoji": "❤️"}, instance=instance, status=500)
            assert {
                (row["issuer"], row["emoji"]) for row in marks(port, owner, instance, root)
            } == expected
            with sqlite3.connect(database) as conn:
                conn.execute("DROP TRIGGER test_abort_reaction")
            second_writer = subprocess.run(
                [binary, database, "0"], capture_output=True, text=True, timeout=5,
            )
            assert second_writer.returncode != 0
            assert "Another row server owns this database" in second_writer.stderr
            backup(database, snapshot, binary=binary)
            member.event("fabrichat", "setReaction", {**member_mark, "present": False}, instance=instance)
            rooms(owner, {**grant, "action": "revoke"})
            assert marks(port, member, instance, root, status=404) is None

        restore(snapshot, database, binary=binary)
        with running_server(binary, database, port):
            assert marks(port, member, instance, root, status=404) is None
            assert {
                (row["issuer"], row["emoji"]) for row in marks(port, owner, instance, root)
            } == expected
            rooms(owner, grant)
            assert {
                (row["issuer"], row["emoji"]) for row in marks(port, member, instance, root)
            } == expected
            member.event("fabrichat", "setReaction", {**member_mark, "present": False}, instance=instance)
            assert {
                (row["issuer"], row["emoji"]) for row in marks(port, owner, instance, root)
            } == {(owner.id, "👍")}
        restore(legacy_snapshot, database, binary=binary)
        with running_server(binary, database, port):
            assert marks(port, owner, instance, root) == [{
                "issuer": owner.id, "messageId": root, "emoji": "👍",
            }]
            with sqlite3.connect(database) as conn:
                assert conn.execute("PRAGMA user_version").fetchone() == (2,)
                assert conn.execute(f"SELECT count(*) FROM {TABLE}").fetchone() == (0,)
    print("Passed mixed authorized thread reads, format and writer fencing, rollback, and legacy and mixed backup restore with revoked membership")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(str(parser.parse_args().binary.resolve()))
