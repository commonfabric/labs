"""Exercise verified item routes, reload, history and principal changes."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
from uuid import uuid4
from urllib.parse import urlencode

from http_acceptance import Actor, call
from presentation_cutover import artifact_file, catalog, entry
from unittest.mock import patch
import os
from installed_pattern import ROOT, host, loader
from topics_edit import archive_state, copied


def fixture(directory):
    source = ROOT / "row-patterns/samples/checklist.tsx"
    text = source.read_text().replace("  requestId,", "  publicItemArchive,\n  publicItemRoute,\n  publicRecordLookup,\n  requestId,")
    text = text.replace("items.putKey(compositeKey(issuer, requestId()),", "items.putKey(title === \"Calibration retained\" ? \"W-0041 / gauge\" : title,")
    text = text.replace(".toSorted((a, b) => compareRowKeys(a, b)).map", ".toSorted((a, b) => compareRowKeys(a, b)).slice(0, 3).map")
    text = text.replace("export default pattern", 'export const records = publicRecordLookup("items", ["title"]);\nexport const route = publicItemRoute("key");\nexport const history = publicItemArchive("provenance", ["sourceStamp", "remarks"], "immutable");\n\nexport default pattern')
    text = text.replace('<section aria-label="Shared checklist">', '<section aria-label="Workshop records" data-item-list="">').replace("<h2>Shared checklist</h2>", "<h2>Workshop records</h2>")
    text = text.replace("<span>{item.title}</span>", '<a href="#workshop-ledger" data-item-key={item.$key}>Choose the gauge</a>')
    authored = directory / "workshop-ledger.tsx"
    authored.write_text(text)
    return loader.compile_source(authored, source.with_suffix(".lock.json"), "Workshop records")


def prepare_retained_route(binary, directory, database):
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as stored:
        latest = stored.execute(
            """SELECT revision, artifact FROM crr_plan_cutovers
               JOIN crr_plan_versions USING(workload,revision)
               WHERE workload='topics' ORDER BY revision DESC LIMIT 1"""
        ).fetchone()
    if latest and latest[0] >= 14:
        display = json.loads(latest[1])["display"]
        assert display["publicItemRoute"] == "number"
        if latest[0] == 14:
            assert "publicItemArchive" not in display
        return
    # Persist an earlier display with the same checked projection,
    # then reopen against the new release and use its route metadata.
    canonical = catalog(binary)
    topic = entry(canonical, "topics")
    prior = json.loads(json.dumps(topic["artifact"]))
    del prior["display"]["publicItemArchive"]
    # Rev 14 already has the route but no archive projection.
    topic.pop("itemDetailAddon")
    prior["fieldLock"]["revision"] = 14
    old = json.loads(json.dumps(prior))
    old["fieldLock"]["revision"] = 13
    topic["artifact"] = old
    override = artifact_file(directory, "old-catalog", canonical)
    selected = artifact_file(directory, "retained-display", prior)
    with patch.dict(os.environ, {"CF_ROW_CATALOG": str(override)}):
        upgrade = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "topics", selected], text=True,
        ))
        assert upgrade["lockRevision"] == 14 and upgrade["rewrittenRows"] == 0


def run(binary, snapshot):
    with tempfile.TemporaryDirectory(prefix="row-item-route-") as folder:
        directory = Path(folder)
        database = directory / "trial.sqlite"
        if snapshot:
            copied(snapshot, database)
            subprocess.run([binary, "--migrate-item-archives", database], check=True)
            archive = archive_state(database)
            prepare_retained_route(binary, directory, database)
        operator = directory / "op"
        artifact = fixture(directory)
        source = ROOT / "row-patterns/samples/trail-register.tsx"
        register = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Trail markers"))
        route = {"id": "trail-register", "file": str(source), "private": False,
                 "predict": False, "numericItemPath": "mile", "artifact": register}
        entries = catalog(binary)
        configured = artifact_file(directory, "register-catalog", [*entries, route])
        duplicate = artifact_file(directory, "duplicate-path", [*entries, {**route, "numericItemPath": "top"}])
        bad = subprocess.run([binary, directory / "invalid.sqlite", "0"],
                             env={**os.environ, "CF_ROW_CATALOG": str(duplicate)},
                             capture_output=True, text=True, timeout=10)
        assert bad.returncode and "unique canonical slugs" in bad.stderr
        with host(binary, database, operator, 0, catalog=configured) as (_, port):
            assert loader.install(operator, "default", "workshop-ledger", artifact)["installed"]
            forbidden = json.loads(artifact)
            del forbidden["display"]["publicRecordLookup"]
            try:
                loader.install(operator, "default", "unbound-item", json.dumps(forbidden))
            except ValueError as error:
                assert "requires a checked public record" in str(error)
            else:
                raise AssertionError("An unbound item route was accepted")
            forbidden = json.loads(artifact)
            forbidden["display"]["publicItemRoute"] = "number"
            try:
                loader.install(operator, "default", "wrong-item-key", json.dumps(forbidden))
            except ValueError as error:
                assert "requires a verified key format" in str(error)
            else:
                raise AssertionError("A numeric route without a number projection was accepted")
            for output in ("title", "authorship", "issuer", "canEdit"):
                forbidden = json.loads(artifact)
                forbidden["display"]["publicItemArchive"]["output"] = output
                try:
                    loader.install(operator, "default", "invalid-archive", json.dumps(forbidden))
                except ValueError as error:
                    assert "Invalid public item archive projection" in str(error)
                else:
                    raise AssertionError("A colliding or authority-shaped archive output was accepted")
            forbidden = json.loads(artifact)
            forbidden["display"]["publicItemArchive"]["protection"] = "follow"
            try:
                loader.install(operator, "default", "unknown-protection", json.dumps(forbidden))
            except ValueError as error:
                assert "Invalid public item archive projection" in str(error)
            else:
                raise AssertionError("An unknown archive protection was accepted")
            assert loader.install(operator, "default", "other-ledger", artifact)["installed"]
            writer = Actor(port)
            _, cookie = call(port, "/api/session?role=reader")
            reader = cookie.split(";")[0]
            writer.event("trail-register", "post", {"number": 13, "label": "Cedar crossing"})
            record = call(port, "/api/item?workload=trail-register&key=%5B13%5D", reader)[0]
            first = call(port, "/api/first?workload=trail-register&item=%5B13%5D", reader)[0]
            identity = {"workload": "trail-register", "digest": first["descriptor"]["digest"]}
            assert first["itemDetail"] == {**identity, **record} and first["actor"] == record["actor"]
            absent = call(port, "/api/first?workload=trail-register&item=%5B14%5D", reader)[0]
            assert absent["itemDetail"] == {**identity, "key": "[14]", "actor": record["actor"], "missing": True}
            call(port, "/api/first?workload=trail-register&item=%5B13%5D&instance=efd4303b-22a7-48f5-8eac-c505e9fa5797", reader, status=400)
            call(port, "/api/first?workload=topics&topic=%5B1%5D&item=%5B1%5D", reader, status=400)
            writer.event("workshop-ledger", "add", {"title": "Calibration retained"})
            href = "/api/item?" + urlencode({"workload": "workshop-ledger", "key": "W-0041 / gauge"})
            assert call(port, href, reader)[0]["item"]["title"] == "Calibration retained"
            writer.event("other-ledger", "add", {"title": "Calibration retained"})
            with sqlite3.connect(database) as db:
                captured = {
                    "sourceStamp": "paper ledger copy",
                    "remarks": [{"recordedName": "Historical signer", "text": "Recalibrated"}],
                    "issuer": "foreign-author",
                    "canEdit": True,
                }
                db.execute("INSERT INTO row_item_archive(workload,row_key,detail) VALUES(?,?,?)",
                           ("workshop-ledger", "W-0041 / gauge", json.dumps(captured)))
                db.execute("INSERT INTO row_item_archive(workload,row_key,detail) VALUES(?,?,?)",
                           ("workshop-ledger", "unknown", json.dumps(captured)))
                plan = db.execute(
                    "EXPLAIN QUERY PLAN SELECT detail FROM row_item_archive WHERE workload=? AND row_key=?",
                    ("workshop-ledger", "W-0041 / gauge"),
                ).fetchall()
                steps = [row[3] for row in plan]
                assert len(steps) == 1 and "USING PRIMARY KEY" in steps[0], steps
            item = call(port, href, reader)[0]["item"]
            assert item == {
                "key":"W-0041 / gauge", "title":"Calibration retained",
                "provenance":{"sourceStamp":captured["sourceStamp"],"remarks":captured["remarks"]},
            }
            assert call(port, href, writer.cookie)[0]["item"] == item
            other = href.replace("workshop-ledger", "other-ledger")
            assert "provenance" not in call(port, other, reader)[0]["item"]
            call(port, "/api/item?workload=workshop-ledger&key=unknown", reader, status=404)
            call(port, href, status=401)
            call(port, "/api/item?workload=home&key=W-0041", reader, status=404)

            writer.event("workshop-ledger", "check", {"id": "W-0041 / gauge", "done": False},
                         status=422)
            edit = {"id": "W-0041 / gauge", "done": True}
            request_id = str(uuid4())
            blocked = writer.event("workshop-ledger", "check", edit, event_id=request_id, status=422)
            assert writer.event("workshop-ledger", "check", edit, event_id=request_id, status=422) == blocked
            assert call(port, href, writer.cookie)[0]["item"] == item
            writer.event("other-ledger", "check", edit)
            assert writer.view("other-ledger")["items"][0]["done"]
            writer.event("workshop-ledger", "add", {"title": "Writable gauge"})
            writer.event("workshop-ledger", "check", {"id": "Writable gauge", "done": True})
            assert next(row for row in writer.view("workshop-ledger")["items"]
                        if row["$key"] == "Writable gauge")["done"]

            if not snapshot:
                writer.event("topics", "file", {"title": "Captured archive topic", "body": "Archived source"})
                with sqlite3.connect(database) as db:
                    metadata = {"authorName": "Archived member", "commentCount": 0}
                    unprojected = {**metadata, "sourceOnly": "Unselected archive field"}
                    db.execute("INSERT INTO row_item_archive VALUES('topics',?,?,?)",
                               ("[1]", json.dumps(metadata), json.dumps(unprojected)))
                number = 1
            else:
                with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
                    number, = db.execute(
                        """SELECT t.number FROM row_item_archive a
                           JOIN row_topic_activity t USING(row_key)
                           WHERE a.workload='topics' ORDER BY t.number LIMIT 1"""
                    ).fetchone()
            key = json.dumps([number], separators=(",", ":"))
            if not snapshot:
                def activity_state(connection):
                    return connection.execute(
                        "SELECT relation,body FROM row_values WHERE workload='topics' "
                        "AND scope='' AND row_key=? ORDER BY relation", (key,),
                    ).fetchall()

                with closing(sqlite3.connect(database)) as stored:
                    before_attempt = activity_state(stored)
                    assert any(relation == "activityClocks" for relation, _ in before_attempt)
                    writer.event("topics", "renameTopic", {"topicId": key, "title": "Forbidden"}, status=422)
                    writer.event("topics", "editTopicBody", {"topicId": key, "body": "Forbidden"}, status=422)
                    writer.event("topics", "renameTopic",
                                 {"topicId": key, "title": "Captured archive topic"}, status=422)
                    assert activity_state(stored) == before_attempt
            old, _ = call(port, "/api/topic?" + urlencode({"key": key}), reader)
            current, _ = call(port, "/api/item?" + urlencode({"workload": "topics", "key": key}), reader)
            assert current.pop("actor")["role"] == "reader"
            assert current == {"ok": True, "item": old["topic"], "stamp": old["stamp"]}
            assert "archive" in current["item"] and "canEdit" not in current["item"]
            assert "sourceOnly" not in current["item"]["archive"]
            assert "authorship" not in current["item"]
            subprocess.run(
                ["node", ROOT / "runtime/row-client/test/item-route.cjs"],
                cwd=ROOT, check=True, text=True, timeout=65,
                input=json.dumps({"origin": f"http://127.0.0.1:{port}",
                                  "writer": writer.cookie, "reader": reader,
                                  "archived": {"number": number, "title": current["item"]["title"]}}),
            )
        if snapshot:
            assert archive_state(database) == archive
    print("Verified canonical item reload, Back, offline clearing, reader reauthorization and unchanged archived detail")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--copy-archive", type=Path)
    args = parser.parse_args()
    run(args.binary.resolve(), args.copy_archive and args.copy_archive.resolve())
