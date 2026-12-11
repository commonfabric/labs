"""Measure a 100,000-row online Integer shift under same-space admissions."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import hashlib
import json
import math
from pathlib import Path
import sqlite3
from tempfile import TemporaryDirectory
import time
from uuid import uuid4

from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

ROWS = 100_000
OFFSET = 37
NAME = "migration-counter"


def fixture(directory):
    source = ROOT / "row-patterns/samples/migration-counter.ts"
    lock = source.with_suffix(".lock.json")
    current = loader.compile_source(source, lock, "Migration counter")
    prior = json.loads(current)["fieldLock"]
    field = prior["relations"][0]["fields"][0]
    prior_revision = prior["revision"]
    prior["revision"] += 1
    field_id = field["id"]
    field["name"] = "amount"
    field["previousNames"] = ["value"]
    next_source = directory / "candidate.ts"
    next_source.write_text(source.read_text()
        .replace("interface Counter {\n  value:", "interface Counter {\n  amount:")
        .replace("value: event.value", "amount: event.value")
        .replace('"seed000000", "value"', '"seed000000", "amount"'))
    next_lock = directory / "candidate.lock.json"
    next_lock.write_text(json.dumps(prior))
    candidate = loader.compile_source(next_source, next_lock, "Migration counter")
    assert json.loads(current)["plan"] == json.loads(candidate)["plan"]
    return current, json.loads(candidate), field_id, prior_revision


def operator_transform(operator, request, turns=None, *, status=200, space="default"):
    path = f"/spaces/{space}/migrate/{NAME}" + (f"?turns={turns}" if turns is not None else "")
    with closing(loader.OperatorConnection(operator)) as conn:
        conn.timeout = 180
        conn.request("POST", path, json.dumps(request), {"Content-Type": "application/json"})
        with conn.getresponse() as response:
            result = json.load(response)
            assert response.status == status, result
            return result


def typed_table(db):
    descriptor, = db.execute(
        "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='counters'", (NAME,)
    ).fetchone()
    desc = json.loads(descriptor)
    table = "p_" + hashlib.sha256((NAME + "\0" + desc["relation_id"]).encode()).hexdigest()
    return table, "f_" + desc["fields"][0]["id"]


def percentile_95(values):
    return sorted(values)[math.ceil(0.95 * len(values)) - 1]


def setup(database, count=ROWS):
    with sqlite3.connect(database) as db:
        table, field = typed_table(db)
        db.executemany(
            f"INSERT INTO {table}(scope,row_key,visibility,{field}) VALUES ('',?,0,?)",
            ((f"seed{index:06d}", index) for index in range(count)),
        )


def check(binary):
    with TemporaryDirectory(dir="/tmp", prefix="online-transform-") as directory:
        root = Path(directory)
        database, operator = root / "rows.sqlite", root / "op"
        source, candidate, field, revision = fixture(root)
        with host(binary, database, operator, 0) as (_, port):
            digest = loader.install(operator, "default", NAME, source)["digest"]
            actor = Actor(port)
        setup(database)
        request = {
            "expectedDigest": digest, "expectedLockRevision": revision,
            "artifact": candidate, "relation": "counters", "fieldId": field, "offset": OFFSET,
        }
        before_id = str(uuid4())
        baseline = []
        with host(binary, database, operator, port) as (process, _):
            assert actor.view(NAME)["focus"] == 0
            for index in range(150):
                start = time.monotonic()
                actor.event(NAME, "set", {"id": "seed000001", "value": index})
                baseline.append(time.monotonic() - start)
            copied = 0
            while copied < 4:
                assert operator_transform(operator, request, turns=2)["transferring"]
                with sqlite3.connect(database) as db:
                    copied, = db.execute("SELECT copied FROM crr_transform_jobs WHERE workload=?", (NAME,)).fetchone()
            receipt = actor.event(NAME, "set", {"id": "seed000000", "value": 900}, event_id=before_id)
            actor.event(NAME, "clear", {"id": "seed000003"})
            actor.event(NAME, "set", {"id": "seed100000", "value": 123})
            assert actor.view(NAME)["focus"] == 900
            with sqlite3.connect(database) as db:
                assert db.execute("SELECT copied FROM crr_transform_jobs WHERE workload=?", (NAME,)).fetchone() == (copied,)
                assert db.execute("SELECT count(*) FROM crr_transform_dirty WHERE workload=?", (NAME,)).fetchone() == (3,)
            process.kill()
            process.wait(timeout=5)

        last_id = None
        measured = []
        with host(binary, database, operator, port) as (process, _), ThreadPoolExecutor(max_workers=1) as pool:
            assert actor.view(NAME)["focus"] == 900
            future = pool.submit(operator_transform, operator, request)
            index = 0
            while not future.done():
                last_id = str(uuid4())
                value = 1000 + index
                start = time.monotonic()
                actor.event(NAME, "set", {"id": "seed000001", "value": value}, event_id=last_id)
                measured.append(time.monotonic() - start)
                index += 1
            result = future.result()
            assert result["from"] == result["to"] == digest
            progress = result["transformation"]
            assert progress["copiedRows"] == ROWS - 1 + 2, progress
            assert progress["recheckedRows"] >= 3
            assert len(measured) >= 30, len(measured)
            baseline_ms = percentile_95(baseline) * 1000
            live_ms = percentile_95(measured) * 1000
            print(json.dumps({"baselineP95Ms":baseline_ms,"migrationP95Ms":live_ms,
                  "ratio":live_ms/baseline_ms,"writes":len(measured),**progress}), flush=True)
            assert live_ms <= 10 * baseline_ms, (baseline_ms, live_ms)
            assert actor.view(NAME)["focus"] == 900 + OFFSET
            assert actor.event(NAME, "set", {"id": "seed000000", "value": 900}, event_id=before_id) == receipt

            with sqlite3.connect(database) as db:
                table, field = typed_table(db)
                ingress, = db.execute(
                    "SELECT ingress FROM receipts WHERE workload=? AND event_id=?",
                    (NAME, last_id),
                ).fetchone()
                generation, = db.execute(
                    """SELECT plan.lock_revision FROM event_batches batch
                        JOIN crr_batch_plan plan ON plan.sequence=batch.sequence
                        JOIN json_each(batch.events) AS event
                        WHERE batch.workload=? AND event.value=?""",
                    (NAME, str(int.from_bytes(ingress, "big"))),
                ).fetchone()
                final_value = value + (OFFSET if generation == revision else 0)
                with db:
                    expected = {0: 900 + OFFSET, 1: final_value, ROWS: 123 + OFFSET}
                    observed = db.execute(f"SELECT row_key,{field} FROM {table} ORDER BY row_key").fetchall()
                    assert len(observed) == ROWS
                    for key, saved in observed:
                        number = int(key[4:])
                        assert number != 3 and saved == expected.get(number, number + OFFSET), (key,saved)
                assert db.execute("SELECT count(*) FROM crr_transform_jobs").fetchone() == (0,)
                total_turns, max_rows, rows_processed = db.execute(
                    "SELECT count(*),max(rows),sum(rows) FROM crr_transform_batches WHERE workload=? AND lock_revision=?",
                    (NAME, revision + 1),
                ).fetchone()
                assert total_turns == progress["turns"] and 0 < max_rows <= 64
                assert rows_processed == progress["copiedRows"] + progress["recheckedRows"]
            actor.event(NAME, "set", {"id": "seed000000", "value": 700})
            assert actor.view(NAME)["focus"] == 700
            process.kill()
            process.wait(timeout=5)
        with host(binary, database, operator, port):
            assert operator_transform(operator, request, status=409)["ok"] is False
            assert actor.view(NAME)["focus"] == 700
    print("100,000-row transform preserves live writes, prior receipts and both restart boundaries")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
