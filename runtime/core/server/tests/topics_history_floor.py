"""Exercise an indexed Topics wake below the durable retained-history floor."""

import argparse
from contextlib import closing
import json
from pathlib import Path
from random import Random
import sqlite3
from tempfile import TemporaryDirectory
from time import monotonic
from uuid import UUID

from http_acceptance import Actor, call
from installed_pattern import host
from view_demand import Stream
from view_parking import metrics, observe


def parked(operator):
    return observe(operator, lambda m: m["consumers"] == 0 and m["parkedViews"] == 1, 5)


def trim(database, workload="topics"):
    with closing(sqlite3.connect(database)) as db, db:
        newest, = db.execute("SELECT max(sequence) FROM event_batches").fetchone()
        before, = db.execute(
            "SELECT max(sequence) FROM event_batches WHERE workload=?", (workload,),
        ).fetchone()
        assert newest > before
        removed = db.execute("DELETE FROM event_batches WHERE sequence<?", (newest,)).rowcount
        db.execute("DELETE FROM crr_batch_plan WHERE sequence<?", (newest,))
        db.execute("INSERT INTO crr_history_floor VALUES(1,?)", (newest,))
        assert db.execute("SELECT min(sequence) FROM event_batches").fetchone() == (newest,)
        return removed, newest


def generated_board(database, writer, peer, reader, seed=10481):
    """Recompute visible windows using submitted events and durable admitted times."""
    rng = Random(seed)
    topics, links = {}, set()
    serial = 0

    def send(actor, action, args, *, status=200):
        nonlocal serial
        serial += 1
        event_id = str(UUID(int=serial, version=4))
        receipt = actor.event("topics", action, args, event_id=event_id, status=status)
        with closing(sqlite3.connect(f"{database}.restore.sqlite")) as db:
            key = json.dumps(["topics", "", actor.id, action, event_id], separators=(",", ":"))
            row = db.execute("SELECT time_millis FROM admitted_times WHERE event_key=?", (key,)).fetchone()
        return receipt, row[0] if row else None, event_id

    def expected(limit):
        board = sorted(topics.values(),
                       key=lambda row: (row["activity"]["lastActivityAt"], row["number"]),
                       reverse=True)[:limit]
        visible = {row["$key"] for row in board}
        related = sorted({target for source, target in links if source in visible and target not in visible})
        return board, [{"key": key, "number": topics[key]["number"], "title": topics[key]["title"]}
                       for key in related]

    def assert_view(view, limit):
        board, summaries = expected(limit)
        assert view["topics"] == board, (seed, serial, limit)
        assert view.get("referencedTopics", []) == summaries, (seed, serial, limit, summaries)

    def compare():
        assert_view(writer.view("topics"), 100)
        assert_view(peer.view("topics"), 50)
        response, _ = call(writer.port, "/api/view?workload=topics", reader)
        assert response["actor"]["role"] == "reader"
        assert_view(response["view"], 50)

    # The server mints row keys. Recover only that input to the independent
    # oracle from the ordinary relation, never from the tested board/index.
    for number in range(1, 102):
        title = f"Generated topic {number}"
        body = f"Fixture body {rng.randrange(10_000)}"
        _, time, _ = send(writer, "file", {"title": title, "body": body})
        with closing(sqlite3.connect(database)) as db:
            (key,), = db.execute(
                "SELECT row_key FROM row_values WHERE workload='topics' AND scope='' "
                "AND relation='topics' AND json_extract(body,'$.number')=?", (number,),
            )
        assert time and key not in topics
        topics[key] = {
            "$key": key, "title": title, "body": body, "number": number,
            "activity": {"createdAt": time, "lastActivityAt": time,
                         "commentCount": 0, "commentRevision": 0},
        }

    call(writer.port, "/api/topics/page", writer.cookie, {"shown": 100})
    compare()
    source = expected(50)[0][0]["$key"]
    target = expected(100)[0][-1]["$key"]
    omitted = next(key for key, topic in topics.items() if topic["number"] == 1)
    assert target != omitted
    for destination in (target, omitted):
        send(writer, "addReference", {"sourceId": source, "targetId": destination})
        links.add((source, destination))
    second_source = expected(50)[0][1]["$key"]
    send(writer, "addReference", {"sourceId": second_source, "targetId": omitted})
    links.add((second_source, omitted))
    hidden_destination = next(key for key, topic in topics.items() if topic["number"] == 3)
    send(writer, "addReference", {"sourceId": target, "targetId": hidden_destination})
    links.add((target, hidden_destination))
    compare()
    assert {summary["key"] for summary in expected(50)[1]} == {target, omitted}
    assert [summary["key"] for summary in expected(100)[1]] == [omitted]

    # Rename an otherwise off-window linked target. The same transaction
    # changes its summary text and promotes it into the window.
    title = "Renamed boundary target"
    _, time, _ = send(writer, "renameTopic", {"topicId": target, "title": title})
    assert time
    activity = topics[target]["activity"]
    activity["lastActivityAt"] = max(activity["lastActivityAt"], time)
    activity["commentRevision"] += 1
    topics[target]["title"] = title
    compare()
    assert {summary["key"] for summary in expected(50)[1]} == {omitted, hidden_destination}

    call(writer.port, "/api/event", reader, {
        "id": str(UUID(int=0, version=4)), "workload": "topics", "action": "renameTopic",
        "args": {"topicId": target, "title": "Observer must not change this"},
    }, status=403)
    compare()

    for turn in range(8):
        # Select outside the current default window, then exercise its
        # activity bump and an off-window join change for two page sizes.
        current = {row["$key"] for row in expected(50)[0]}
        key = omitted if turn == 0 else rng.choice(sorted(topics.keys() - current))
        actor, other = (writer, peer) if turn % 2 == 0 else (peer, writer)
        args = {"topicId": key, "body": f"Comment {turn}"}
        _, time, _ = send(actor, "addComment", args)
        with closing(sqlite3.connect(database)) as db:
            (comment,), = db.execute(
                "SELECT row_key FROM row_values WHERE workload='topics' AND scope='' "
                "AND relation='comments' AND json_extract(body,'$.body')=?", (args["body"],),
            )
        activity = topics[key]["activity"]
        activity["lastActivityAt"] = max(activity["lastActivityAt"], time)
        activity["commentCount"] += 1
        activity["commentRevision"] += 1
        assert key in {row["$key"] for row in expected(50)[0]}
        compare()

        address = {"topicId": key, "commentId": comment}
        send(other, "retractComment", address, status=422)
        compare()
        receipt, time, retry = send(actor, "retractComment", address)
        activity["lastActivityAt"] = max(activity["lastActivityAt"], time)
        activity["commentCount"] -= 1
        activity["commentRevision"] += 1
        compare()
        assert actor.event("topics", "retractComment", address, event_id=retry) == receipt
        compare()

    return assert_view, (actor, address, retry, receipt)


