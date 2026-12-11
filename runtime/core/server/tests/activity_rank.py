"""Check independently authored, workload-keyed ranking against exact record clocks."""

import argparse
import json
from contextlib import closing
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from view_subscription import subscribe

NAMES = "service-history", "backup-cabinet"


def record(actor, workload, key):
    path = "/api/item?" + urlencode({"workload": workload, "key": key})
    return call(actor.port, path, actor.cookie)[0]["item"]


def reference(actor, workload, keys):
    rows = [record(actor, workload, key) for key in keys]
    return sorted(rows, key=lambda row: (-row["serviced"], -row["serial"], row["key"]))[:2]


def verify(actor, workload, keys):
    expect = reference(actor, workload, keys)
    board = actor.view(workload)["cabinet"]
    assert board == [{
        "$key": row["key"],
        "title": row["title"],
        "serial": row["serial"],
        "serviced": row["serviced"],
        "maintenance": {"lastActivityAt": row["serviced"]},
    } for row in expect]
    return board


def check(binary, browser=False):
    with TemporaryDirectory(dir="/tmp", prefix="row-activity-rank-") as directory:
        folder = Path(directory)
        database = folder / "cabinet.sqlite"
        operator = folder / "op"
        source = ROOT / "row-patterns/samples/maintenance-ranking.tsx"
        artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Maintenance ranking")
        with host(binary, database, operator, 0) as (_, port):
            for name in NAMES:
                loader.install(operator, "default", name, artifact)
            for invalid_change in ({"clock": "title"}, {"window": "other"}, {"output": "title"}):
                invalid = json.loads(artifact)
                invalid["display"]["publicActivityWindow"].update(invalid_change)
                try:
                    loader.install(operator, "default", "invalid-order", json.dumps(invalid).encode())
                except ValueError as error:
                    assert "Invalid checked public activity window" in str(error)
                else:
                    raise AssertionError("Invalid activity window was accepted")

            writer, viewer, pager = [Actor(port) for _ in range(3)]
            keys = []
            for index in range(4):
                key = f"tool-{index}"
                keys.append(key)
                # Position decreases as the host event times advance.
                writer.event(NAMES[0], "service", {"key": key, "label": key, "serial": 100-index})
            writer.event(NAMES[1], "service", {"key": keys[0], "label": "Independent", "serial": 11})
            page = "/api/activity/page"
            change = {"workload": NAMES[0], "shown": 4}
            call(port, page, body=change, status=401)
            call(port, page, pager.cookie, {**change, "workload": "home"}, status=404)
            call(port, page, pager.cookie, {**change, "shown": 258}, status=422)
            call(port, page, pager.cookie, change)
            assert len(pager.view(NAMES[0])["cabinet"]) == 4
            assert pager.view(NAMES[0])["windowPaging"]["shown"] == 4
            assert pager.view(NAMES[1])["windowPaging"]["shown"] == 2
            before = verify(viewer, NAMES[0], keys)
            assert before[0]["serviced"] >= before[1]["serviced"]
            other = verify(viewer, NAMES[1], keys[:1])
            assert other[0]["title"] == "Independent"
            event = str(uuid4())
            args = {"key": keys[0], "label": "Recalibrated", "serial": 100}
            with subscribe(viewer, NAMES[0]) as stream:
                saved = writer.event(NAMES[0], "service", args, event_id=event)
                stream.delta(saved["revision"])
                assert stream.state["view"]["cabinet"][0]["title"] == args["label"]
            after = verify(viewer, NAMES[0], keys)
            assert verify(viewer, NAMES[1], keys[:1]) == other
            before_delete = after[0]["$key"]
            writer.event(NAMES[0], "remove", {"key": before_delete})
            keys.remove(before_delete)
            remaining = verify(viewer, NAMES[0], keys)

        with closing(sqlite3.connect(database)) as db:
            indexed = db.execute("""
                EXPLAIN QUERY PLAN SELECT row_key,stamp,metadata FROM row_activity_rank
                INDEXED BY row_activity_rank_order WHERE workload=?
                ORDER BY stamp DESC,position DESC,row_key LIMIT ?
            """, (NAMES[0], 2)).fetchall()
            assert len(indexed) == 1 and "USING INDEX row_activity_rank_order" in indexed[0][-1], indexed
            assert db.execute("SELECT count(*) FROM row_activity_rank WHERE workload=?", (NAMES[0],)).fetchone() == (3,)
        with host(binary, database, operator, port):
            assert verify(viewer, NAMES[0], keys) == remaining
            assert verify(viewer, NAMES[1], [args["key"]]) == other
            assert writer.event(NAMES[0], "service", args, event_id=event) == saved
            assert verify(viewer, NAMES[0], keys) == remaining
            assert len(pager.view(NAMES[0])["cabinet"]) == 3
            assert pager.view(NAMES[0])["windowPaging"]["shown"] == 4
            if browser:
                subprocess.run(
                    ["node", "runtime/row-client/test/activity-rank.cjs", f"http://127.0.0.1:{port}/"],
                    check=True, timeout=60, cwd=ROOT,
                )
    print("Two authored aliases maintain exact host-clock ordering and isolation across edits, deletes, receipts and reopen")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.browser)
