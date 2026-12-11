"""Rehearse the stopped Topics activity cutover and a paired rollback."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host
from topics_mentions import IMPORTER, archive_hash, synthetic_snapshot


def backup(source, destination):
    for suffix in ("", ".restore.sqlite"):
        with closing(sqlite3.connect(str(source) + suffix)) as src:
            with closing(sqlite3.connect(str(destination) + suffix)) as out:
                src.backup(out)


def read_activity(database):
    with closing(sqlite3.connect(database)) as db:
        rank = db.execute("""
            SELECT row_key, position, stamp, metadata FROM row_activity_rank
            WHERE workload='topics' ORDER BY stamp DESC,position DESC,row_key
        """).fetchall()
        capture = db.execute("SELECT count(*) FROM row_item_archive WHERE workload='topics'").fetchone()[0]
        return archive_hash(db), capture, [
            (key, number, stamp, json.loads(fields)) for key, number, stamp, fields in rank
        ]


def item(actor, key):
    return call(
        actor.port, "/api/item?" + urlencode({"workload": "topics", "key": key}), actor.cookie,
    )[0]["item"]


def check(binary, snapshot, browser=False):
    with TemporaryDirectory(dir="/tmp", prefix="crr-clock-") as folder:
        root = Path(folder)
        db, revision, operator = root / "prior.sqlite", root / "next.sqlite", root / "op"
        subprocess.run(
            [binary, "--bootstrap-retained-workload", db, "topics", IMPORTER.PREDECESSOR],
            cwd=ROOT, check=True, stdout=subprocess.DEVNULL,
        )
        repeated = subprocess.run(
            [binary, "--bootstrap-retained-workload", db, "topics", IMPORTER.PREDECESSOR],
            cwd=ROOT, capture_output=True, timeout=15,
        )
        assert repeated.returncode != 0
        with host(binary, root / "fresh.sqlite", operator, 0) as (_, fresh_port):
            fresh_actor = Actor(fresh_port)
            fresh_actor.event("topics", "file", {"title": "Authored default", "body": ""})
            fresh_frame = call(fresh_port, "/api/first?workload=topics", fresh_actor.cookie)[0]
            assert fresh_frame["descriptor"]["digest"] == IMPORTER.AUTHORED
            assert fresh_frame["view"]["topics"][0]["activity"]["createdAt"] > 0
        contents = snapshot.read_bytes() if snapshot else synthetic_snapshot()
        if not snapshot:
            future_capture = json.loads(contents)
            future_capture["topics"][0]["lastActivityAt"] = "2040-01-01T00:00:00.123Z"
            contents = json.dumps(future_capture).encode()
        imported = IMPORTER.import_data(db, contents, inherit_topic_classification=bool(snapshot))
        event_id = str(uuid4())
        args = {"title": "An authored activity baseline", "body": "Baseline"}
        with host(binary, db, operator, 0) as (_, port):
            owner, peer = Actor(port), Actor(port)
            prior = owner.event("topics", "file", args, event_id=event_id)
            key = f"[{imported['maxNumericId'] + 1}]"
            peer.event("topics", "addComment", {"topicId": key, "body": "Before cutover"})
            before = owner.view("topics")["topics"]
            before_detail = item(owner, key)
        original = read_activity(db)
        assert original[1] == imported["topics"]
        backup(db, revision)
        upgrade = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", revision, "topics"], cwd=ROOT, text=True,
        ))
        assert upgrade["from"] != upgrade["to"]
        assert read_activity(revision) == original
        with host(binary, revision, operator, port) as (_, port):
            assert owner.view("topics")["topics"] == before
            assert item(owner, key) == before_detail
            assert owner.event("topics", "file", args, event_id=event_id) == prior
            if not snapshot:
                archived = item(peer, "[1]")
                captured_clock = archived["discussion"]
                peer.event("topics", "addComment", {"topicId": "[1]", "body": "A current comment"})
                newer = item(peer, "[1]")
                assert newer["archive"] == archived["archive"]
                assert newer["discussion"]["lastActivityAt"] == captured_clock["lastActivityAt"]
                assert newer["discussion"]["commentCount"] == captured_clock["commentCount"] + 1
            rename = {"topicId": key, "title": "An updated activity label"}
            peer.event("topics", "renameTopic", rename, status=422)
            owner.event("topics", "renameTopic", rename)
            current = item(owner, key)
            prior_clock, current_clock = (row["discussion"] for row in (before_detail, current))
            assert current_clock["createdAt"] == prior_clock["createdAt"]
            assert current_clock["lastActivityAt"] >= prior_clock["lastActivityAt"]
            assert current_clock["commentRevision"] == prior_clock["commentRevision"] + 1
            owner.event("topics", "renameTopic", rename)
            assert item(owner, key) == current
            if browser:
                subprocess.run(
                    ["node", "runtime/row-client/test/topics-clock.cjs", f"http://127.0.0.1:{port}",
                     str(current["number"])],
                    cwd=ROOT, timeout=60, check=True,
                )
                after_browser = item(owner, key)["discussion"]
                assert after_browser["commentCount"] == current_clock["commentCount"]
                assert after_browser["commentRevision"] == current_clock["commentRevision"] + 2
                assert after_browser["lastActivityAt"] >= current_clock["lastActivityAt"]
            fresh = peer.event("topics", "file", {"title": "New activity clock", "body": ""})
            newest = next(row for row in peer.view("topics")["topics"] if row["title"] == "New activity clock")
            assert newest["activity"]["createdAt"] == newest["activity"]["lastActivityAt"]
            assert fresh["revision"] > prior["revision"]
        with host(binary, revision, operator, port):
            assert newest in peer.view("topics")["topics"]
        with host(binary, db, operator, port):
            assert owner.view("topics")["topics"] == before
            assert owner.event("topics", "file", args, event_id=event_id) == prior
        assert read_activity(db) == original
        assert read_activity(revision)[:2] == original[:2]
        seed = root / "capture.json"
        seed.write_bytes(synthetic_snapshot())
        imported_board = root / "imported"
        imported_default = IMPORTER.build(seed, imported_board, binary)
        assert imported_default["activityClock"] == IMPORTER.AUTHORED
        migrated = read_activity(imported_board / "topics.sqlite")
        assert migrated[1] == len(migrated[2]) == imported_default["topics"]
        print(f"Verified retained and authored activity clocks and paired rollback across {original[1]} archived Topics")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--snapshot", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.snapshot, args.browser)
