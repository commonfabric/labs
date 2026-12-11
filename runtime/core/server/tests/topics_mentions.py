"""Verify keyed public Topics mentions over synthetic or captured archives."""

import argparse
from contextlib import contextmanager
import hashlib
import http.client
import importlib.util
import json
import selectors
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from view_subscription import read_frame

ROOT = Path(__file__).resolve().parents[4]
SPEC = importlib.util.spec_from_file_location(
    "topics_snapshot_importer", ROOT / "runtime/transition/import-topics-snapshot.py",
)
IMPORTER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(IMPORTER)


def synthetic_snapshot():
    topics = [{
        "id": f"top/{n}", "numericId": n, "confidentiality": "public",
        "title": f"Archived topic {n}", "body": "Captured [opaque label][ab12cd]",
        "author": {"name": "Archive author"}, "createdAt": "2026-11-12T10:00:00Z",
        "lastActivityAt": "2026-11-14T14:03:27Z", "links": [], "comments": [],
        "mentions": ["top/1"] if n == 2 else [],
    } for n in range(1, 56)]
    return json.dumps({
        "topics": topics, "maxNumericId": 55, "topicCount": len(topics),
        "capturedAt": "2026-11-15T10:00:00Z",
    }).encode()


def detail(actor, key, status=200):
    return call(actor.port, "/api/topic?" + urlencode({"key": key}), actor.cookie, status=status)[0]


@contextmanager
def subscribe(actor, key, seen):
    connection = http.client.HTTPConnection("127.0.0.1", actor.port, timeout=8)
    try:
        connection.request(
            "GET", "/api/topic/subscribe?" + urlencode({"key": key, "seen": seen}),
            headers={"Cookie": actor.cookie},
        )
        response = connection.getresponse()
        assert response.status == 200, response.read()
        assert read_frame(response) == {"ready": True, "stamp": seen}
        yield response
    finally:
        connection.close()


def archive_hash(db):
    digest = hashlib.sha256()
    for row in db.execute("SELECT row_key,summary,detail FROM row_item_archive WHERE workload='topics' ORDER BY row_key"):
        digest.update(json.dumps(row).encode())
    for body, in db.execute(
        """SELECT body FROM rows WHERE workload='topics' AND relation='topics'
           AND row_key IN (SELECT row_key FROM row_item_archive WHERE workload='topics') ORDER BY row_key"""
    ):
        digest.update(body.encode())
    return digest.hexdigest()


def check(binary, capture=None, browser=False):
    with TemporaryDirectory(prefix="row-topics-mentions-") as folder:
        database = Path(folder) / "mentions.sqlite"
        with running_server(binary, database, startup_timeout=60 if capture else 10) as port:
            Actor(port).view("topics")
        report = IMPORTER.import_data(
            database, capture.read_bytes() if capture else synthetic_snapshot(),
            inherit_topic_classification=bool(capture),
        )
        with sqlite3.connect(database) as db:
            original = archive_hash(db)
            total = db.execute("SELECT count(*) FROM row_item_archive WHERE workload='topics'").fetchone()[0]
            assert total == report["topics"]
        source_number = report["maxNumericId"] + 1
        source_key = f"[{source_number}]"
        title = "Local mention source"
        text = "📝 [author wording][#1] and [duplicate][#1] plus #2 and [unknown][#9007199254740991]."
        edit = {"topicId": source_key, "body": "Moved to [another archive][#2]."}
        event_id = str(uuid4())
        with running_server(binary, database, startup_timeout=60 if capture else 10) as port:
            writer, peer, observer = [Actor(port) for _ in range(3)]
            initial = detail(observer, "[1]")
            archive_backlinks = initial["topic"]["backlinks"]
            assert "[1]" not in {topic["$key"] for topic in observer.view("topics")["topics"]}
            call(port, "/api/topic/subscribe?key=%5B1%5D", status=401)
            detail(observer, "[9007199254740991]", status=404)
            with subscribe(observer, "[1]", initial["stamp"]) as feed:
                receipt = writer.event("topics", "file", {"title": title, "body": text})
                updated = read_frame(feed)
                assert updated == detail(observer, "[1]")
                assert updated["topic"]["backlinks"] == archive_backlinks + [
                    {"key": source_key, "number": source_number, "title": title},
                ]
                source = detail(writer, source_key)["topic"]
                assert source["body"] == text
                assert source["mentions"][0]["number"] == 1 and len(source["mentions"]) == 1
                assert [part["text"] for part in source["bodyParts"] if "number" in part] == [
                    "author wording", "duplicate",
                ]
                assert source["canEdit"] and not detail(peer, source_key)["topic"]["canEdit"]
                renamed = "Local mention source renamed"
                writer.event("topics", "renameTopic", {"topicId": source_key, "title": renamed})
                assert read_frame(feed)["topic"]["backlinks"][-1]["title"] == renamed
                peer.event("topics", "editTopicBody", edit, status=422)
                writer.event("topics", "editTopicBody", edit, event_id=event_id)
                reverted = read_frame(feed)
                assert reverted == initial
                exact = writer.event("topics", "editTopicBody", edit, event_id=event_id)
                assert exact["revision"] > receipt["revision"]
                writer.event("topics", "editTopicBody", {**edit, "body": text}, event_id=event_id, status=409)
                assert source_key in {link["key"] for link in detail(peer, "[2]")["topic"]["backlinks"]}
                with sqlite3.connect(database) as db:
                    # The session disappears while its already authorized detail feed is open.
                    assert db.execute("DELETE FROM sessions WHERE actor=?", (observer.id,)).rowcount == 1
                assert read_frame(feed) == {"unavailable": True}
                assert feed.readline() == b""
            writer.event("topics", "addReference", {"sourceId": source_key, "targetId": "[1]"})
            with sqlite3.connect(database) as db:
                assert archive_hash(db) == original
                raw = db.execute(
                    "SELECT body FROM rows WHERE workload='topics' AND relation='topics' AND row_key=?",
                    (source_key,),
                ).fetchone()[0]
                assert json.loads(raw)["body"] == edit["body"]
                assert db.execute(
                    "SELECT target_number FROM row_topic_mentions WHERE source_key=?", (source_key,),
                ).fetchall() == [(2,)]
                assert db.execute(
                    "SELECT target_number FROM row_public_prose_edges WHERE workload='topics' AND source_key=?",
                    (source_key,),
                ).fetchall() == [(2,)]
                plan = db.execute(
                    "EXPLAIN QUERY PLAN SELECT source_key FROM row_public_prose_edges "
                    "WHERE workload='topics' AND target_number=? ORDER BY source_number,source_key", (2,),
                ).fetchall()
                assert any("row_public_prose_reverse" in row[-1] for row in plan), plan

        # A pre-index database has exactly the same authoritative rows and
        # receipts. Native startup backfills the derived index in one transaction.
        with sqlite3.connect(database) as db:
            db.executescript("DROP TABLE row_topic_mentions; DROP TABLE row_topic_mentions_version;"
                             "DELETE FROM row_public_prose_edges; UPDATE row_public_prose_bindings SET revision=-1;")
        with running_server(binary, database, port, startup_timeout=60 if capture else 10):
            assert writer.event("topics", "editTopicBody", edit, event_id=event_id) == exact
            assert source_key in {link["key"] for link in detail(peer, "[2]")["topic"]["backlinks"]}
            assert detail(peer, "[1]")["topic"]["backlinks"] == archive_backlinks
            assert any(link["sourceId"] == source_key and link["targetId"] == "[1]"
                       for link in peer.view("topics")["references"])
            with sqlite3.connect(database) as db:
                assert archive_hash(db) == original
            if browser:
                browser_revocation(port, database)
        print(f"Verified public mention/backlink indexing and replay over {total} imported topics")


