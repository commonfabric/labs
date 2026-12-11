"""Check the stopped Topics comment management upgrade and exact role semantics."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from topics_activity import detail


def manage(actor, action, address, *, status=200, event_id=None):
    return actor.event("topics", action, address, status=status, event_id=event_id)


def check(binary):
    root = Path(__file__).resolve().parents[4]
    source = root / "row-patterns/playable/topics.tsx"
    with tempfile.TemporaryDirectory(prefix="row-topics-comment-edits-") as folder:
        directory = Path(folder)
        database = directory / "topics.sqlite"
        predecessor = directory / "predecessor.json"
        artifact = json.loads((source.parent / "history/topics-v3.json").read_bytes())
        predecessor.write_text(json.dumps([{
            "id": "topics", "private": False, "predict": False,
            "file": str(source), "artifact": artifact,
        }]))
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(predecessor)}):
            with running_server(binary, database) as port:
                first, second = Actor(port), Actor(port)
                first.event("topics", "file", {"title": "Earlier", "body": ""})
                topic = detail(first, 1)["key"]
                first.event("topics", "addComment", {"topicId": topic, "body": "Original"})
                initial, = detail(first, 1)["discussion"]["comments"]
                time.sleep(0.01)
                second.event("topics", "file", {"title": "Later", "body": ""})
                other = detail(first, 2)["key"]
        archive = {
            "comments": [{"id": "archived", "body": "Immutable"}], "commentCount": 1,
            "createdAt": "2025-12-01T06:16:40.123-06:00",
        }
        with sqlite3.connect(database) as connection:
            connection.execute(
                "INSERT INTO row_item_archive VALUES('topics',?,?,?)",
                (topic, json.dumps(archive), json.dumps(archive)),
            )
            # Reconstruct the v3 physical index before the new fallback and
            # revision column. The old derived archive field would be zero.
            connection.execute("ALTER TABLE row_topic_activity DROP COLUMN comment_revision")
            connection.execute("UPDATE row_topic_activity SET archive_at=0")
            for event in ("insert", "update"):
                connection.execute(f"DROP TRIGGER row_item_archive_topic_{event}")
                connection.execute(f"""CREATE TRIGGER row_item_archive_topic_{event}
                    AFTER {event} ON row_item_archive WHEN NEW.workload='topics' BEGIN
                    UPDATE row_topic_activity SET archive_at=coalesce(json_extract(NEW.summary,'$.lastActivityAt'),0)
                    WHERE row_key=NEW.row_key; END""")

        address = {"topicId": topic, "commentId": initial["id"]}
        edit = {**address, "body": "  Revised  ", "time": 1}
        with running_server(binary, database, port):
            manage(first, "editComment", edit, status=422)
            assert detail(first, 1)["discussion"]["comments"] == [initial]
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "topics"], text=True,
        ))
        assert report["addedEvents"] == ["editComment", "retractComment"]
        assert report["rewrittenRows"] == 0

        edit_id, retract_id = str(uuid4()), str(uuid4())
        with running_server(binary, database, port):
            assert detail(first, 1)["archive"] == archive
            assert detail(first, 1)["discussion"]["comments"] == [initial]
            with sqlite3.connect(database) as connection:
                query = "SELECT archive_at FROM row_topic_activity WHERE row_key=?"
                assert connection.execute(query, (topic,)).fetchone() == (1764591400123,)
                changed = {**archive, "lastActivityAt": 0, "createdAt": 1764591400200}
                connection.execute(
                    "UPDATE row_item_archive SET summary=? WHERE workload='topics' AND row_key=?",
                    (json.dumps(changed), topic),
                )
                assert connection.execute(query, (topic,)).fetchone() == (1764591400200,)
            assert [row["number"] for row in first.view("topics")["topics"]] == [2, 1]
            manage(second, "editComment", edit, status=422)
            manage(second, "retractComment", address, status=422)
            manage(first, "editComment", {**edit, "topicId": other}, status=422)
            manage(first, "retractComment", {**address, "topicId": other}, status=422)
            manage(first, "editComment", {**edit, "body": "  "}, status=422)
            manage(first, "retractComment", {**address, "commentId": "archived"}, status=422)
            _, cookie = call(port, "/api/session?role=reader")
            token = cookie.split(";")[0]
            for verb, args in (("editComment", edit), ("retractComment", address)):
                call(port, "/api/event", token, {
                    "id": str(uuid4()), "workload": "topics", "action": verb, "args": args,
                }, status=403)
            second.event("topics", "addComment", {"topicId": topic, "body": "Second author"})
            edit_receipt = manage(first, "editComment", edit, event_id=edit_id)
            after_edit = detail(second, 1)["discussion"]
            revised = next(row for row in after_edit["comments"] if row["id"] == initial["id"])
            assert revised["body"] == "Revised"
            assert revised["issuer"] == first.id and revised["createdAt"] == initial["createdAt"]
            assert revised["editedAt"] > revised["createdAt"]
            assert after_edit["lastActivityAt"] == revised["editedAt"]
            assert after_edit["commentCount"] == 2
            assert [row["number"] for row in first.view("topics")["topics"]] == [1, 2]
            time.sleep(0.01)
            retract_receipt = manage(first, "retractComment", address, event_id=retract_id)
            after = detail(second, 1)["discussion"]
            assert after["commentCount"] == 1
            assert after["lastActivityAt"] > after_edit["lastActivityAt"]
            assert after["commentRevision"] == after_edit["commentRevision"] + 1
            remaining, = after["comments"]
            assert remaining["issuer"] == second.id and remaining["body"] == "Second author"
            manage(first, "retractComment", address, status=422)
            manage(first, "editComment", edit, status=422)
            remainder = detail(second, 1)
            assert remainder["discussion"] == after and remainder["archive"] == archive
            assert detail(second, 2)["number"] == 2

        with running_server(binary, database, port):
            assert detail(second, 1) == remainder
            assert manage(first, "editComment", edit, event_id=edit_id) == edit_receipt
            assert manage(first, "retractComment", address, event_id=retract_id) == retract_receipt
            with sqlite3.connect(database) as connection:
                sql = "SELECT body FROM rows WHERE workload='topics' AND relation=?"
                comments = dict(
                    (row["body"], row) for encoded, in connection.execute(sql, ("comments",))
                    for row in (json.loads(encoded),)
                )
                encoded, = connection.execute(sql, ("commentChanges",)).fetchone()
                change = json.loads(encoded)
                assert change["retracted"] and change["body"] == "Revised"
                assert change["issuer"] == first.id and change["changedAt"] == after["lastActivityAt"]
                assert change["editedAt"] == revised["editedAt"]
                assert comments["Original"]["postedAt"] == initial["createdAt"]
    print("Verified Topics issuer edit and stamped retraction, immutable archive, durable receipts, and activity order")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
