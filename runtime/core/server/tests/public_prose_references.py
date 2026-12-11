"""Verify authored numeric prose references, scoped edits and local lookup costs."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import http.client
import json
from pathlib import Path
import sqlite3
import statistics
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from view_subscription import read_frame

NAME = "service-manual"
SOURCE = ROOT / "row-patterns/samples/service-manual.tsx"
INCOMING = """SELECT e.source_number,e.source_key
    FROM row_public_prose_edges AS e INDEXED BY row_public_prose_reverse
    WHERE e.workload=?1 AND e.target_number=?2
      AND NOT EXISTS(SELECT 1 FROM row_item_archive AS a WHERE a.workload=e.workload AND a.row_key=e.source_key)
    ORDER BY e.source_number,e.source_key LIMIT ?3"""
OUTGOING = """SELECT e.target_number,t.row_key
    FROM row_public_prose_edges AS e JOIN row_public_prose_items AS t
      ON t.workload=e.workload AND t.number=e.target_number
    WHERE e.workload=?1 AND e.source_key=?2 ORDER BY e.target_number LIMIT ?3"""


def item(port, cookie, n, status=200):
    return call(port, "/api/item?" + urlencode({"workload": NAME, "key": f"[{n}]"}), cookie, status=status)[0]


def write(actor, number, title, body, **kwargs):
    return actor.event(NAME, "write", {"number": number, "heading": title, "instructions": body}, **kwargs)


def query_steps(database, sql, args, index):
    with closing(sqlite3.connect(database)) as db:
        plan = db.execute("EXPLAIN QUERY PLAN " + sql, args).fetchall()
        assert any(index in row[-1] for row in plan), plan
        steps = 0
        def tick():
            nonlocal steps
            steps += 1
            return 0
        db.set_progress_handler(tick, 1)
        rows = db.execute(sql, args).fetchall()
    return {"steps": steps, "rows": len(rows)}


def acceptance(binary, artifact, database, operator, browser):
    with host(binary, database, operator, 0) as (_, port):
        assert loader.install(operator, "default", NAME, artifact)["installed"]
        forged = json.loads(artifact)
        forged["display"]["publicItemProseReferences"]["body"] = "issuer"
        try:
            loader.install(operator, "default", "unchecked-prose", json.dumps(forged))
        except ValueError as error:
            assert "prose references" in str(error)
        else:
            raise AssertionError("An unprojected principal source was accepted")
        owner, peer = Actor(port), Actor(port)
        _, header = call(port, "/api/session?role=reader")
        reader = header.split(";")[0]
        write(owner, 1, "Bench setup", "Read [torque values][#2], #2, and [soon][#3].")
        write(owner, 2, "Fastener table", "")
        current = item(port, reader, 1)
        source = current["item"]
        assert [link["number"] for link in source["mentions"]] == [2]
        assert [span["text"] for span in source["bodyParts"] if "number" in span] == ["torque values"]
        assert [link["number"] for link in item(port, reader, 2)["item"]["backlinks"]] == [1]
        path = "/api/item/subscribe?" + urlencode({"workload": NAME, "key": "[1]", "seen": current["stamp"]})
        with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=8)) as feed:
            feed.request("GET", path, headers={"Cookie": reader})
            with feed.getresponse() as response:
                assert response.status == 200
                assert read_frame(response)["ready"]
                write(peer, 3, "Inspection checklist", "")
                assert [link["number"] for link in read_frame(response)["item"]["mentions"]] == [2, 3]
        if browser:
            subprocess.run(["node", "runtime/row-client/test/service-manual.cjs", f"http://127.0.0.1:{port}/"],
                           cwd=ROOT, timeout=45, check=True)
        write(peer, 1, "Wrong owner", "Ignore the original.", status=422)
        request_id = str(uuid4())
        replacement = "Use the [checklist][#3] instead."
        receipt = write(owner, 1, "Bench setup", replacement, event_id=request_id)
        assert item(port, reader, 2)["item"]["backlinks"] == []
        expected = item(port, reader, 3)
        assert expected["item"]["backlinks"][0]["title"] == "Bench setup"
        with closing(sqlite3.connect(database)) as db, db:
            db.execute("INSERT INTO crr_label_position(space) VALUES('fixture')")
        item(port, reader, 1, status=409)
        with closing(sqlite3.connect(database)) as db, db:
            db.execute("DELETE FROM crr_label_position WHERE space='fixture'")

    with closing(sqlite3.connect(database)) as db, db:
        db.execute("DELETE FROM row_public_prose_edges WHERE workload=?", (NAME,))
        db.execute("UPDATE row_public_prose_bindings SET revision=-1 WHERE workload=?", (NAME,))
    with host(binary, database, operator, port) as (_, port):
        assert write(owner, 1, "Bench setup", replacement, event_id=request_id) == receipt
        assert item(port, reader, 3) == expected
    print("Independent public prose references: canonical spans, late targets, scoped backlinks, exact replay and reopen")


def timed(port, actor, key, check):
    samples = []
    for index in range(23):
        start = perf_counter()
        data = item(port, actor.cookie, key)["item"]
        elapsed = (perf_counter() - start) * 1000
        check(data)
        if index >= 3:
            samples.append(elapsed)
    return {"n": len(samples), "medianMs": round(statistics.median(samples), 3),
            "p95Ms": round(sorted(samples)[18], 3)}


def scale(binary, artifact, database, operator):
    def crowded(data):
        assert data.get("moreBacklinks") and [link["number"] for link in data["backlinks"]] == list(range(3, 53))

    def unresolved(data):
        assert data["mentions"] == [] and "bodyParts" not in data

    with host(binary, database, operator, 0) as (_, port):
        assert loader.install(operator, "default", NAME, artifact)["installed"]
        owner = Actor(port)
        write(owner, 1, "Shared drive", "")
        start = 0
        for size in (100, 1000, 10000):
            with ThreadPoolExecutor(max_workers=16) as workers:
                list(workers.map(lambda i: write(owner, i + 3, f"Module {i}", "Read [the drive][#1]."), range(start, size)))
            crowd = timed(port, owner, 1, crowded)
            outgoing_size = min(size, 2500)  # The HTTP event envelope has a 32 KiB limit.
            noise = "".join(f"[x][#{20000+i}]" for i in range(outgoing_size))
            write(owner, 2, "Dense unresolved references", noise)
            missing = timed(port, owner, 2, unresolved)
            print(json.dumps({"candidateRows": size, "unresolvedReferences": outgoing_size, "crowdedGet": crowd, "unresolvedGet": missing,
                "incomingSql": query_steps(database, INCOMING, (NAME, 1, 51), "row_public_prose_reverse"),
                "unresolvedSql": query_steps(database, OUTGOING, (NAME, "[2]", 51), "PRIMARY KEY"),
            }), flush=True)
            start = size


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    parser.add_argument("--scale", action="store_true")
    args = parser.parse_args()
    artifact = loader.compile_source(SOURCE, SOURCE.with_suffix(".lock.json"), "Service manual")
    with TemporaryDirectory(prefix="public-prose-") as folder, TemporaryDirectory(
        prefix="prose-op-", dir="/tmp"
    ) as operator:
        db = Path(folder) / "journal.sqlite"
        if args.scale:
            scale(args.binary.resolve(), artifact, db, Path(operator))
        else:
            acceptance(args.binary.resolve(), artifact, db, Path(operator), args.browser)
