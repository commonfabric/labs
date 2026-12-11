"""Exercise checked primitive storage through independently installed authored patterns."""

import argparse
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader


def artifact(name):
    folder = ROOT / "row-patterns/samples"
    candidates = [folder / (name + suffix) for suffix in (".ts", ".tsx")]
    source = next(path for path in candidates if path.is_file())
    return loader.compile_source(source, source.with_suffix(".lock.json"), name)


def physical(db, workload="typed-board"):
    descriptor, = db.execute(
        "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='tasks'",
        (workload,),
    ).fetchone()
    layout = json.loads(descriptor)
    signature = (workload + "\0" + layout["relation_id"]).encode()
    fields = {field["storage"]: "f_" + field["id"] for field in layout["fields"]}
    return "p_" + hashlib.sha256(signature).hexdigest(), fields


def current(actor, workload="typed-board"):
    return actor.view(workload)["tasks"]


def window_work(db, statement, decode):
    plan = [step[3] for step in db.execute("EXPLAIN QUERY PLAN " + statement)]
    db.execute(statement).fetchall()
    steps = 0

    def count_step():
        nonlocal steps
        steps += 1
        return 0

    db.set_progress_handler(count_step, 1)
    try:
        rows = [decode(row) for row in db.execute(statement)]
    finally:
        db.set_progress_handler(None, 0)
    return rows, steps, plan


def mark(command, *args):
    subprocess.run(["python3", "-B", ROOT / "runtime/core/server/backup.py",
                    "--server", command, *args], check=True)


def assert_legacy_persists(binary, database, destination, operator):
    """Materialize the previous JSON representation in a separate disposable file."""
    with sqlite3.connect(database) as src, sqlite3.connect(destination) as dst:
        src.backup(dst)
    journal = Path(str(database) + ".restore.sqlite")
    with sqlite3.connect(journal) as src, sqlite3.connect(Path(str(destination) + ".restore.sqlite")) as dst:
        src.backup(dst)
    with sqlite3.connect(destination) as db:
        old_tables = [
            physical(db, workload)[0] for workload in ("typed-board", "typed-board-sibling")
        ]
        projected = db.execute(
            """SELECT workload,scope,relation,row_key,body FROM row_values
               WHERE workload IN ('typed-board','typed-board-sibling')"""
        ).fetchall()
        db.execute("DROP VIEW row_values")
        for table in old_tables:
            db.execute(f"DROP TRIGGER {table}_no_json_insert")
            db.execute(f"DROP TRIGGER {table}_no_json_rekey")
            db.execute(f"DROP TABLE {table}")
        db.execute("DROP TABLE crr_primitive_layout")
        db.executemany("INSERT INTO rows VALUES(?,?,?,?,?)", projected)
        db.execute("PRAGMA user_version=1")
        db.commit()
    with host(binary, destination, operator, 0) as (_, port):
        actor = Actor(port)
        assert len(current(actor)) == 5
        with sqlite3.connect(destination) as db:
            legacy_window = window_work(
                db,
                """SELECT row_key,body FROM rows WHERE workload='typed-board' AND relation='tasks' AND scope=''
                   ORDER BY json_extract(body,'$."priority"') DESC,row_key LIMIT 5""",
                lambda row: (row[0], json.loads(row[1])),
            )
        actor.event("typed-board", "add", {"title": "Legacy remains JSON", "priority": 100, "done": False})
        assert any(task["title"] == "Legacy remains JSON" for task in current(actor))
        with sqlite3.connect(destination) as db:
            assert db.execute("PRAGMA user_version").fetchone() == (1,)
            assert db.execute("SELECT count(*) FROM crr_primitive_layout WHERE workload='typed-board'").fetchone() == (0,)
            body, = db.execute(
                "SELECT body FROM rows WHERE workload='typed-board' AND json_extract(body,'$.title')=?",
                ("Legacy remains JSON",),
            ).fetchone()
            assert json.loads(body) == {"title": "Legacy remains JSON", "priority": 100, "done": False}
    return legacy_window