def browser_revocation(port, database):
    with subprocess.Popen(
        ["node", "runtime/row-client/test/topics-mentions.cjs", f"http://127.0.0.1:{port}"],
        cwd=ROOT, stdout=subprocess.PIPE, text=True,
    ) as browser, selectors.DefaultSelector() as ready:
        try:
            ready.register(browser.stdout, selectors.EVENT_READ)
            assert ready.select(timeout=25), "Browser did not reach its authorization checkpoint"
            revoked = json.loads(browser.stdout.readline())["revoke"]
            with sqlite3.connect(database) as db:
                assert db.execute("DELETE FROM sessions WHERE actor=?", (revoked,)).rowcount == 1
            assert browser.wait(timeout=12) == 0
        finally:
            if browser.poll() is None:
                browser.kill()
                browser.wait(timeout=5)


def crowded_archive(binary):
    with TemporaryDirectory(prefix="row-many-mentions-") as folder:
        database = Path(folder) / "mentions.sqlite"
        with running_server(binary, database) as port:
            writer = Actor(port)
            writer.view("topics")
        snapshot = json.loads(synthetic_snapshot())
        for topic in snapshot["topics"][1:]:
            topic["mentions"] = ["top/1"]
        IMPORTER.import_data(database, json.dumps(snapshot).encode())
        with running_server(binary, database, port):
            initial = detail(writer, "[1]")
            first = initial["topic"]["backlinks"]
            assert [link["number"] for link in first] == list(range(2, 52))
            assert initial["topic"]["moreBacklinks"]
            assert len(initial["topic"]["archive"]["backlinks"]) == 50
            writer.event("topics", "file", {
                "title": "Further live backlink", "body": "See [first][#1].",
            })
            assert detail(writer, "[1]") == initial
        with sqlite3.connect(database) as db:
            detail_json, = db.execute(
                "SELECT detail FROM row_item_archive WHERE workload='topics' AND row_key='[1]'"
            ).fetchone()
            assert len(json.loads(detail_json)["backlinks"]) == 54


def named_scopes(binary):
    with TemporaryDirectory(prefix="row-mentions-spaces-") as folder:
        root = Path(folder)
        (root / "spaces.json").write_text(json.dumps({"spaces": ["red", "blue"]}))
        with running_server(binary, root) as port:
            for space in ["red", "blue"]:
                base = f"/spaces/{space}/api"
                _, raw_cookie = call(port, base + "/session")
                cookie = raw_cookie.split(";")[0]
                for n, body in [(1, ""), (2, "See [first][#1]." if space == "red" else "Plain")]:
                    call(port, base + "/event", cookie, {
                        "id": str(uuid4()), "workload": "topics", "action": "file",
                        "args": {"title": f"{space} {n}", "body": body},
                    })
                topic = call(port, base + "/topic?key=%5B1%5D", cookie)[0]["topic"]
                assert topic["title"] == f"{space} 1"
                assert [link["title"] for link in topic["backlinks"]] == (
                    ["red 2"] if space == "red" else []
                )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--snapshot", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.snapshot, args.browser)
    named_scopes(args.binary.resolve())
    crowded_archive(args.binary.resolve())
