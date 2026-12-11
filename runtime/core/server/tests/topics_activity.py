"""Rehearse public Topics comments, activity order, and admitted time after restore."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch
from uuid import uuid4
from urllib.parse import urlencode

from http_acceptance import Actor, call, running_server

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, restore


def detail(actor, number):
    return call(actor.port, "/api/topic?" + urlencode({"key": json.dumps([number])}), actor.cookie)[0]["topic"]


def check(binary):
    root = Path(__file__).resolve().parents[4]
    with tempfile.TemporaryDirectory(prefix="row-topics-activity-") as folder:
        directory = Path(folder)
        database = directory / "topics.sqlite"
        snapshot = directory / "before-comment.sqlite"
        predecessor = directory / "predecessor.json"
        source = root / "row-patterns/playable/topics.tsx"
        artifact = json.loads((source.parent / "history/topics-v2.json").read_bytes())
        predecessor.write_text(json.dumps([{
            "id": "topics", "private": False, "predict": False,
            "file": str(source), "artifact": artifact,
        }]))
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(predecessor)}):
            with running_server(binary, database) as port:
                writer = Actor(port)
                writer.event("topics", "file", {"title": "Older orchard", "body": ""})
                older = writer.view("topics")["topics"][0]["$key"]
                writer.event("topics", "file", {"title": "Second archive", "body": ""})
                for number in range(3, 57):
                    writer.event("topics", "file", {"title": f"Quiet topic {number}", "body": ""})
        archived = {
            "authorName": "Ada Example", "createdAt": 1764590400000,
            "lastActivityAt": "2025-12-01T06:16:40.123-06:00", "commentCount": 1,
            "comments": [{"id": "archived", "body": "Original comment"}],
        }
        with sqlite3.connect(database) as connection:
            connection.execute(
                "INSERT INTO row_item_archive VALUES('topics',?,?,?)",
                (older, json.dumps(archived), json.dumps(archived)),
            )
            second = {"lastActivityAt": 0, "createdAt": 1764591399999, "commentCount": 0}
            connection.execute(
                "INSERT INTO row_item_archive VALUES('topics',?,?,?)",
                ("[2]", json.dumps(second), json.dumps(second)),
            )
        args = {"topicId": older, "body": "  A durable comment  ", "time": 1}
        with running_server(binary, database, port):
            assert "discussion" not in detail(writer, 1)
            assert detail(writer, 1)["archive"] == archived
            writer.event("topics", "addComment", args, status=422)

        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "topics"], text=True,
        ))
        assert report["addedEvents"] == ["addComment"] and report["rewrittenRows"] == 0
        retry = str(uuid4())
        with running_server(binary, database, port):
            initial = writer.view("topics")["topics"]
            assert len(initial) == 50
            assert [item["number"] for item in initial[:3]] == [1, 2, 56], initial[:3]
            assert initial[0]["activity"]["lastActivityAt"] == 1764591400123, initial
            assert initial[1]["activity"]["lastActivityAt"] == 1764591399999, initial
            writer.event("topics", "file", {"title": "Later orchard", "body": ""})
            assert [item["number"] for item in writer.view("topics")["topics"][:3]] == [57, 1, 2]
            other = Actor(port)
            _, cookie = call(port, "/api/session?role=reader")
            call(port, "/api/event", cookie.split(";")[0], {
                "id": str(uuid4()), "workload": "topics", "action": "addComment",
                "args": args,
            }, status=403)
            for bad in ({**args, "topicId": "missing"}, {**args, "body": "  "}):
                writer.event("topics", "addComment", bad, status=422)
            assert detail(other, 1)["discussion"]["comments"] == []
            backup(database, snapshot, binary=binary)
            time.sleep(0.01)
            before_ms = time.time_ns() // 1_000_000
            receipt = writer.event("topics", "addComment", args, event_id=retry)
            assert writer.event("topics", "addComment", args, event_id=retry) == receipt
            original = detail(other, 1)
            [comment] = original["discussion"]["comments"]
            assert comment["body"] == "A durable comment"
            assert comment["issuer"] == writer.id
            assert before_ms <= comment["createdAt"] <= time.time_ns() // 1_000_000
            assert original["archive"] == archived
            hits = call(port, "/api/search?query=orchard", other.cookie)[0]["hits"]
            original_hit = next(hit for hit in hits if hit["key"] == older)
            assert original_hit["activity"]["commentCount"] == 1
            assert original_hit["archive"]["commentCount"] == 1
            assert [item["number"] for item in other.view("topics")["topics"][:3]] == [1, 57, 2]

        restore(snapshot, database, binary=binary)
        with running_server(binary, database, port):
            assert detail(other, 1)["discussion"]["comments"] == []
            writer.event("topics", "addComment", {**args, "body": "Changed"}, event_id=retry, status=409)
            writer.event("topics", "addComment", args, event_id=retry)
            [restored] = detail(other, 1)["discussion"]["comments"]
            assert restored["createdAt"] == comment["createdAt"]
            assert restored["body"] == comment["body"] and restored["issuer"] == writer.id
            assert detail(other, 1)["archive"] == archived
            assert [item["number"] for item in other.view("topics")["topics"][:3]] == [1, 57, 2]

        with running_server(binary, database, port):
            assert detail(other, 1)["discussion"]["comments"] == [restored]
    print("Verified additive Topics upgrade, writer/reader admission, activity order, and durable original time across restore")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
