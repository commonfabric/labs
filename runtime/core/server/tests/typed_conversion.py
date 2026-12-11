"""Rehearse a stopped JSON-to-typed cutover of one populated installed relation."""

import argparse
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import host, loader
from typed_installation import artifact, current, mark, physical, window_work


def command(binary, db, digest):
    return subprocess.run(
        [binary, "--convert-typed-relation", db, "typed-board", "tasks", digest],
        capture_output=True, text=True, check=False, timeout=30,
    )


def clone(source, dest):
    for suffix in ("", ".restore.sqlite"):
        with sqlite3.connect(str(source) + suffix) as src:
            with sqlite3.connect(str(dest) + suffix) as dst:
                src.backup(dst)


def contents(db):
    return {
        (workload, scope, relation, key): json.loads(body)
        for workload, scope, relation, key, body in db.execute(
            """SELECT workload,scope,relation,row_key,body FROM row_values
               WHERE workload IN ('typed-board','typed-board-sibling')"""
        )
    }


def check(binary, population):
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-convert-") as folder:
        root = Path(folder)
        source, legacy, snapshot = (root / name for name in ("source.db", "legacy.db", "backup.db"))
        operator = root / "op"
        payload = artifact("typed-board")
        initial = {"title": "Before\x00cutover ✨", "priority": 2**45, "done": True}
        retry = str(uuid4())
        with host(binary, source, operator, 0) as (_, port):
            digest = loader.install(operator, "default", "typed-board", payload)["digest"]
            loader.install(operator, "default", "typed-board-sibling", payload)
            writer = Actor(port)
            reader = Actor(port)
            _, cookie = call(port, "/api/session?role=reader")
            reader.cookie = cookie.split(";")[0]
            original = writer.event("typed-board", "add", initial, event_id=retry)
            writer.event("typed-board-sibling", "add", initial)
            denied = command(binary, source, digest)
            assert denied.returncode != 0 and "Another row server owns this database" in denied.stderr, denied

        clone(source, legacy)
        with sqlite3.connect(legacy) as db:
            all_rows = contents(db)
            tables = [physical(db, name)[0] for name in ("typed-board", "typed-board-sibling")]
            db.execute("DROP VIEW row_values")
            for table in tables:
                db.execute(f"DROP TRIGGER {table}_no_json_insert")
                db.execute(f"DROP TRIGGER {table}_no_json_rekey")
                db.execute(f"DROP TABLE {table}")
            db.execute("DELETE FROM crr_primitive_layout")
            db.executemany("INSERT INTO rows VALUES(?,?,?,?,?)", [
                (*key, json.dumps(body)) for key, body in all_rows.items()
            ])
            db.executemany(
                "INSERT INTO rows VALUES('typed-board','','tasks',?,?)",
                (
                    (f"legacy-{n:08}", json.dumps({"title": f"Legacy {n}", "done": n % 2 == 0, "priority": n}))
                    for n in range(population)
                ),
            )
            db.execute("PRAGMA user_version=1")

        with host(binary, legacy, operator, port):
            # Ordinary startup and exact reinstall preserve the legacy backing.
            assert loader.install(operator, "default", "typed-board", payload)["installed"] is False
            before = call(port, "/api/view?workload=typed-board", writer.cookie)[0]
            assert current(reader) == before["view"]["tasks"]
            assert writer.event("typed-board", "add", initial, event_id=retry) == original
        with sqlite3.connect(legacy) as db:
            expected = contents(db)
            assert len(expected) == population + 2
            assert db.execute("SELECT count(*) FROM crr_primitive_layout").fetchone() == (0,)
            legacy_window = window_work(
                db,
                """SELECT row_key,body FROM rows WHERE workload='typed-board' AND scope=''
                   AND relation='tasks' ORDER BY json_extract(body,'$."priority"') DESC,row_key LIMIT 5""",
                lambda row: (row[0], json.loads(row[1])),
            )

        corrupt = root / "corrupt.db"
        clone(legacy, corrupt)
        with sqlite3.connect(corrupt) as db:
            db.execute("INSERT INTO rows VALUES('typed-board','','tasks','zz-bad',?)", (
                '{"title":"out of range","done":true,"priority":9007199254740992}',
            ))
        denied = command(binary, corrupt, digest)
        assert denied.returncode != 0 and "Invalid existing row" in denied.stderr, denied
        with sqlite3.connect(corrupt) as db:
            assert db.execute("SELECT count(*) FROM rows WHERE workload='typed-board'").fetchone() == (population + 2,)
            assert db.execute("SELECT count(*) FROM crr_primitive_layout").fetchone() == (0,)
            assert db.execute("SELECT count(*) FROM sqlite_schema WHERE name=?", (tables[0],)).fetchone() == (0,)
            assert db.execute("PRAGMA user_version").fetchone() == (1,)

        with sqlite3.connect(legacy) as db:
            db.execute("""CREATE TRIGGER interrupted_conversion BEFORE INSERT ON crr_primitive_layout
                          WHEN NEW.workload='typed-board'
                          BEGIN SELECT RAISE(ABORT,'fixture interruption'); END""")
        denied = command(binary, legacy, digest)
        assert denied.returncode != 0 and "fixture interruption" in denied.stderr, denied
        with sqlite3.connect(legacy) as db:
            assert contents(db) == expected
            assert db.execute("SELECT count(*) FROM crr_primitive_layout").fetchone() == (0,)
            assert db.execute("SELECT count(*) FROM sqlite_schema WHERE name=?", (tables[0],)).fetchone() == (0,)
            db.execute("DROP TRIGGER interrupted_conversion")

        protected = root / "protected.db"
        clone(legacy, protected)
        with sqlite3.connect(protected) as db:
            db.execute("INSERT INTO crr_confidentiality VALUES('typed-board',1,?)", (
                b'[[{"user":"fixture"}]]',
            ))
        denied = command(binary, protected, digest)
        assert denied.returncode != 0 and "requires an unlabeled store" in denied.stderr, denied
        assert command(binary, legacy, "0" * 64).returncode != 0

        start = time.monotonic()
        converted = command(binary, legacy, digest)
        elapsed_ms = (time.monotonic() - start) * 1000
        assert converted.returncode == 0, converted.stderr
        assert json.loads(converted.stdout) == {
            "workload": "typed-board", "relation": "tasks", "digest": digest,
            "converted": True, "rows": population + 1,
        }
        assert not json.loads(command(binary, legacy, digest).stdout)["converted"]
        with sqlite3.connect(legacy) as db:
            assert contents(db) == expected
            assert db.execute("SELECT count(*) FROM rows WHERE workload='typed-board'").fetchone() == (0,)
            assert db.execute("SELECT count(*) FROM rows WHERE workload='typed-board-sibling'").fetchone() == (1,)
            table, fields = physical(db)
            typed_window = window_work(
                db,
                f"""SELECT row_key,{fields['title']},{fields['priority']},{fields['done']}
                    FROM {table} WHERE visibility=0 AND scope=''
                    ORDER BY {fields['priority']} DESC,row_key LIMIT 5""",
                lambda row: (row[0], {"title": row[1].decode(), "priority": row[2], "done": bool(row[3])}),
            )
            assert typed_window[0] == legacy_window[0]
            assert all(
                any("window_" in detail for detail in window[2])
                for window in (legacy_window, typed_window)
            ), (legacy_window[2], typed_window[2])

        mark(binary, "backup", legacy, snapshot)
        with host(binary, legacy, operator, port):
            assert call(port, "/api/view?workload=typed-board", writer.cookie)[0] == before
            assert current(reader) == before["view"]["tasks"]
            assert writer.event("typed-board", "add", initial, event_id=retry) == original
            writer.event("typed-board", "add", {**initial, "priority": 1}, event_id=retry, status=409)
            reader.event("typed-board", "add", initial, status=403)
            writer.event("typed-board", "add", {**initial, "title": "After cutover", "priority": 2**46})
            assert current(reader)[0]["title"] == "After cutover"
        mark(binary, "restore", snapshot, legacy)
        with host(binary, legacy, operator, port):
            assert current(reader) == before["view"]["tasks"]
            assert writer.event("typed-board", "add", initial, event_id=retry) == original
        print(json.dumps({
            "rows": population + 1, "stoppedCutoverMs": round(elapsed_ms, 2),
            "windowRows": len(typed_window[0]), "typedSqliteVmSteps": typed_window[1],
            "legacySqliteVmSteps": legacy_window[1],
        }, sort_keys=True))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--population", type=int, default=10_000)
    args = parser.parse_args()
    check(args.binary.resolve(), args.population)
