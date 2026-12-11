"""Verify declared public point reads and rehearse a populated archival cutover."""

import argparse
from contextlib import closing
from copy import deepcopy
import json
import os
from pathlib import Path
import sqlite3
import statistics
import subprocess
import tempfile
import time
from unittest.mock import patch
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from installed_pattern import ROOT, host, loader
from presentation_cutover import artifact_file, catalog, entry
from topics_edit import archive_state, copied

BOARD = "topics"
WORKSHOP = "workshop-ledger"


def read(port, name, key, cookie, status=200):
    return call(port, "/api/record?" + urlencode({"workload": name, "key": key}), cookie, status=status)[0]


def topic(port, key, cookie, status=200):
    return call(port, "/api/topic?" + urlencode({"key": key}), cookie, status=status)[0]


def checked_fixture(binary, directory):
    checklist = ROOT / "row-patterns/samples/checklist.tsx"
    source = checklist.read_text().replace("  requestId,", "  publicRecordLookup,\n  requestId,")
    source = source.replace("export default pattern", 'export const itemRecord = publicRecordLookup("items", ["label"]);\n\nexport default pattern')
    source = source.replace(".toSorted((a, b) => compareRowKeys(a, b)).map", ".toSorted((a, b) => compareRowKeys(a, b)).slice(0, 1).map")
    source = source.replace("items.putKey(compositeKey(issuer, requestId()),", "items.putKey(title,")
    source = source.replace('items: (Item & { $key: string })[];', 'items: (Omit<Item, "title"> & { $key: string; label: string })[];')
    source = source.replace('    title: row.title,', '    label: row.title,').replace('{item.title}', '{item.label}')
    authored = directory / "workshop-ledger.tsx"
    authored.write_text(source)
    artifact = json.loads(loader.compile_source(authored, checklist.with_suffix(".lock.json"), "Workshop Ledger"))
    assert artifact["display"]["publicRecordLookup"] == {"window": "items", "fields": ["label"]}
    private_catalog = artifact_file(directory, "private", [{
        "id": WORKSHOP, "artifact": artifact, "private": True,
        "predict": False, "file": str(authored),
    }])
    private = subprocess.run(
        [binary, "--print-compiled-plan", WORKSHOP],
        env={**os.environ, "CF_ROW_CATALOG": str(private_catalog)},
        text=True, capture_output=True,
    )
    assert private.returncode and "bounded public keyed projection" in private.stderr
    database, operator = directory / "fixture.sqlite", directory / "op"
    with host(binary, database, operator, 0) as (_, port):
        assert loader.install(operator, "default", WORKSHOP, json.dumps(artifact))["installed"]
        invalid = deepcopy(artifact)
        invalid["display"]["publicRecordLookup"]["fields"].append("unprojected")
        try:
            loader.install(operator, "default", "invalid-workshop", json.dumps(invalid))
        except ValueError as error:
            assert "bounded public keyed projection" in str(error)
        else:
            raise AssertionError("An unprojected column was admitted")
        writer = Actor(port)
        actor, cookie = call(port, "/api/session?role=reader")
        assert actor["actor"]["role"] == "reader"
        reader = cookie.split(";")[0]
        read(port, WORKSHOP, "unknown", reader, status=404)
        added = ["W-0002", "W-0447", "W-2092"]
        for title in added:
            writer.event(WORKSHOP, "add", {"title": title})
        selected, = writer.view(WORKSHOP)["items"]
        assert selected["$key"] in added
        other = title = next(title for title in added if title != selected["$key"])
        assert title in added and title != selected["label"]
        expected = {"ok": True, "record": {"key": other, "label": title}}
        assert read(port, WORKSHOP, other, writer.cookie) == read(port, WORKSHOP, other, reader) == expected
        read(port, WORKSHOP, other, None, status=401)
        read(port, "home", other, reader, status=404)
        read(port, WORKSHOP, "W-0003", reader, status=404)
    with host(binary, database, operator, port):
        assert read(port, WORKSHOP, other, reader) == expected


