"""Exercise authored writer counts against an indexed order relation."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from hashlib import sha256
from http.client import HTTPConnection
import json
from pathlib import Path
import sqlite3
from statistics import median
import sys
import tempfile
from time import perf_counter_ns
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

NAME = "orders"


def history(database, size):
    with closing(sqlite3.connect(database)) as db, db:
        encoded, = db.execute(
            "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='orders'",
            (NAME,),
        ).fetchone()
        layout = json.loads(encoded)
        table = "p_" + sha256(f"{NAME}\0{layout['relation_id']}".encode()).hexdigest()
        fields = {field["storage"]: "f_" + field["id"] for field in layout["fields"]}
        db.executemany(f"""INSERT INTO {table}
            (scope,row_key,visibility,{fields['number']},{fields['title']}) VALUES('',?,0,?,?)""",
                       ((f"history-{i:06}", 10_000 + i, b"Old order") for i in range(size)))


def check_atomic_move(binary, artifact):
    with tempfile.TemporaryDirectory(prefix="row-indexed-handler-", dir="/tmp") as scratch:
        root = Path(scratch)
        database = root / "orders.sqlite"
        with host(binary, database, root / "operator", 0) as (_, port):
            loader.install(root / "operator", "default", NAME, artifact)
            writer, peer = Actor(port), Actor(port)
            writer.event(NAME, "file", {"number": 701, "title": "Original"})
            writer.event(NAME, "file", {"number": 704, "title": "Other"})
            original = {row["number"]: row for row in writer.view(NAME)["orders"]}
            change = {"id": original[701]["$key"], "priorNumber": 701,
                      "number": 702, "title": "Moved order"}
            # A failed staged check must roll back the row written earlier in the same handler.
            refusal = writer.event(NAME, "move", {**change, "id": original[704]["$key"]}, status=422)
            assert refusal["error"]["message"] == "Event precondition failed", refusal
            assert {row["number"]: row for row in writer.view(NAME)["orders"]} == original
            writer.event(NAME, "move", change)
            peer.event(NAME, "check", {"number": 701}, status=422)
            peer.event(NAME, "check", {"number": 702})
            writer.event(NAME, "file", {"number": 702, "title": "Duplicate"}, status=422)
            moved = {row["number"]: row for row in peer.view(NAME)["orders"]}
            assert moved == {702: {"$key": original[701]["$key"], "number": 702,
                                    "title": "Moved order"}, 704: original[704]}

            def file(actor):
                payload = {"id": str(uuid4()), "workload": NAME, "action": "file",
                           "args": {"number": 703, "title": f"Order from {actor.id}"}}
                with closing(HTTPConnection("127.0.0.1", port, timeout=5)) as connection:
                    connection.request("POST", "/api/event", json.dumps(payload),
                                       {"Cookie": actor.cookie, "Content-Type": "application/json"})
                    response = connection.getresponse()
                    reply = json.loads(response.read())
                    assert response.status in (200, 422), reply
                    return response.status

            with ThreadPoolExecutor(max_workers=2) as pool:
                assert sorted(pool.map(file, (writer, peer))) == [200, 422]
            peer.event(NAME, "check", {"number": 703})


def measure(binary, artifact, size, mode):
    with tempfile.TemporaryDirectory(prefix="row-indexed-scale-", dir="/tmp") as scratch:
        root = Path(scratch)
        database = root / "orders.sqlite"
        operator = root / "operator"
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", NAME, artifact)
            actor = Actor(port)
            actor.event(NAME, "file", {"number": 701, "title": "Selected"})
        history(database, size)
        with host(binary, database, operator, port):
            eligible = {
                "selective": ("check", {"number": 701}, 200),
                "missing": ("check", {"number": 702}, 422),
                "uniquenessDenial": ("file", {"number": 701, "title": "Duplicate"}, 422),
            }
            samples = {name: [] for name in eligible}
            for trial in range(16):
                for name, (action, args, status) in eligible.items():
                    start = perf_counter_ns()
                    result = actor.event(NAME, action, args, status=status)
                    elapsed = (perf_counter_ns() - start) / 1_000_000
                    if status != 200:
                        assert result["error"]["message"] == "Event precondition failed", result
                    if trial:
                        samples[name].append(elapsed)
            actor.event(NAME, "file", {"number": 702, "title": "New unique order"})
            actor.event(NAME, "check", {"number": 702})
        print(json.dumps({"host": mode, "history": size, "mediansMs": {
            key: round(median(times), 2) for key, times in samples.items()
        }}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda path: Path(path).resolve())
    parser.add_argument("--compare", type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    source = ROOT / "runtime/core/tests/composition/fixtures/indexed-order-handlers.ts"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"),
                                     "Indexed order handlers", view_inputs=True)
    check_atomic_move(args.binary, artifact)
    for size in (100, 1000, 10000):
        if args.compare:
            measure(args.compare, artifact, size, "baseline")
        measure(args.binary, artifact, size, "indexed")
