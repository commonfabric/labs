"""Verify indexed public edit overlays through an independent authored journal."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import statistics
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

NAME = "maintenance-journal"
SOURCE = ROOT / "row-patterns/samples/maintenance-journal.tsx"


def detail(port, cookie, parent="bench", page=None, status=200):
    params = {"workload": NAME, "key": parent}
    if page is not None:
        params["childPage"] = page
    return call(port, "/api/item?" + urlencode(params), cookie, status=status)[0]


def post(actor, clock, text, parent="bench"):
    return actor.event(NAME, "log", {"machine": parent, "note": text, "logged": clock})


def correction(row, text, removed=False, parent="bench"):
    return {
        "entry": row["id"], "machine": parent, "removed": removed,
        "replacement": text, "amended": 1764591400000,
    }


def sql_evidence(database):
    statements = {
        "count": ("SELECT visible FROM row_public_edited_count WHERE workload=? AND parent=?", (NAME, "bench"), "PRIMARY KEY"),
        "first50": (
            """SELECT row_key,change_key FROM row_public_edited_entry WHERE workload=? AND parent=? AND live=1
               ORDER BY clock,row_key LIMIT ? OFFSET ?""", (NAME, "bench", 50, 0), "row_public_edited_visible",
        ),
    }
    evidence = {}
    with closing(sqlite3.connect(database)) as connection:
        for mode, (sql, arguments, expected) in statements.items():
            plan = connection.execute("EXPLAIN QUERY PLAN " + sql, arguments).fetchall()
            assert len(plan) == 1 and expected in plan[0][-1], plan
            steps = 0
            def tick():
                nonlocal steps
                steps += 1
                return 0
            connection.set_progress_handler(tick, 1)
            rows = connection.execute(sql, arguments).fetchall()
            connection.set_progress_handler(None, 0)
            evidence[mode] = {"steps": steps, "resultRows": len(rows)}
    return evidence


def exercise(binary, artifact, database, operator, browser):
    with host(binary, database, operator, 0) as (_, port):
        assert loader.install(operator, "default", NAME, artifact)["installed"]
        invalid = json.loads(artifact)
        invalid["display"]["publicItemEditedWindow"]["changes"]["retired"] = "amended"
        del invalid["display"]["template"]
        try:
            loader.install(operator, "default", "bad-journal", json.dumps(invalid))
        except ValueError as error:
            assert "overlay window" in str(error)
        else:
            raise AssertionError("Installed a non-boolean retirement binding")
        writer, peer = Actor(port), Actor(port)
        _, reader_header = call(port, "/api/session?role=reader")
        reader = reader_header.split(";")[0]
        for i, label in enumerate(["First fitting", "Pressure check", "Belt tension", "Calibrated stops"]):
            post(writer, i + 1, label)
        post(peer, 1, "Unrelated press check", parent="press")
        initial = detail(port, reader, page=0)
        assert initial["childPage"] == {"index": 0, "pageSize": 2, "total": 4}
        assert [row["body"] for row in initial["item"]["journal"]["entries"]] == ["First fitting", "Pressure check"]
        late = detail(port, reader, page=1)["item"]["journal"]["entries"]
        assert [row["body"] for row in late] == ["Belt tension", "Calibrated stops"]
        malicious = str(uuid4())
        edit = correction(late[0], "Adjusted belt")
        denial = peer.event(NAME, "correct", edit, event_id=malicious, status=422)
        assert denial["error"]["code"] == "refused"
        assert peer.event(NAME, "correct", edit, event_id=malicious, status=422) == denial
        writer.event(NAME, "correct", {**edit, "machine": "press"}, status=422)
        received = str(uuid4())
        receipt = writer.event(NAME, "correct", edit, event_id=received)
        edited = detail(port, reader, page=1)
        assert edited["childPage"]["total"] == 4
        assert edited["item"]["journal"]["entries"][0] == {**late[0], "body": "Adjusted belt", "editedAt": edit["amended"]}
        if browser:
            subprocess.run(
                ["node", "runtime/row-client/test/maintenance-journal.cjs"],
                input=json.dumps({"origin": f"http://127.0.0.1:{port}", "reader": reader,
                                  "writer": writer.cookie, "remove": correction(late[0], "Adjusted belt", True)}),
                cwd=ROOT, text=True, check=True, timeout=45,
            )
        else:
            writer.event(NAME, "correct", correction(late[0], "Adjusted belt", True))
        final = detail(port, reader, page=1)
        assert final["childPage"] == {"index": 1, "pageSize": 2, "total": 3}
        assert final["item"]["journal"]["count"] == 3
        assert [row["body"] for row in final["item"]["journal"]["entries"]] == ["Calibrated stops"]
        assert detail(port, reader, "press", page=0)["item"]["journal"]["count"] == 1
        assert len(detail(port, reader)["item"]["journal"]["entries"]) == 3
        with closing(sqlite3.connect(database)) as connection, connection:
            connection.execute("INSERT INTO crr_label_position(space) VALUES('fixture')")
        detail(port, reader, page=0, status=409)
        writer.event(NAME, "correct", correction(late[0], "Labeled change"), status=422)
        with closing(sqlite3.connect(database)) as connection, connection:
            connection.execute("DELETE FROM crr_label_position WHERE space='fixture'")

    with closing(sqlite3.connect(database)) as connection, connection:
        connection.execute("UPDATE row_public_edited_bindings SET revision=-1 WHERE workload=?", (NAME,))
        connection.execute("DELETE FROM row_public_edited_count WHERE workload=?", (NAME,))
    with host(binary, database, operator, port) as (_, port):
        assert writer.event(NAME, "correct", edit, event_id=received) == receipt
        assert peer.event(NAME, "correct", edit, event_id=malicious, status=422) == denial
        assert detail(port, reader, page=1) == final
    print("Independent authored history preserved order, counts, ownership, tombstones, exact retry and indexed reopen")


def scale(binary, artifact, database, operator):
    with host(binary, database, operator, 0) as (_, port):
        assert loader.install(operator, "default", NAME, artifact)["installed"]
        actor = Actor(port)
        start = 0
        withdrawn = 0
        for size in [100, 1000, 10000]:
            with ThreadPoolExecutor(max_workers=16) as pool:
                list(pool.map(lambda i: post(actor, i + 1, f"Synthetic entry {i + 1}"), range(start, size)))
            active = detail(port, actor.cookie)["item"]["journal"]["entries"]
            assert len(active) == size - withdrawn
            actor.event(NAME, "correct", correction(active[0], "Adjusted fixture"))
            actor.event(NAME, "correct", correction(active[-1], "Withdrawn fixture", True))
            withdrawn += 1
            expected = size - withdrawn
            samples = []
            for index in range(23):
                started = perf_counter()
                page = detail(port, actor.cookie, page=0)
                elapsed = (perf_counter() - started) * 1000
                assert page["childPage"]["total"] == expected
                assert page["item"]["journal"]["entries"][0]["body"] == "Adjusted fixture"
                if index >= 3:
                    samples.append(elapsed)
            print(json.dumps({"sourceRows": size, "visible": expected, "samples": len(samples),
                              "medianMs": round(statistics.median(samples), 3),
                              "sql": sql_evidence(database)}), flush=True)
            start = size


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    parser.add_argument("--scale", action="store_true")
    args = parser.parse_args()
    artifact = loader.compile_source(SOURCE, SOURCE.with_suffix(".lock.json"), "Maintenance journal")
    with TemporaryDirectory(prefix="edited-window-") as folder, TemporaryDirectory(
        prefix="edited-window-op-", dir="/tmp"
    ) as operator:
        db = Path(folder) / "rows.sqlite"
        if args.scale:
            scale(args.binary.resolve(), artifact, db, Path(operator))
        else:
            exercise(args.binary.resolve(), artifact, db, Path(operator), args.browser)
