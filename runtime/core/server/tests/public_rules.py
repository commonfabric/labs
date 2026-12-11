"""Deliver, replay, and stop a public rule through the real target sequencer."""

import argparse
import fcntl
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import time
import uuid

from http_acceptance import call, running_process
from many_spaces import session

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, restore


def configure(root, rules=()):
    (root / "spaces.json").write_text(json.dumps({"spaces": ["source", "target"], "rules": rules}))


def file(port, space, cookie, title, body, status=200):
    return call(port, f"/spaces/{space}/api/event", cookie, {
        "id": str(uuid.uuid4()), "workload": "topics", "action": "file",
        "args": {"title": title, "body": body},
    }, status=status)[0]


def topic_titles(port, space, cookie):
    reply, _ = call(port, f"/spaces/{space}/api/view?workload=topics", cookie)
    return [row["title"] for row in reply["view"]["topics"]]


def fetch(db, statement):
    with sqlite3.connect("file:" + str(db) + "?mode=ro", uri=True) as reader:
        return reader.execute(statement).fetchall()


def await_outcomes(db, count):
    deadline = time.monotonic() + 8
    while True:
        rows = fetch(db, "SELECT outcome FROM row_public_feed WHERE outcome IS NOT NULL ORDER BY position")
        if len(rows) == count:
            return [json.loads(row[0]) for row in rows]
        assert time.monotonic() < deadline, rows
        time.sleep(0.02)


def pair(root, binary):
    configure(root)
    with running_process(binary, root) as (_, port):
        _, writer, source_id = session(port, "source")
        _, target_writer, target_id = session(port, "target")
        _, unrelated, _ = session(port, "source")
    rule = {
        "source":"source", "source_actor":source_id, "source_workload":"topics", "source_action":"file",
        "target":"target", "target_actor":target_id, "target_workload":"topics", "target_action":"file",
        "fields":{"title":"body","body":"title"},
    }
    return port, writer, target_writer, unrelated, rule


def recover(root, binary):
    port, writer, target_writer, unrelated, rule = pair(root, binary)
    configure(root, [rule])
    source = root / "source.sqlite"
    target = root / "target.sqlite"
    queued = root / "queued.sqlite"
    empty_target = root / "target-before.sqlite"

    # Keep the source in service while preventing target admission.
    backup(target, empty_target, binary=binary)
    with (root / "target.sqlite.writer.lock").open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        with running_process(binary, root, port) as (child, _):
            file(port, "source", unrelated, "Writer outside the configured rule", "Unrouted")
            assert fetch(source, "SELECT count(*) FROM row_public_feed") == [(0,)]
            assert file(port, "source", writer, "Durable source", "Delivered elsewhere")["ok"]
            assert fetch(source, "SELECT outcome FROM row_public_feed") == [(None,)]
            assert fetch(target, "SELECT count(*) FROM rows WHERE relation='topics'") == [(0,)]
            backup(source, queued, binary=binary)
            child.kill()
            child.wait(timeout=5)
    with running_process(binary, root, port):
        first, = await_outcomes(source, 1)
        assert first["status"] == 200
        assert topic_titles(port, "target", target_writer) == ["Delivered elsewhere"]
        assert fetch(target, "SELECT count(*) FROM row_public_inbox") == [(1,)]
        file(port, "source", writer, "Valid source-only title", "")
        _, refusal = await_outcomes(source, 2)
        direct = file(port, "target", target_writer, "", "Valid source-only title", status=422)
        assert refusal["status"] == 422 and refusal["reply"] == direct
        assert topic_titles(port, "target", target_writer) == ["Delivered elsewhere"]
        with sqlite3.connect(target) as db:
            db.execute("INSERT INTO session_observers(actor) VALUES(?)", (rule["target_actor"],))
        file(port, "source", writer, "Still authorized at source", "Refused at the target")
        _, _, role_refusal = await_outcomes(source, 3)
        direct = file(port, "target", target_writer, "Refused at the target",
                      "Still authorized at source", status=403)
        assert role_refusal["status"] == 403 and role_refusal["reply"]["error"]["code"] == direct["error"]["code"]
        assert topic_titles(port, "target", target_writer) == ["Delivered elsewhere"]
    restore(queued, source, binary=binary)
    with running_process(binary, root, port):
        assert await_outcomes(source, 1) == [first]
        assert topic_titles(port, "target", target_writer) == ["Delivered elsewhere"]
        assert fetch(target, "SELECT count(*) FROM row_public_inbox") == [(3,)]
    restore(empty_target, target, binary=binary)
    restore(queued, source, binary=binary)
    with running_process(binary, root, port):
        assert await_outcomes(source, 1) == [first]
        assert topic_titles(port, "target", target_writer) == []
        assert fetch(target, "SELECT count(*) FROM row_public_inbox") == [(3,)]


