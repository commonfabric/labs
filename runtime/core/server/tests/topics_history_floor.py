"""Exercise an indexed Topics wake below the durable retained-history floor."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
from tempfile import TemporaryDirectory
from time import monotonic

from http_acceptance import Actor, call
from installed_pattern import host
from view_demand import Stream
from view_parking import metrics, observe


def parked(operator):
    return observe(operator, lambda m: m["consumers"] == 0 and m["parkedViews"] == 1, 5)


def trim(database):
    with closing(sqlite3.connect(database)) as db, db:
        newest, = db.execute("SELECT max(sequence) FROM event_batches").fetchone()
        topics, = db.execute("SELECT max(sequence) FROM event_batches WHERE workload='topics'").fetchone()
        assert newest > topics
        removed = db.execute("DELETE FROM event_batches WHERE sequence<?", (newest,)).rowcount
        db.execute("DELETE FROM crr_batch_plan WHERE sequence<?", (newest,))
        db.execute("INSERT INTO crr_history_floor VALUES(1,?)", (newest,))
        assert db.execute("SELECT min(sequence) FROM event_batches").fetchone() == (newest,)
        return removed, newest


def check(binary):
    with TemporaryDirectory(dir="/tmp", prefix="row-topics-floor-") as folder:
        root = Path(folder)
        database, operator = root / "data.sqlite", root / "op"
        with host(binary, database, operator, 0) as (_, port):
            writer, peer = Actor(port), Actor(port)
            _, reader = call(port, "/api/session?role=reader")
            reader = reader.split(";")[0]
            for number in range(60):
                writer.event("topics", "file", {"title": f"Topic {number}", "body": "Public text"})
            call(port, "/api/topics/page", writer.cookie, {"shown": 100})
            first = Stream(port, writer.cookie, "topics")
            saved = first.snapshot
            assert len(saved["view"]["topics"]) == 60
            first.disconnect()
            baseline = parked(operator)

            # Advance the global batch sequence without changing the Topics
            # revision, so a rebuild cannot be attributed to ordinary invalidation.
            peer.event("lunch_poll", "join", {"name": "Floor fixture"})
            control = Stream(port, writer.cookie, "topics")
            assert control.snapshot == saved
            control.disconnect()
            before = parked(operator)
            assert before["preparations"] == baseline["preparations"]
            assert before["parkedRestores"] == baseline["parkedRestores"] + 1
            assert before["historyFloorDrops"] == 0
            removed, floor = trim(database)
            assert metrics(operator) == before

            start = monotonic()
            recovered = Stream(port, writer.cookie, "topics")
            wake_ms = (monotonic() - start) * 1000
            assert recovered.snapshot == saved
            after = metrics(operator)
            assert after["preparations"] == before["preparations"] + 1
            assert after["parkedRestores"] == before["parkedRestores"]
            assert after["historyFloorDrops"] == 1 and after["parkedBytes"] == 0
            other = Stream(port, peer.cookie, "topics")
            observer = Stream(port, reader, "topics")
            assert observer.snapshot["actor"]["role"] == "reader"
            assert other.snapshot["actor"]["id"] != recovered.snapshot["actor"]["id"]
            assert len(other.snapshot["view"]["topics"]) == len(observer.snapshot["view"]["topics"]) == 50
            assert other.snapshot["view"]["topics"] == recovered.snapshot["view"]["topics"][:50]
            before_reopen = call(port, "/api/view?workload=topics", writer.cookie)[0]["view"]
            for stream in (recovered, other, observer):
                stream.disconnect()
            parked(operator)

            again = Stream(port, writer.cookie, "topics")
            assert again.snapshot == saved
            recent = metrics(operator)
            assert recent["preparations"] == after["preparations"]
            assert recent["parkedRestores"] == after["parkedRestores"] + 1
            assert recent["historyFloorDrops"] == 1
            again.disconnect()

        with host(binary, database, operator, port):
            assert writer.view("topics") == before_reopen
            assert peer.view("topics")["topics"] == before_reopen["topics"][:50]
            observed, _ = call(port, "/api/view?workload=topics", reader)
            assert observed["actor"]["role"] == "reader"
            assert observed["view"]["topics"] == before_reopen["topics"][:50]
        print(json.dumps({
            "topics": 60, "trimmedBatches": removed, "historyFloor": floor,
            "coldWakeMs": round(wake_ms, 2), "floorDrops": after["historyFloorDrops"],
            "preparationDelta": after["preparations"] - before["preparations"],
            "retainedRestoreDelta": after["parkedRestores"] - before["parkedRestores"],
        }))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
