"""Compare two-key query reads with match-heavy histories under two actor sessions."""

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

NAME = "route-board-composite"


def seed(database, size, selected, other):
    with closing(sqlite3.connect(database)) as db, db:
        encoded, = db.execute(
            "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='departures'",
            (NAME,),
        ).fetchone()
        layout = json.loads(encoded)
        table = "p_" + sha256(f"{NAME}\0{layout['relation_id']}".encode()).hexdigest()
        fields = {field["storage"]: "f_" + field["id"] for field in layout["fields"]}
        query = (
            f"INSERT INTO {table}(scope,row_key,visibility,{fields['route']},{fields['service']},"
            f"{fields['caption']}) VALUES('',?,0,?,?,?)"
        )
        pairs = [("A", 90), ("Other", 1), ("B", 90), ("Other", 2)]
        history = [(f"{i:05}", *pairs[i % len(pairs)]) for i in range(size)]
        db.executemany(query, ((key, route.encode(), service, b"Unrelated stop") for key, route, service in history))
        db.executemany(
            "INSERT INTO rows VALUES(?,'','reminders',?,?)",
            ((NAME, json.dumps([selected, key], separators=(",", ":")), json.dumps({
                "line": route, "service": service, "caption": "Unrelated reminder", "issuer": selected,
            })) for key, route, service in history),
        )
        db.executemany(
            "INSERT INTO rows VALUES(?,'','reminders',?,?)",
            ((NAME, json.dumps([other, key], separators=(",", ":")), json.dumps({
                "line": "A", "service": 1, "caption": "Another member's matching reminder", "issuer": other,
            })) for key, _, _ in history),
        )


def run(binary, artifact, size):
    with tempfile.TemporaryDirectory(prefix="row-composite-", dir="/tmp") as folder:
        root = Path(folder)
        operator = root / "op"
        database = root / "routes.sqlite"
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", NAME, artifact)
            ada, bo, other = Actor(port), Actor(port), Actor(port)

            def add(route, service, caption, expected, status=200):
                ada.event(NAME, "addDeparture", dict(route=route, service=service, caption=caption,
                                                     expected=expected), status=status)
            add("A", 1, "Main", 1)
            add("A", 2, "Wrong service", 1)
            add("B", 1, "Wrong pair", 1)
            add("B", 2, "Harbor", 1)
            add("A", 1, "Rolled back", 1, 422)
            for actor, line, service, caption in [
                (ada, "A", 1, "Ada default"), (ada, "A", 2, "Ada other service"),
                (bo, "B", 2, "Bo selected"), (bo, "A", 1, "Bo default"),
            ]:
                actor.event(NAME, "addReminder", dict(line=line, service=service, caption=caption))
            bo.event(NAME, "selectRoute", {"route": "B", "service": 2})
            selected = [(ada, {"departures": ["Main"], "reminders": ["Ada default"]}),
                        (bo, {"departures": ["Harbor"], "reminders": ["Bo selected"]})]

        seed(database, size, ada.id, other.id)
        samples = []
        with host(binary, database, operator, port):
            for i in range(12):
                for actor, expected in selected:
                    start = perf_counter_ns()
                    view = actor.view(NAME)
                    elapsed = (perf_counter_ns() - start) / 1_000_000
                    assert {group: [row["caption"] for row in item["rows"]]
                            for group, item in view.items()} == expected, view
                    if i:
                        samples.append(elapsed)
            ada.event(NAME, "selectRoute", {"route": "A", "service": 0})
            assert all(not item["rows"] for item in ada.view(NAME).values())
        return round(median(samples), 3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", type=lambda path: Path(path).resolve())
    parser.add_argument("--compare", type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    source = ROOT / f"row-patterns/samples/{NAME}.ts"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Services by route")
    # A different ordering uses the ordinary evaluator even though both filters
    # resolve. Exercise that path on the same installed host and data contract.
    with tempfile.TemporaryDirectory(prefix="row-composite-order-", dir="/tmp") as folder:
        ordered = Path(folder) / "caption-order.ts"
        ordered.write_text(source.read_text().replace(
            "  compareRowKeys,", "  compareRowKeys,\n  compareText,",
        ).replace(
            ".toSorted(compareRowKeys)",
            ".toSorted((a, b) => compareText(a.caption, b.caption) || compareRowKeys(a, b))",
        ))
        ordinary = loader.compile_source(ordered, source.with_suffix(".lock.json"), "Caption order")
        run(args.host, ordinary, 100)

    for size in [100, 1000, 10000]:
        result = {"unrelatedRowsPerProvider": size, "indexedMedianMs": run(args.host, artifact, size)}
        if args.compare:
            result["baselineMedianMs"] = run(args.compare, artifact, size)
        print(json.dumps(result), flush=True)