def bounded_cycle(root, binary):
    port, writer, target_writer, _, rule = pair(root, binary)
    back = {**rule, "source":"target", "target":"source",
            "source_actor":rule["target_actor"], "target_actor":rule["source_actor"]}
    configure(root, [rule, back])
    source = root / "source.sqlite"
    target = root / "target.sqlite"
    roots = [
        {"id": str(uuid.uuid4()), "workload": "topics", "action": "file",
         "args": {"title": title, "body": body}}
        for title, body in [("Cycle one", "Garden"), ("Cycle two", "Public")]
    ]

    def post(port, event):
        return call(port, "/spaces/source/api/event", writer, event)[0]

    def deliveries(db, count):
        await_outcomes(db, count)
        rows = fetch(db, "SELECT hops,payload,outcome FROM row_public_feed ORDER BY position")
        return [(hops, json.loads(payload), json.loads(outcome)) for hops, payload, outcome in rows]

    with running_process(binary, root, port):
        receipts = [post(port, event) for event in roots]
        assert all(receipt["ok"] for receipt in receipts)
        assert post(port, roots[0]) == receipts[0]
        before = (deliveries(source, 10), deliveries(target, 8))

    # Each authored operation swaps title and body. An even hop arrives
    # with the root values again, but keeps its own delivery identity.
    expectations = (([1, 3, 5, 7, 8], True), ([2, 4, 6, 8], False))
    for source_rows, (hops, terminal) in zip(before, expectations, strict=True):
        for event in roots:
            args = event["args"]
            swapped = {"title": args["body"], "body": args["title"]}
            payload = swapped if terminal else args
            chain = [(hop, result) for hop, projected, result in source_rows if projected == payload]
            assert [hop for hop, _ in chain] == hops
            statuses = [200] * 4 + ([422] if terminal else [])
            assert [result["status"] for _, result in chain] == statuses
            if terminal:
                assert chain[-1][1]["reply"]["error"]["code"] == "hop_limit"

    with running_process(binary, root, port):
        assert [post(port, event) for event in roots] == receipts
        assert (deliveries(source, 10), deliveries(target, 8)) == before
        assert sorted(topic_titles(port, "source", writer)) == sorted(
            [event["args"]["title"] for event in roots] * 5
        )
        assert sorted(topic_titles(port, "target", target_writer)) == sorted(
            [event["args"]["body"] for event in roots] * 4
        )
        assert fetch(source, "SELECT count(*) FROM row_public_inbox") == [(8,)]
        assert fetch(target, "SELECT count(*) FROM row_public_inbox") == [(8,)]


def independent_destinations(root, binary):
    settings = root / "spaces.json"
    layout = {"spaces": ["source", "blocked", "ready"]}
    settings.write_text(json.dumps(layout))
    with running_process(binary, root) as (_, port):
        _, writer, actor = session(port, "source")
        _, blocked, blocked_actor = session(port, "blocked")
        _, ready, ready_actor = session(port, "ready")
    common = {
        "source": "source", "source_actor": actor,
        "source_workload": "topics", "source_action": "file",
        "target_workload": "topics", "target_action": "file",
        "fields": {"title": "body", "body": "title"},
    }
    blocked_rule = {**common, "target": "blocked", "target_actor": blocked_actor}
    ready_rule = {**common, "target": "ready", "target_actor": ready_actor}
    settings.write_text(json.dumps({**layout, "rules": [blocked_rule, ready_rule]}))
    source = root / "source.sqlite"
    blocked_db = root / "blocked.sqlite"
    ready_db = root / "ready.sqlite"

    with (root / "blocked.sqlite.writer.lock").open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        with running_process(binary, root, port):
            for item in ("First", "Second"):
                assert file(port, "source", writer, "Local fairness", item)["ok"]
            assert [outcome["status"] for outcome in await_outcomes(source, 2)] == [200, 200]
            assert fetch(source, """
                SELECT target FROM row_public_feed WHERE outcome IS NULL ORDER BY position
            """) == [("blocked",), ("blocked",)]
            assert topic_titles(port, "ready", ready) == ["Second", "First"]
            assert fetch(blocked_db, "SELECT count(*) FROM row_public_inbox") == [(0,)]

    # Remove a grant while its events are pending. A worker for the remaining
    # route cannot deliver under the removed operation, even after restart.
    settings.write_text(json.dumps({**layout, "rules": [ready_rule]}))
    with running_process(binary, root, port):
        outcomes = await_outcomes(source, 4)
        assert sorted(outcome["status"] for outcome in outcomes) == [200, 200, 403, 403]
        assert [outcome["reply"]["error"]["code"] for outcome in outcomes if outcome["status"] == 403] == [
            "refused", "refused",
        ]
        assert topic_titles(port, "blocked", blocked) == []
        assert fetch(blocked_db, "SELECT count(*) FROM row_public_inbox") == [(0,)]
        assert fetch(ready_db, "SELECT count(*) FROM row_public_inbox") == [(2,)]


def check(binary):
    for scenario in (recover, bounded_cycle, independent_destinations):
        with tempfile.TemporaryDirectory(prefix="row-public-rules-") as directory:
            scenario(Path(directory), binary)
    print("Passed live public two-commit delivery, writer admission, restart/restore replay, hop bound and destination isolation")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