def check(binary):
    with TemporaryDirectory(prefix="row-primitives-", dir="/tmp") as folder:
        root = Path(folder)
        database, backup = root / "data.sqlite", root / "snapshot.sqlite"
        operator = root / "op"
        board = artifact("typed-board")
        owned = artifact("owned-items")
        with host(binary, database, operator, 0) as (_, port):
            first = loader.install(operator, "default", "typed-board", board)
            assert loader.install(operator, "default", "typed-board", board) == {**first, "installed": False}
            loader.install(operator, "default", "typed-board-sibling", board)
            loader.install(operator, "default", "owned-items", owned)
            author, peer = Actor(port), Actor(port)
            large = 2 ** 45
            initial = {"title": "Ångström\x00 ✨", "priority": large, "done": True}
            event_id = str(uuid4())
            receipt = author.event("typed-board", "add", initial, event_id=event_id)
            assert author.event("typed-board", "add", initial, event_id=event_id) == receipt
            author.event("typed-board", "add", {**initial, "priority": 4}, event_id=event_id, status=409)
            for index in range(12):
                peer.event("typed-board", "add", {"title": f"Task {index}", "priority": index - 12, "done": False})
            assert current(author) == current(peer)
            special, *rest = current(peer)
            assert {key: special[key] for key in initial} == initial
            assert [task["priority"] for task in rest] == [-1, -2, -3, -4]
            key = special["$key"]
            revise = {"id": key, "title": "Revised\x00 label", "priority": -4, "done": False}
            peer.event("typed-board", "revise", revise)
            assert current(author) == current(peer)
            assert [task["priority"] for task in current(author)] == [-1, -2, -3, -4, -4]
            assert any(task["$key"] == key and not task["done"] for task in current(author))
            author.event("typed-board-sibling", "add", initial)
            assert len(current(author, "typed-board-sibling")) == 1
            author.event("owned-items", "add", {"title": "Private task"})
            assert author.view("owned-items")["items"][0]["title"] == "Private task"
            assert peer.view("owned-items")["items"] == []
            snapshot = current(author)
            with sqlite3.connect(database) as db:
                assert db.execute("PRAGMA user_version").fetchone() == (4,)
                table, fields = physical(db)
                sibling, other_fields = physical(db, "typed-board-sibling")
                assert table != sibling and fields == other_fields
                assert db.execute("SELECT count(*) FROM rows WHERE workload='typed-board'").fetchone() == (0,)
                assert db.execute("SELECT count(*) FROM rows WHERE workload='owned-items'").fetchone() == (1,)
                assert db.execute("SELECT count(*) FROM crr_primitive_layout WHERE workload='owned-items'").fetchone() == (0,)
                types = [column[2] for column in db.execute(f"PRAGMA table_xinfo({table})") if column[1] in fields.values()]
                assert sorted(types) == ["BLOB", "INTEGER", "INTEGER"]
                raw = db.execute(
                    f"SELECT {fields['title']},{fields['priority']},{fields['done']} FROM {table} WHERE row_key=?",
                    (key,),
                ).fetchone()
                assert raw == ("Revised\x00 label".encode(), -4, 0)
                body, = db.execute(
                    "SELECT body FROM row_values WHERE workload='typed-board' AND row_key=?", (key,),
                ).fetchone()
                assert json.loads(body) == {"title": revise["title"], "priority": -4, "done": False}
                touched, = db.execute(
                    "SELECT prior_rows FROM event_batches WHERE workload='typed-board' ORDER BY sequence DESC LIMIT 1"
                ).fetchone()
                assert json.loads(touched)["tasks"][key] == initial
                counters = db.execute(
                    "SELECT (SELECT count(*) FROM receipts WHERE workload='typed-board'),"
                    "       (SELECT count(*) FROM event_batches WHERE workload='typed-board')"
                ).fetchone()
                assert counters == (14, 14)
                query = f"SELECT row_key FROM {table} WHERE visibility=0 AND scope='' ORDER BY {fields['priority']} DESC,row_key LIMIT 5"
                steps = db.execute("EXPLAIN QUERY PLAN " + query).fetchall()
                assert any("USING" in step[3] and "window_" in step[3] for step in steps), steps
                assert all("TEMP B-TREE" not in step[3] for step in steps), steps
                assert len(db.execute(query).fetchall()) == 5
                typed_window = window_work(
                    db, f"""SELECT row_key,{fields['title']},{fields['priority']},{fields['done']}
                        FROM {table} WHERE visibility=0 AND scope=''
                        ORDER BY {fields['priority']} DESC,row_key LIMIT 5""",
                    lambda row: (
                        row[0], {"title": row[1].decode(), "priority": row[2], "done": bool(row[3])},
                    ),
                )
                try:
                    db.execute("INSERT INTO rows VALUES('typed-board','','tasks','wrong','{}')")
                    raise AssertionError("Typed relation accepted a JSON copy")
                except sqlite3.IntegrityError:
                    pass
            inspected = json.loads(subprocess.check_output([binary, "--inspect-store", database]))
            assert next(item for item in inspected["instances"] if item["workload"] == "typed-board")["rows"] == 13
            mark(binary, "backup", database, backup)
            author.event("typed-board", "remove", {"id": key})
            assert all(task["$key"] != key for task in current(peer))

        with host(binary, database, operator, port):
            assert all(task["$key"] != key for task in current(author))
        mark(binary, "restore", backup, database)
        with host(binary, database, operator, port):
            assert current(author) == snapshot
            assert author.event("typed-board", "add", initial, event_id=event_id) == receipt
        legacy_window = assert_legacy_persists(binary, database, root / "old.sqlite", root / "old-op")
        assert typed_window[0] == legacy_window[0]
    print(json.dumps({
        "authoritativeBatches": 14,
        "durableReceipts": 14,
        "matchedWindowRows": len(typed_window[0]),
        "sqlite": sqlite3.sqlite_version,
        "typedWindowVmSteps": typed_window[1],
        "legacyWindowVmSteps": legacy_window[1],
        "typedPlan": typed_window[2],
        "legacyPlan": legacy_window[2],
    }, sort_keys=True))
    print("Typed authored storage: native scalar parity, indexed window, legacy rows, and restore")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
