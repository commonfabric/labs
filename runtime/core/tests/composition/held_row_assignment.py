"""Check installed writes through a held row and its ordinary authority."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from time import perf_counter

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def artifact(source, lock, title):
    return subprocess.check_output([
        "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs",
        source, lock, title,
    ], cwd=ROOT)


def check(binary, scale):
    name = "parcel-queue"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    package = artifact(source, source.with_suffix(".lock.json"), "Parcel queue")
    with tempfile.TemporaryDirectory(prefix="row-parcel-", dir="/tmp") as scratch:
        root = Path(scratch)
        operator, db = root / "op", root / "queue.sqlite"
        private_name = "private-parcels"
        private_source = root / f"{private_name}.ts"
        private_source.write_text(source.read_text().replace(
            'LocalRelation<Parcel, "writer">', 'LocalRelation<Parcel, "self", "self">',
        ))
        private_lock = private_source.with_suffix(".lock.json")
        private_lock.write_bytes(subprocess.check_output([
            "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
            "base/pattern-compiler/src/cli.ts", private_source, "--create-lock", private_name,
        ], cwd=ROOT))
        private = artifact(private_source, private_lock, "Private parcels")

        with host(binary, db, operator, 0) as (_, port):
            loader.install(operator, "default", name, package)
            loader.install(operator, "default", private_name, private)
            writer, viewer = Actor(port), Actor(port)
            blank = writer.event(name, "file", {"key": "p1", "destination": " "}, status=422)
            assert blank["error"] == {"code": "refused", "message": "Enter a destination"}
            canceled = writer.event(name, "file", {"key": "p1", "destination": "cancel"}, status=422)
            assert canceled["error"] == {"code": "refused", "message": "Event precondition failed"}
            assert writer.view(name)["parcels"] == []
            writer.event(name, "file", {"key": "p1", "destination": "Oakland"})
            viewer.event(name, "retry", {"key": "missing", "additional": 7})
            writer.event(name, "retry", {"key": "p1", "additional": 2})
            viewer.event(name, "reroute", {"key": "p1", "destination": "Berkeley"})
            assert writer.view(name)["parcels"] == [{
                "key": "p1", "destination": "Berkeley", "attempts": 3,
            }]

            writer.event(private_name, "file", {"key": writer.id, "destination": "Oakland"})
            viewer.event(private_name, "retry", {"key": writer.id, "additional": 20})
            assert viewer.view(private_name)["parcels"] == []
            assert writer.view(private_name)["parcels"] == [{
                "key": writer.id, "destination": "Oakland", "attempts": 0,
            }]
            writer.event(private_name, "retry", {"key": writer.id, "additional": 1})
            assert writer.view(private_name)["parcels"][0]["attempts"] == 1

        if scale:
            previous = 1
            for count in (16, 10_000):
                with host(binary, db, operator, 0) as (_, port):
                    writers = [Actor(port) for _ in range(8)]

                    def fill(worker):
                        for index in range(previous - 1 + worker, count - 1, len(writers)):
                            writers[worker].event(name, "file", {
                                "key": f"scale-{index:05}", "destination": "Seattle",
                            })

                    with ThreadPoolExecutor(len(writers)) as pool:
                        list(pool.map(fill, range(len(writers))))
                with host(binary, db, operator, 0) as (_, port):
                    actor = Actor(port)
                    start = perf_counter()
                    actor.event(name, "retry", {"key": "p1", "additional": 1})
                    print(f"{count} rows: cold indexed update {(perf_counter() - start) * 1000:.2f} ms")
                with sqlite3.connect(db) as connection:
                    descriptor = json.loads(connection.execute(
                        "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation=?",
                        (name, "parcels"),
                    ).fetchone()[0])
                    physical = "p_" + sha256(f"{name}\0{descriptor['relation_id']}".encode()).hexdigest()
                    details = connection.execute(
                        f'EXPLAIN QUERY PLAN SELECT * FROM "{physical}" WHERE scope=? AND row_key=?',
                        ("", "p1"),
                    ).fetchall()
                    assert len(details) == 1 and "USING PRIMARY KEY" in details[0][3], details
                    assert connection.execute(
                        """SELECT COUNT(*) FROM row_values WHERE workload=? AND relation=? AND scope=?
                           AND row_key LIKE 'scale-%' AND json_extract(body,'$.attempts')=0""",
                        (name, "parcels", ""),
                    ).fetchone()[0] == count - 1
                previous = count
    print("Installed guarded assignments preserve retained fields and skip absent or invisible keys")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--scale", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.scale)
