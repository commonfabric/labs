"""Exercise public Topic links, archived boundaries and a bounded detail window."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
from urllib.parse import urlencode
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, call, running_server

ROOT = Path(__file__).resolve().parents[4]
NAME = "topics"
PREVIOUS = "548ef7909e8fdb210764aef7bb62d229cd9f119e07d21853173cee1ae08e5136"
CURRENT = "257d3cb7a93939416db55bb3af628a28009bf08cf9c6776050e963206ea45725"


def copy_database(source, destination):
    with closing(sqlite3.connect(source.as_uri() + "?mode=ro", uri=True)) as original, \
         closing(sqlite3.connect(destination)) as copied:
        original.backup(copied)
    journal = Path(str(source) + ".restore.sqlite")
    if journal.exists():
        with closing(sqlite3.connect(journal.as_uri() + "?mode=ro", uri=True)) as original, \
             closing(sqlite3.connect(Path(str(destination) + ".restore.sqlite"))) as copied:
            original.backup(copied)


def detail(actor, key):
    return call(actor.port, "/api/topic?" + urlencode({"key": key}), actor.cookie)[0]["topic"]


def upgrade(binary, database):
    return json.loads(subprocess.check_output(
        [binary, "--upgrade-workload", database, NAME], text=True,
    ))


def window(database, topic):
    sql = """SELECT row_key FROM row_public_item_children WHERE workload=? AND parent=?
             ORDER BY clock DESC,row_key LIMIT ?"""
    with sqlite3.connect(database) as connection:
        args = (NAME, topic, 51)
        plan = connection.execute("EXPLAIN QUERY PLAN " + sql, args).fetchall()
        assert len(plan) == 1 and "SEARCH" in plan[0][-1] and "row_public_item_child_order" in plan[0][-1], plan
        steps = 0

        def tick():
            nonlocal steps
            steps += 1
            return 0

        connection.set_progress_handler(tick, 1)
        result = connection.execute(sql, args).fetchall()
        return steps, result


def check(binary, snapshot, browser):
    with tempfile.TemporaryDirectory(prefix="row-topics-links-") as scratch:
        directory = Path(scratch)
        database = directory / "topics.sqlite"
        if snapshot:
            copy_database(snapshot, database)
            subprocess.run([binary, "--migrate-item-archives", database], check=True)
            with sqlite3.connect(database) as db:
                stored = db.execute("SELECT plan_hash FROM spaces WHERE workload='topics'").fetchone()[0]
                assert db.execute("SELECT count(*) FROM row_item_archive WHERE workload='topics'").fetchone()[0] == 4222
            for _ in range(3):
                if stored == PREVIOUS:
                    break
                stored = upgrade(binary, database)["to"]
            assert stored == PREVIOUS
        else:
            catalog = directory / "v5.json"
            source = ROOT / "row-patterns/playable/topics.tsx"
            prior = json.loads((source.parent / "history/topics-v5.json").read_bytes())
            catalog.write_text(json.dumps([{
                "id": NAME, "private": False, "predict": False,
                "file": str(source), "artifact": prior,
            }]))
            with patch.dict(os.environ, {"CF_ROW_CATALOG": str(catalog)}):
                with running_server(binary, database) as port:
                    Actor(port).event(NAME, "file", {"title": "Archived fixture", "body": "Original"})
            with sqlite3.connect(database) as db:
                summary = {"authorName": "Captured author", "createdAt": 1}
                detail_data = {**summary, "links": [{"id": "archived", "url": "https://example.test/previous", "label": "Captured link"}]}
                db.execute("INSERT INTO row_item_archive VALUES('topics',?,?,?)", ("[1]", json.dumps(summary), json.dumps(detail_data)))

        with sqlite3.connect(database) as db:
            selected = db.execute(
                """SELECT a.row_key,t.number,a.detail FROM row_item_archive a
                   JOIN row_topic_activity t USING(row_key)
                   WHERE a.workload='topics' AND json_array_length(a.detail,'$.links')>0
                   ORDER BY t.activity,t.number LIMIT 1"""
            ).fetchone()
            topic, number, prior_archive = selected
            archived_link = json.loads(prior_archive)["links"][0]["id"]
            archive_count = db.execute("SELECT count(*) FROM row_item_archive WHERE workload='topics'").fetchone()[0]
        with running_server(binary, database) as port:
            writer, peer = Actor(port), Actor(port)
            creation = str(uuid4())
            file_args = {"title": "Separate topic", "body": ""}
            filed = writer.event(NAME, "file", file_args, event_id=creation)
            other = next(row["$key"] for row in writer.view(NAME)["topics"] if row["title"] == "Separate topic")
            assert "webLinks" not in detail(peer, topic)
        cutover = upgrade(binary, database)
        assert cutover["from"] == PREVIOUS and cutover["to"] == CURRENT
        assert cutover["rewrittenRows"] == 0 and cutover["addedEvents"] == ["addLink", "retractLink"]
        link_id, remove_id = str(uuid4()), str(uuid4())
        data = {"topicId": topic, "kind": "pr", "url": "https://example.test/change#review", "label": "Review"}
        with running_server(binary, database, port):
            assert writer.event(NAME, "file", file_args, event_id=creation) == filed
            assert detail(peer, topic)["webLinks"]["links"] == []
            for url in ["javascript:alert(1)", "//example.test/relative", "https://user@example.test/", "https://example.test/" + "a" * 2048]:
                writer.event(NAME, "addLink", {**data, "url": url}, status=422)
            receipt = writer.event(NAME, "addLink", data, event_id=link_id)
            first, = detail(peer, topic)["webLinks"]["links"]
            assert first["issuer"] == writer.id and first["url"] == data["url"]
            assert first["label"] == data["label"] and first["addedAt"] > 0
            assert any(row["$key"] == topic for row in peer.view(NAME)["topics"])
            removal = {"topicId": topic, "linkId": first["id"]}
            peer.event(NAME, "retractLink", removal, status=422)
            writer.event(NAME, "retractLink", {**removal, "topicId": other}, status=422)
            writer.event(NAME, "retractLink", {**removal, "linkId": archived_link}, status=422)
            observer, cookie = call(port, "/api/session?role=reader")
            reader = cookie.split(";")[0]
            assert observer["actor"]["role"] == "reader"
            observer_topic = call(port, "/api/topic?" + urlencode({"key": topic}), reader)[0]["topic"]
            assert observer_topic["webLinks"] == {"canAdd": False, "links": [first], "more": False}
            call(port, "/api/event", reader, {
                "id": str(uuid4()), "workload": NAME, "action": "addLink", "args": data,
            }, status=403)
            retracted = writer.event(NAME, "retractLink", removal, event_id=remove_id)
            writer.event(NAME, "retractLink", removal, status=422)
            assert detail(peer, topic)["webLinks"]["links"] == []
            writer.event(NAME, "addLink", {**data, "kind": "", "label": " "})
            default, = detail(peer, topic)["webLinks"]["links"]
            assert default["kind"] == "web" and default["label"] == data["url"]
            writer.event(NAME, "retractLink", {"topicId": topic, "linkId": default["id"]})

            for index in range(52):
                writer.event(NAME, "addLink", {**data, "label": f"Link {index}"})
            first_window = window(database, topic)
            for index in range(64):
                peer.event(NAME, "addLink", {**data, "topicId": other, "label": f"Other {index}"})
            after = window(database, topic)
            assert len(after[1]) == 51 and first_window[1] == after[1]
            assert abs(first_window[0] - after[0]) <= 2, (first_window[0], after[0])
            visible = detail(peer, topic)["webLinks"]
            assert visible["more"] and len(visible["links"]) == 50
            assert [row["id"] for row in visible["links"]] == [row[0] for row in after[1][:50]]
            current = call(port, "/api/item?" + urlencode({"workload": NAME, "key": topic}), peer.cookie)[0]
            assert current["item"]["webLinks"] == visible
        with running_server(binary, database, port):
            assert writer.event(NAME, "addLink", data, event_id=link_id) == receipt
            assert writer.event(NAME, "retractLink", removal, event_id=remove_id) == retracted
            assert detail(peer, topic)["webLinks"] == visible
            if browser:
                subprocess.run(
                    ["node", "runtime/row-client/test/topics-links.cjs", f"http://127.0.0.1:{port}/", str(number)],
                    check=True, timeout=55, cwd=ROOT,
                )
        with sqlite3.connect(database) as db:
            assert db.execute("SELECT detail FROM row_item_archive WHERE workload='topics' AND row_key=?", (topic,)).fetchone() == (prior_archive,)
            assert db.execute("SELECT count(*) FROM row_item_archive WHERE workload='topics'").fetchone()[0] == archive_count
    print(f"{archive_count} archived topics; keyed link window used {first_window[0]} steps before and {after[0]} after 64 unrelated links")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--snapshot", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), args.snapshot and args.snapshot.resolve(), args.browser)
