"""Serve an installed issuer-scoped nearest query and reopen its derived index."""

import argparse
import json
import math
from pathlib import Path
import sqlite3
import sys
import tempfile

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, restore


def check(binary):
    fixture = ROOT / "base/pattern-compiler/test/fixtures/nearest.ts"
    artifact = loader.compile_source(
        fixture, fixture.with_suffix(".lock.json"), "Private Points", view_inputs=True
    )
    plan = json.loads(artifact)["plan"]
    definition = plan["view"]["hits"]
    assert plan["viewInputs"] == {
        "relations": {"points": "issuer"}, "timeBucket": False,
        "request": False, "viewer": True,
    }
    assert definition == {
        "$": "nearest", "table": "points", "columns": ["x", "y"],
        "target": [0, 0], "metric": "euclidean", "limit": 2,
    }
    with tempfile.TemporaryDirectory(prefix="row-nearest-") as scratch, \
            tempfile.TemporaryDirectory(dir="/tmp", prefix="row-op-") as socket:
        database = Path(scratch) / "rows.sqlite"
        operator = Path(socket)
        with host(binary, database, operator, 0) as (_, port):
            changed = json.loads(artifact)
            changed["plan"]["viewInputs"]["relations"]["points"] = "public"
            try:
                loader.install(operator, "default", "forged-points", json.dumps(changed))
            except ValueError as error:
                assert "failed verification" in str(error)
            else:
                raise AssertionError("A forged public class was accepted")
            loader.install(operator, "default", "points", artifact)
            alice, bob = Actor(port), Actor(port)
            call(port, "/api/view?workload=points", status=401)
            rows = {"a": (0, 4), "b": (3, 4), "c": (8, 0)}

            def expect():
                hits = alice.view("points")["hits"]
                expected = sorted(rows, key=lambda key: (math.hypot(*rows[key]), key))[:2]
                assert [hit["row"]["id"] for hit in hits] == expected, hits
                assert [hit["distance"] for hit in hits] == [
                    math.hypot(*rows[key]) for key in expected
                ]
                assert all(hit["row"]["issuer"] == alice.id for hit in hits)

            assert alice.view("points")["hits"] == []
            for key, (x, y) in rows.items():
                alice.event("points", "write", {"id": key, "x": x, "y": y})
            expect()
            assert bob.view("points")["hits"] == []
            previous = call(port, "/api/view?workload=points", alice.cookie)[0]
            bob.event("points", "write", {"id": "hidden", "x": 0, "y": 0})
            assert call(port, "/api/view?workload=points", alice.cookie)[0] == previous
            # A hidden nearest candidate cannot occupy a position in Alice's limit.
            expect()
            assert [hit["row"]["id"] for hit in bob.view("points")["hits"]] == ["hidden"]
            rows["c"] = (0, 3)
            alice.event("points", "write", {"id": "c", "x": 0, "y": 3})
            expect()
            del rows["c"]
            alice.event("points", "remove", {"id": "c"})
            expect()
            # Signed-in clients still cannot mutate another actor's partition.
            bob.event("points", "remove", {"id": "a"})
            expect()
            observer, cookie = call(port, "/api/session?role=reader")
            assert observer["actor"]["role"] == "reader"
            assert call(port, "/api/view?workload=points", cookie.split(";")[0])[0]["view"]["hits"] == []
            before = alice.view("points")
            snapshot = Path(scratch) / "snapshot.sqlite"
            backup(database, snapshot, binary=binary)
        with host(binary, database, operator, port):
            assert alice.view("points") == before
            expect()
            alice.event("points", "remove", {"id": "a"})
            assert alice.view("points") != before
        restore(snapshot, database, binary=binary)
        with host(binary, database, operator, port):
            assert alice.view("points") == before
        # Remove the fixture credential while stopped, then retry with the same cookie.
        with sqlite3.connect(database) as db:
            assert db.execute("DELETE FROM sessions WHERE actor=?", (alice.id,)).rowcount == 1
        with host(binary, database, operator, port):
            call(port, "/api/view?workload=points", alice.cookie, status=401)
            assert [hit["row"]["id"] for hit in bob.view("points")["hits"]] == ["hidden"]
    print("Passed authored nearest, pre-ranking issuer isolation, replacement, deletion, restore and credential removal")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
