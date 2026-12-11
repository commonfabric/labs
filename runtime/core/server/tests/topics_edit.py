"""Rehearse author-owned Topics title and body edits or repeat against a copied archive."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
from urllib.parse import urlencode
from uuid import uuid4
from unittest.mock import patch

from http_acceptance import Actor, call, running_server
from topics_activity import detail


def copied(source, target):
    for suffix in ("", ".restore.sqlite"):
        path = Path(str(source) + suffix)
        with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as before:
            with closing(sqlite3.connect(str(target) + suffix)) as after:
                before.backup(after)


def archive_state(path):
    import hashlib

    checksum = hashlib.sha256()
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as database:
        rows = database.execute("SELECT row_key,summary,detail FROM row_item_archive WHERE workload='topics' ORDER BY row_key")
        count = 0
        for row in rows:
            checksum.update(json.dumps(row, ensure_ascii=False).encode())
            count += 1
    return count, checksum.hexdigest()


def seed_archived(binary, database, directory):
    root = Path(__file__).resolve().parents[4]
    source = root / "row-patterns/playable/topics.tsx"
    predecessor = directory / "legacy-catalog.json"
    artifact = json.loads((source.parent / "history/topics-v4.json").read_bytes())
    predecessor.write_text(json.dumps([{
        "id": "topics", "private": False, "predict": False,
        "file": str(source), "artifact": artifact,
    }]))
    with patch.dict(os.environ, {"CF_ROW_CATALOG": str(predecessor)}):
        with running_server(binary, database) as port:
            writer = Actor(port)
            writer.event("topics", "file", {"title": "Archived title", "body": "Archive body"})
            writer.event("topics", "renameTopic", {"topicId": "[1]", "title": "Refused"}, status=422)
    with closing(sqlite3.connect(database)) as connection, connection:
        archive = json.dumps({"authorName": "Archived author", "commentCount": 0})
        connection.execute("INSERT INTO row_item_archive VALUES('topics',?,?,?)", ("[1]", archive, archive))
    return writer, port


def check(binary, source=None):
    with tempfile.TemporaryDirectory(prefix="row-topics-edit-") as folder:
        directory = Path(folder)
        database = directory / "topics.sqlite"
        if source:
            copied(source, database)
            subprocess.run([binary, "--migrate-item-archives", database], check=True)
            author, port = None, 0
        else:
            author, port = seed_archived(binary, database, directory)
        archived_state = archive_state(database)
        assert archived_state[0] == (4222 if source else 1)
        while True:
            report = json.loads(subprocess.check_output(
                [binary, "--upgrade-workload", database, "topics"], text=True,
            ))
            assert report["rewrittenRows"] == 0
            if report["addedEvents"] == ["editTopicBody", "renameTopic"]:
                break
            assert report["lockRevision"] < 6, report

        with running_server(binary, database, port) as port:
            if author is None:
                author = Actor(port)
            member = Actor(port)
            with closing(sqlite3.connect(database)) as connection:
                # Pick a captured row by its durable number, independent of board rank.
                number, = connection.execute("""SELECT min(json_extract(rows.body,'$.number'))
                    FROM row_item_archive AS archive JOIN rows
                    ON rows.workload='topics' AND rows.scope='' AND rows.relation='topics'
                    AND rows.row_key=archive.row_key WHERE archive.workload='topics'""").fetchone()
            archived = detail(author, number)
            assert "archive" in archived and archived.get("canEdit") is not True
            author.event("topics", "renameTopic", {"topicId": archived["key"], "title": "Refused"}, status=422)
            author.event("topics", "editTopicBody", {"topicId": archived["key"], "body": "Refused"}, status=422)
            author.event("topics", "file", {"title": "Local spruce", "body": "original body"})
            key = author.view("topics")["topics"][0]["$key"]
            current_number = json.loads(key)[0]
            original = detail(author, current_number)
            assert original["canEdit"] and original["authorship"] == "you"
            assert detail(member, current_number)["canEdit"] is False
            assert detail(member, current_number)["authorship"] == "a local member"
            author.event("topics", "addReference", {"sourceId": key, "targetId": archived["key"]})
            member.event("topics", "file", {"title": "Later dogwood", "body": ""})
            later = author.view("topics")["topics"][0]
            assert later["number"] == current_number + 1
            member.event("topics", "addReference", {"sourceId": later["$key"], "targetId": key})
            edited_title = {"topicId": key, "title": "  Local magnolia  "}
            edited_body = {"topicId": key, "body": "  revised chestnut body  "}
            for verb, args in (("renameTopic", edited_title), ("editTopicBody", edited_body)):
                member.event("topics", verb, args, status=422)
                _, cookie = call(port, "/api/session?role=reader")
                call(port, "/api/event", cookie.split(";")[0], {
                    "id": str(uuid4()), "workload": "topics", "action": verb, "args": args,
                }, status=403)
            author.event("topics", "renameTopic", {**edited_title, "title": "  "}, status=422)
            time.sleep(0.01)
            rename_id = str(uuid4())
            receipt = author.event("topics", "renameTopic", edited_title, event_id=rename_id)
            renamed = detail(author, current_number)
            assert renamed["title"] == "Local magnolia" and renamed["body"] == "original body"
            assert renamed["discussion"]["createdAt"] == original["discussion"]["createdAt"]
            assert author.view("topics")["topics"][0]["number"] == current_number
            body_id = str(uuid4())
            body_receipt = author.event("topics", "editTopicBody", edited_body, event_id=body_id)
            after = detail(author, current_number)
            assert after["body"] == edited_body["body"] and after["title"] == renamed["title"]
            assert after["key"] == original["key"] and after["authorship"] == "you"
            board = member.view("topics")
            assert board["topics"][0]["title"] == renamed["title"]
            assert {"sourceId": key, "targetId": archived["key"]} in board["references"]
            assert {"sourceId": later["$key"], "targetId": key} in board["references"]
            for term, expected in (("spruce", False), ("magnolia chestnut", True)):
                route = "/api/search?" + urlencode({"query": term})
                hits = call(port, route, member.cookie)[0]["hits"]
                assert any(hit["key"] == key for hit in hits) is expected
            assert detail(author, number) == archived

        with running_server(binary, database, port):
            assert detail(author, current_number) == after
            assert author.event("topics", "renameTopic", edited_title, event_id=rename_id) == receipt
            assert author.event("topics", "editTopicBody", edited_body, event_id=body_id) == body_receipt
            author.event("topics", "editTopicBody", {**edited_body, "body": "Changed receipt"}, event_id=body_id, status=409)
            assert detail(author, current_number) == after
        assert archive_state(database) == archived_state
    print(f"Verified Topics author edits, activity, FTS, links and exact retry with {archived_state[0]} untouched archived topics")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--copy-archive", type=Path)
    args = parser.parse_args()
    check(args.server.resolve(), args.copy_archive.resolve() if args.copy_archive else None)