def archived_board(binary, directory, snapshot, previous):
    database = directory / "copied-topics.sqlite"
    copied(snapshot, database)
    subprocess.run([binary, "--migrate-item-archives", database], check=True)
    baseline = archive_state(database)
    assert baseline[0] >= 4000
    selected_catalog = catalog(binary)
    current = entry(selected_catalog, BOARD)
    successor = current["artifact"]
    predecessor = entry(json.loads((previous / "demo-catalog.json").read_bytes()), BOARD)["artifact"]
    assert predecessor["plan"] == successor["plan"]
    assert "publicRecordLookup" not in predecessor["display"]
    current["artifact"] = predecessor
    override = artifact_file(directory, "old-catalog", selected_catalog)
    successor_file = artifact_file(directory, "successor", successor)

    with patch.dict(os.environ, {"CF_ROW_CATALOG": str(override)}):
        with running_server(binary, database) as port:
            writer = Actor(port)
            visible = {row["$key"] for row in writer.view(BOARD)["topics"]}
            with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
                archived = next(key for key, in
                                db.execute("SELECT row_key FROM row_item_archive WHERE workload='topics' ORDER BY row_key")
                                if key not in visible)
            prior = topic(port, archived, writer.cookie)
            assert prior["topic"]["archive"] is not None
            assert prior["topic"].get("canEdit") is not True
            read(port, BOARD, archived, writer.cookie, status=404)
            event_id = str(uuid4())
            args = {"title": "Synthetic point-read probe", "body": "Disposable copy"}
            receipt = writer.event(BOARD, "file", args, event_id=event_id)
            latest = next(row["$key"] for row in writer.view(BOARD)["topics"] if row["title"] == args["title"])
            authored_detail = topic(port, latest, writer.cookie)
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, BOARD, successor_file], text=True,
        ))
    assert report["from"] == report["to"] and report["rewrittenRows"] == 0
    assert archive_state(database) == baseline
    with running_server(binary, database, port):
        assert writer.event(BOARD, "file", args, event_id=event_id) == receipt
        assert topic(port, archived, writer.cookie) == prior
        assert topic(port, latest, writer.cookie) == authored_detail
        actor, reader_cookie = call(port, "/api/session?role=reader")
        assert actor["actor"]["role"] == "reader"
        reader = reader_cookie.split(";")[0]
        for key, detail in ((archived, prior), (latest, authored_detail)):
            expected = {field: detail["topic"][field] for field in ("key", "number", "title", "body")}
            assert read(port, BOARD, key, writer.cookie)["record"] == expected
            assert read(port, BOARD, key, reader)["record"] == expected
        read(port, BOARD, "missing-record", reader, status=404)
        samples = []
        for _ in range(30):
            start = time.perf_counter()
            read(port, BOARD, archived, reader)
            samples.append(1000 * (time.perf_counter() - start))
    assert archive_state(database) == baseline
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        sql = "SELECT body FROM rows WHERE workload=? AND scope=? AND relation=? AND row_key=?"
        parameters = (BOARD, "", "topics", archived)
        plan = db.execute("EXPLAIN QUERY PLAN " + sql, parameters).fetchall()
        assert len(plan) == 1 and "SEARCH" in plan[0][-1] and "row_key=?" in plan[0][-1]
        steps = 0

        def count_step():
            nonlocal steps
            steps += 1
            return 0

        db.set_progress_handler(count_step, 1)
        assert len(db.execute(sql, parameters).fetchall()) == 1
        assert steps < 32
    print(f"{baseline[0]} unchanged archived topics, exact old detail and receipt, {steps} SQLite steps for the row seek, point-read median {statistics.median(samples):.2f} ms (30 loopback reads)")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--copy-archive", type=Path)
    parser.add_argument("--previous-release", type=Path)
    args = parser.parse_args()
    if bool(args.copy_archive) != bool(args.previous_release):
        parser.error("supply both --copy-archive and --previous-release")
    with tempfile.TemporaryDirectory(prefix="public-record-") as root:
        directory = Path(root)
        checked_fixture(args.binary.resolve(), directory)
        print("Independently installed workshop exposes only its declared field, including an off-window record")
        if args.copy_archive:
            archived_board(args.binary.resolve(), directory, args.copy_archive.resolve(), args.previous_release.resolve())
