"""Exercise and measure a normal installed first-visible row projection."""

import argparse
from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
from statistics import median
import sys
import tempfile
from time import perf_counter_ns

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

NAME = "route-headline"


def populate(database, history, owner, other):
    with closing(sqlite3.connect(database)) as db, db:
        encoded, = db.execute(
            "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='departures'",
            (NAME,),
        ).fetchone()
        layout = json.loads(encoded)
        table = "p_" + sha256(f"{NAME}\0{layout['relation_id']}".encode()).hexdigest()
        fields = {field["storage"]: "f_" + field["id"] for field in layout["fields"]}
        db.executemany(
            f"INSERT INTO {table}(scope,row_key,visibility,{fields['route']},{fields['caption']}) VALUES('',?,0,?,?)",
            ((f"history-{i:05}", b"Not selected", b"Historical departure") for i in range(history)),
        )
        db.executemany(
            "INSERT INTO rows VALUES(?,'','reminders',?,?)",
            ((NAME, json.dumps([actor, f"old-{i:05}"], separators=(",", ":")), json.dumps({
                "route": route, "caption": title, "issuer": actor,
            })) for i in range(history)
             for actor, route, title in [(owner, "Not selected", "Older note"),
                                          (other, "A", "Another member's matching note")]),
        )


def measure(binary, artifact, size):
    with tempfile.TemporaryDirectory(prefix="row-view-find-", dir="/tmp") as folder:
        root = Path(folder)
        db, op = root / "view.sqlite", root / "op"
        with host(binary, db, op, 0) as (_, port):
            loader.install(op, "default", NAME, artifact)
            ada, bea, other = Actor(port), Actor(port), Actor(port)
            missing = {"departure": "No departure", "reminder": "No reminder"}
            assert ada.view(NAME) == bea.view(NAME) == missing
            ada.event(NAME, "recordDeparture", {"key": "z", "route": "A", "caption": "Later"})
            ada.event(NAME, "chooseRoute", {"route": "A"})
            assert ada.view(NAME)["departure"] == "Later"
            bea.event(NAME, "recordDeparture", {"key": "a", "route": "A", "caption": "Earlier"})
            bea.event(NAME, "recordDeparture", {"key": "b", "route": "B", "caption": "Harbor"})
            bea.event(NAME, "chooseRoute", {"route": "B"})
            for actor, key, route, caption in [
                (ada, "z", "A", "Later private"), (ada, "a", "A", "Earlier private"),
                (bea, "a", "B", "Bring a book"),
            ]:
                actor.event(NAME, "recordReminder", dict(key=key, route=route, caption=caption))
        populate(db, size, ada.id, other.id)
        expected = [
            (ada, {"departure": "Earlier", "reminder": "Earlier private"}),
            (bea, {"departure": "Harbor", "reminder": "Bring a book"}),
        ]
        times = []
        with host(binary, db, op, port):
            for repeat in range(12):
                for actor, value in expected:
                    started = perf_counter_ns()
                    actual = actor.view(NAME)
                    elapsed = (perf_counter_ns() - started) / 1_000_000
                    assert actual == value, actual
                    if repeat:
                        times.append(elapsed)
            ada.event(NAME, "chooseRoute", {"route": "Empty"})
            assert ada.view(NAME) == missing
            assert bea.view(NAME) == expected[1][1]
        return round(median(times), 3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", type=lambda path: Path(path).resolve())
    parser.add_argument("--compare", type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    source = ROOT / f"row-patterns/samples/{NAME}.ts"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Route headline")
    for size in [100, 1000, 10000]:
        result = {"history": size, "indexedMedianMs": measure(args.host, artifact, size)}
        if args.compare:
            result["baselineMedianMs"] = measure(args.compare, artifact, size)
        print(json.dumps(result), flush=True)
