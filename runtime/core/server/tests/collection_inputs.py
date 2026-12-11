"""Verify unrelated authored collection inputs and an indexed thread read."""

import argparse
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from urllib.parse import urlencode

from http_acceptance import Actor, call
from installed_pattern import SERVER, host, loader

SOURCE = Path(__file__).parent / "fixtures/garden-log.ts"
WORKLOAD = "garden-log"
NEIGHBOR = "other-garden"


def check(binary):
    lock = SOURCE.with_suffix(".lock.json")
    artifact = json.loads(loader.compile_source(SOURCE, lock, "Garden Log"))
    assert "observations" in artifact["collections"]
    declared = {"flags": {"mode": "reference", "field": "observationId", "typed": True}}
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-collection-") as folder:
        folder = Path(folder)
        db, operator = folder / "garden.sqlite", folder / "op"
        with host(binary, db, operator, 0) as (_, port):
            for index, companion in enumerate((None, {"flags": {"mode": "viewerKey"}},
                                                {"flags": {"mode": "reference", "field": "needsWater"}})):
                wrong = deepcopy(artifact)
                if companion is not None:
                    wrong["collectionInputs"] = companion
                try:
                    loader.install(operator, "default", f"wrong-{index}", json.dumps(wrong))
                    raise AssertionError("An incomplete or mismatched read was installed")
                except ValueError as failure:
                    assert "Collection inputs" in str(failure)
            descriptor = folder / "inputs.json"
            descriptor.write_text(json.dumps(declared))
            installed = json.loads(subprocess.check_output([
                sys.executable, "-B", SERVER / "install-pattern.py", "--operator-dir", operator,
                "--id", WORKLOAD, "--title", "Garden Log", "--collection-inputs", descriptor,
                SOURCE.resolve(), lock.resolve(),
            ], text=True))
            assert installed["installed"]
            loader.install(operator, "default", NEIGHBOR, json.dumps({**artifact, "collectionInputs": declared}))
            writer = Actor(port)
            _, reader = call(port, "/api/session?role=reader")
            reader = reader.split(";")[0]
            for name, note in [(WORKLOAD, "Tomatoes"), (WORKLOAD, "Herbs"), (NEIGHBOR, "Other beds")]:
                writer.event(name, "log", {"note": note})
            root, unrelated = [r["$key"] for r in writer.view(WORKLOAD)["observations"]]
            for number in range(51):
                writer.event(WORKLOAD, "followUp", {"parent": root, "note": f"Observation {number}"})
            records = writer.view(WORKLOAD)["observations"]
            first = records[2]["$key"]
            farther = records[-1]["$key"]
            for observation in (root, first, farther, unrelated):
                writer.event(WORKLOAD, "mark", {"observationId": observation, "needsWater": True})
            route = "/api/collection-thread?" + urlencode(
                {"workload": WORKLOAD, "relation": "observations", "root": root}
            )
            expected = call(port, route, reader)[0]["view"]
            assert len(expected["observations"]) == 51
            assert {f["observationId"] for f in expected["flags"]} == {root, first}
            assert {f["observationId"] for f in writer.view(WORKLOAD)["flags"]} == {
                root, first, farther, unrelated,
            }
            call(port, route.replace(WORKLOAD, NEIGHBOR), reader, status=404)

            relation = next(spec for spec in artifact["fieldLock"]["relations"] if spec["name"] == "flags")
            link = next(spec["id"] for spec in relation["fields"] if spec["storage"] == "observationId")
            table = "p_" + hashlib.sha256(f"{WORKLOAD}\0{relation['id']}".encode()).hexdigest()
            index = "q_" + hashlib.sha256(f"{WORKLOAD}\0flags\0observationId".encode()).hexdigest() + "_p"
            with sqlite3.connect(db) as conn:
                query = conn.execute(
                    f"EXPLAIN QUERY PLAN SELECT row_key FROM {table} WHERE visibility=0 AND scope=? AND f_{link}=?",
                    ("", root.encode()),
                ).fetchall()
                assert any(index in step[-1] for step in query), query
                assert conn.execute(f"SELECT count(*) FROM {table}").fetchone() == (4,)
                assert conn.execute("SELECT count(*) FROM rows WHERE workload=? AND relation='flags'", (WORKLOAD,)).fetchone() == (0,)
        with host(binary, db, operator, port):
            assert call(port, route, reader)[0]["view"] == expected
    print("Independent installed thread seeks checked typed companions and maintains the room and detail views")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
