"""Check independently authored, workload-keyed ranking against exact record clocks."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from contextlib import closing
from pathlib import Path
import sqlite3
from statistics import median
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from topics_history_floor import trim
from view_demand import Stream
from view_parking import metrics, observe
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
        "note": "Equipment maintenance",
        "maintenance": {"lastActivityAt": row["serviced"]},
    } for row in expect]
    return board


def verify_retained_floor(database, operator, writer, viewer):
    def idle():
        return observe(operator, lambda state: state["consumers"] == 0, 5)

    first = Stream(viewer.port, viewer.cookie, NAMES[0])
    saved = first.snapshot
    first.disconnect()
    before = idle()
    writer.event(NAMES[1], "service", {"key": "floor-probe", "label": "Other cabinet", "serial": 0})
    reused = Stream(viewer.port, viewer.cookie, NAMES[0])
    assert reused.snapshot == saved
    reused.disconnect()
    control = idle()
    assert control["preparations"] == before["preparations"]
    assert control["parkedRestores"] == before["parkedRestores"] + 1

    trim(database, NAMES[0])
    cold = Stream(viewer.port, viewer.cookie, NAMES[0])
    try:
        assert cold.snapshot == saved
        after = metrics(operator)
        assert after["preparations"] == control["preparations"] + 1, (control, after)
        assert after["parkedRestores"] == control["parkedRestores"]
        assert after["historyFloorDrops"] == control["historyFloorDrops"] + 1
    finally:
        cold.disconnect()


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
            for invalid_change in ({"clock": "title"}, {"window": "other"}, {"output": "title"}, {"clockRelation": "equipment"}):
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
            search = "/api/search?" + urlencode({"workload": NAMES[0], "query": "tool"})
            hits = call(port, search, viewer.cookie)[0]["hits"]
            assert {hit["key"] for hit in hits} == set(keys)
            clocks = {key: record(viewer, NAMES[0], key)["serviced"] for key in keys}
            assert all(hit["maintenance"] == {"lastActivityAt": clocks[hit["key"]]} for hit in hits)
            other_search = "/api/search?" + urlencode({"workload": NAMES[1], "query": "tool"})
            assert call(port, other_search, viewer.cookie)[0]["hits"] == []
            other = verify(viewer, NAMES[1], keys[:1])
            assert other[0]["title"] == "Independent"
            event = str(uuid4())
            args = {"key": keys[0], "label": "Recalibrated", "serial": 100}
            with subscribe(viewer, NAMES[0]) as stream:
                saved = writer.event(NAMES[0], "service", args, event_id=event)
                stream.delta(saved["revision"])
                assert stream.state["view"]["cabinet"][0]["title"] == args["label"]
            after = verify(viewer, NAMES[0], keys)
            query = "/api/search?" + urlencode({"workload": NAMES[0], "query": "Recalibrated"})
            hits = call(port, query, viewer.cookie)[0]["hits"]
            assert [hit["key"] for hit in hits] == [keys[0]]
            assert hits[0]["maintenance"] == after[0]["maintenance"]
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
            # An actor who can log service may move the public rank, but cannot
            # replace a different actor's canonical equipment row.
            candidate = keys[0]
            prior = record(viewer, NAMES[0], candidate)
            viewer.event(NAMES[0], "service", {"key": candidate, "label": "Wrong owner", "serial": 0}, status=422)
            before_log = viewer.view(NAMES[0])["cabinet"]
            assert before_log[0]["$key"] != candidate
            with subscribe(viewer, NAMES[0]) as stream:
                logged = pager.event(NAMES[0], "logInspection", {"key": candidate})
                stream.delta(logged["revision"])
                first = stream.state["view"]["cabinet"][0]
            assert first["$key"] == candidate
            assert first["maintenance"]["lastActivityAt"] > prior["serviced"]
            assert record(viewer, NAMES[0], candidate) == prior
            verify_retained_floor(database, operator, writer, viewer)
    print("Two authored aliases maintain exact host-clock ordering and isolation across edits, deletes, receipts and reopen")


def measure_board(binary):
    """Measure the full fifty-card authenticated reply and its indexed seek."""
    with TemporaryDirectory(dir="/tmp", prefix="row-board-scale-") as directory:
        database = Path(directory) / "board.sqlite"
        with host(binary, database, Path(directory) / "op", 0) as (_, port):
            actor = Actor(port)
            prior = 0
            for size in (100, 1000, 10000):
                def file(index):
                    actor.event("topics", "file", {"title": f"Review assembly {index}", "body": "Indexed activity sample"})

                with ThreadPoolExecutor(max_workers=16) as workers:
                    list(workers.map(file, range(prior, size)))
                prior = size
                samples = []
                for sample in range(23):
                    start = perf_counter()
                    topics = actor.view("topics")["topics"]
                    elapsed = (perf_counter() - start) * 1000
                    assert len(topics) == 50
                    assert len({row["$key"] for row in topics}) == 50
                    order = [(row["activity"]["lastActivityAt"], row["number"]) for row in topics]
                    assert order == sorted(order, reverse=True)
                    if sample >= 3:
                        samples.append(elapsed)
                with closing(sqlite3.connect(database)) as db:
                    sql = """SELECT row_key,stamp,metadata
                        FROM row_activity_rank INDEXED BY row_activity_rank_order
                        WHERE workload=?1 ORDER BY stamp DESC,position DESC,row_key LIMIT ?2 OFFSET ?3"""
                    plan = db.execute("EXPLAIN QUERY PLAN " + sql, ("topics", 51, 0)).fetchall()
                    assert any("row_activity_rank_order" in row[-1] for row in plan), plan
                    steps = 0

                    def tick():
                        nonlocal steps
                        steps += 1
                        return 0

                    db.set_progress_handler(tick, 1)
                    ranked = db.execute(sql, ("topics", 51, 0)).fetchall()
                    assert len(ranked) == 51
                    assert [row[0] for row in ranked[:50]] == [row["$key"] for row in topics]
                print(json.dumps({"topicRows": size, "sqlSteps": steps, "samples": len(samples),
                                  "medianMs": round(median(samples), 3), "p95Ms": round(sorted(samples)[18], 3)}),
                      flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    parser.add_argument("--scale", action="store_true")
    args = parser.parse_args()
    if args.scale:
        measure_board(args.binary.resolve())
    else:
        check(args.binary.resolve(), args.browser)
