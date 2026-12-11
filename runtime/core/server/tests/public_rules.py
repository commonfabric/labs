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
    with running_process(binary, root, port):
        assert file(port, "source", writer, "Cycle", "Public")["ok"]
        outcomes = await_outcomes(root / "source.sqlite", 5)
        assert outcomes[-1]["reply"]["error"]["code"] == "hop_limit"
        assert len(topic_titles(port, "source", writer)) == 5
        assert len(topic_titles(port, "target", target_writer)) == 4
        assert fetch(root / "target.sqlite", "SELECT count(*) FROM row_public_inbox") == [(4,)]


def check(binary):
    for scenario in (recover, bounded_cycle):
        with tempfile.TemporaryDirectory(prefix="row-public-rules-") as directory:
            scenario(Path(directory), binary)
    print("Passed live public two-commit delivery, writer admission, restart/restore replay and hop bound")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