def check(binary):
    with TemporaryDirectory(dir="/tmp", prefix="row-topics-floor-") as folder:
        root = Path(folder)
        database, operator = root / "data.sqlite", root / "op"
        with host(binary, database, operator, 0) as (_, port):
            writer, peer = Actor(port), Actor(port)
            _, reader = call(port, "/api/session?role=reader")
            reader = reader.split(";")[0]
            assert_view, last_retraction = generated_board(database, writer, peer, reader)
            first = Stream(port, writer.cookie, "topics")
            saved = first.snapshot
            assert_view(saved["view"], 100)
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
            actor, address, retry, receipt = last_retraction
            assert actor.event("topics", "retractComment", address, event_id=retry) == receipt
            assert writer.view("topics") == before_reopen
            assert_view(writer.view("topics"), 100)
            assert_view(peer.view("topics"), 50)
            observed, _ = call(port, "/api/view?workload=topics", reader)
            assert observed["actor"]["role"] == "reader"
            assert_view(observed["view"], 50)
        print(json.dumps({
            "topics": 101, "seed": 10481, "generatedCommentPairs": 8, "trimmedBatches": removed, "historyFloor": floor,
            "coldWakeMs": round(wake_ms, 2), "floorDrops": after["historyFloorDrops"],
            "preparationDelta": after["preparations"] - before["preparations"],
            "retainedRestoreDelta": after["parkedRestores"] - before["parkedRestores"],
        }))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
