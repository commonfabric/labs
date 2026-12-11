"""Verify authored find on installed orders and compare indexed and ordinary walks."""

import argparse
from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
from statistics import median
import subprocess
import sys
import tempfile
from time import perf_counter_ns

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

NAME = "orders"


def populate(database, size, duplicates):
    with closing(sqlite3.connect(database)) as db, db:
        encoded, = db.execute(
            "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='orders'",
            (NAME,),
        ).fetchone()
        layout = json.loads(encoded)
        table = "p_" + sha256(f"{NAME}\0{layout['relation_id']}".encode()).hexdigest()
        fields = {field["storage"]: "f_" + field["id"] for field in layout["fields"]}
        insert = f"""INSERT INTO {table}(scope,row_key,visibility,{fields['number']},{fields['title']})
            VALUES('',?,0,?,?)"""
        db.executemany(insert, ((f"history-{i:06}", 10_000 + i, b"History") for i in range(size)))
        if duplicates:
            # Historical same-number rows are deliberately seeded out of key order.
            db.executemany(insert, [
                ("b-rename", 741, b"Remaining rename"), ("a-rename", 741, b"First rename"),
                ("b-delete", 742, b"Remaining delete"), ("a-delete", 742, b"First delete"),
            ])


def installed(binary, artifact):
    with tempfile.TemporaryDirectory(prefix="row-find-authoring-", dir="/tmp") as scratch:
        root = Path(scratch)
        operator = root / "operator"
        database = root / "orders.sqlite"
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", NAME, artifact)
            first, peer = Actor(port), Actor(port)
            first.event(NAME, "file", {"number": 701, "title": "Selected"})
            peer.event(NAME, "check", {"number": 701, "title": "Selected"})
            peer.event(NAME, "check", {"number": 999, "title": "Missing"}, status=422)
        populate(database, 100, True)
        with host(binary, database, operator, port):
            peer.event(NAME, "check", {"number": 741, "title": "First rename"})
            peer.event(NAME, "check", {"number": 741, "title": "Remaining rename"}, status=422)
            first.event(NAME, "renumberFirst", {
                "id": "a-rename", "number": 741, "nextNumber": 751,
                "priorTitle": "First rename", "nextTitle": "Remaining rename",
            })
            peer.event(NAME, "check", {"number": 741, "title": "Remaining rename"})
            peer.event(NAME, "check", {"number": 751, "title": "First rename"})
            first.event(NAME, "removeFirst", {
                "id": "a-delete", "number": 742,
                "priorTitle": "First delete", "nextTitle": "Remaining delete",
            })
            peer.event(NAME, "check", {"number": 742, "title": "Remaining delete"})


def measure(binary, artifact, size, mode):
    with tempfile.TemporaryDirectory(prefix="row-find-scale-", dir="/tmp") as scratch:
        root = Path(scratch)
        operator = root / "operator"
        database = root / "orders.sqlite"
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", NAME, artifact)
            actor = Actor(port)
            actor.event(NAME, "file", {"number": 701, "title": "Selected"})
        populate(database, size, False)
        with host(binary, database, operator, port):
            samples = []
            for trial in range(16):
                start = perf_counter_ns()
                actor.event(NAME, "check", {"number": 701, "title": "Selected"})
                elapsed = (perf_counter_ns() - start) / 1_000_000
                if trial:
                    samples.append(elapsed)
        print(json.dumps({"path": mode, "history": size, "matchedMedianMs": round(median(samples), 2)}),
              flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda path: Path(path).resolve())
    parser.add_argument("native", type=lambda path: Path(path).resolve())
    parser.add_argument("wasm", type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    source = ROOT / "runtime/core/tests/composition/fixtures/natural-find-handlers.ts"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"),
                                     "Natural-key handlers", view_inputs=True)
    installed(args.binary, artifact)
    subprocess.run(
        ["node", "runtime/core/tests/composition/natural-find.mjs", args.native, args.wasm],
        input=artifact, cwd=ROOT, check=True,
    )
    ordinary = json.loads(artifact)
    # Keep exactly the same executable and typed storage without the optional provider index.
    del ordinary["display"]["queryBinding"]
    for size in (100, 10_000):
        measure(args.binary, json.dumps(ordinary), size, "ordinary")
        measure(args.binary, artifact, size, "indexed")
