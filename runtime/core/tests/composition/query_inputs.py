"""Install ordinary query inputs and compare native and Wasm route windows."""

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


def check(binary, native, wasm, compare, captured=False):
    name = "route-board-captured" if captured else "route-board"
    source = ROOT / f"row-patterns/samples/{name}.ts"
    lock = ROOT / "row-patterns/samples/route-board.lock.json"
    compiler = [
        "deno", "run", "--frozen", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts",
    ]
    artifact = subprocess.check_output([
        *compiler, "--artifact" if captured else "--artifact-view-inputs",
        source, lock, "Route board",
    ], cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix="row-query-inputs-", dir="/tmp") as scratch:
        root = Path(scratch)
        unbounded = root / "unbounded.ts"
        unbounded.write_text(source.read_text().replace(".slice(0, 20)", ""))
        refused = subprocess.run(
            [*compiler, unbounded], cwd=ROOT, text=True,
            check=False, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        assert refused.returncode != 0
        assert "Project the query in an explicit sorted window" in refused.stderr, refused.stderr

        if captured:
            mutable = root / "mutable.ts"
            mutable.write_text(source.read_text().replace("const defaultRoute", "let defaultRoute"))
            refused = subprocess.run(
                [*compiler, mutable], cwd=ROOT, text=True,
                check=False, capture_output=True,
            )
            assert refused.returncode != 0 and "Use immutable local bindings" in refused.stderr

        operator = root / "operator"
        database = root / "routes.sqlite"
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", name, artifact)
            ada, bo = Actor(port), Actor(port)

            def read(actor):
                return {key: [row["caption"] for row in group["rows"]]
                        for key, group in actor.view(name).items()}

            for route, caption in [("A", "Main Street"), ("B", "Harbor")]:
                ada.event(name, "addDeparture", {"route": route, "caption": caption})
            ada.event(name, "addReminder", {"line": "A", "caption": "Bring ticket"})
            ada.event(name, "addReminder", {"line": "B", "caption": "Take umbrella"})
            bo.event(name, "addReminder", {"line": "A", "caption": "Bring book"})

            if captured:
                assert read(ada) == {"departures": ["Main Street"], "reminders": ["Bring ticket"]}
                assert read(bo) == {"departures": ["Main Street"], "reminders": ["Bring book"]}
            else:
                assert read(ada) == read(bo) == {"departures": [], "reminders": []}
            ada.event(name, "selectRoute", {"route": "A"})
            bo.event(name, "selectRoute", {"route": "A"})
            assert read(ada) == {"departures": ["Main Street"], "reminders": ["Bring ticket"]}
            assert read(bo) == {"departures": ["Main Street"], "reminders": ["Bring book"]}
            ada.event(name, "selectRoute", {"route": "B"})
            assert read(ada) == {"departures": ["Harbor"], "reminders": ["Take umbrella"]}
            assert read(bo) == {"departures": ["Main Street"], "reminders": ["Bring book"]}
            if captured:
                bo.event(name, "selectRoute", {"route": ""})
                assert read(bo) == {"departures": [], "reminders": []}

    subprocess.run([
        "node", "runtime/core/tests/composition/query-inputs.mjs", native, wasm,
        *(["captured"] if captured else []),
    ], cwd=ROOT, check=True, input=artifact)
    print(f"{name}: installed two providers with actor-owned route changes")
    if compare:
        for size in (100, 1000, 10000):
            for kind, server in (("baseline", compare), ("indexed", binary)):
                measure(server, artifact, name, size, kind, captured)


def populate(database, workload, size, other):
    """Seed scale history in the layout chosen by the ordinary installer."""
    layouts = {}
    with closing(sqlite3.connect(database)) as db, db:
        for relation, selector in (("departures", "route"), ("reminders", "line")):
            encoded = db.execute(
                "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation=?",
                (workload, relation),
            ).fetchone()
            if relation == "departures":
                data = ((f"history-{i:06}", {"route": "Other route", "caption": "Old departure"})
                        for i in range(size))
            else:
                # Same-route history from another issuer must remain selective.
                data = ((json.dumps([other, f"history-{i:06}"], separators=(",", ":")),
                         {"line": "A", "caption": "Other person's reminder", "issuer": other})
                        for i in range(size))
            if encoded is None:
                layouts[relation] = "json"
                db.executemany("INSERT INTO rows VALUES(?,'',?,?,?)",
                               ((workload, relation, key, json.dumps(row)) for key, row in data))
                continue
            layouts[relation] = "primitive"
            layout = json.loads(encoded[0])
            table = "p_" + sha256(f"{workload}\0{layout['relation_id']}".encode()).hexdigest()
            fields = {field["storage"]: "f_" + field["id"] for field in layout["fields"]}
            columns = [selector, "caption"]
            if relation == "reminders":
                columns.append("issuer")
            statement = (
                f"INSERT INTO {table}(scope,row_key,visibility,{','.join(fields[name] for name in columns)}) "
                f"VALUES('',?,0,{','.join('?' for _ in columns)})"
            )
            db.executemany(statement, ((key, *(row[name].encode() for name in columns))
                                       for key, row in data))
    return layouts


def measure(binary, artifact, name, size, kind, captured):
    with tempfile.TemporaryDirectory(prefix="row-query-scale-", dir="/tmp") as scratch:
        root = Path(scratch)
        database = root / "routes.sqlite"
        operator = root / "operator"
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", name, artifact)
            selected, empty, other = Actor(port), Actor(port), Actor(port)
            if not captured:
                selected.event(name, "selectRoute", {"route": "A"})
            empty.event(name, "selectRoute", {"route": "Empty"})
            for index in range(2):
                selected.event(name, "addDeparture", {"route": "A", "caption": f"Stop {index}"})
                selected.event(name, "addReminder", {"line": "A", "caption": f"Reminder {index}"})
            expected = [(selected, selected.view(name)), (empty, empty.view(name))]
        layouts = populate(database, name, size, other.id)
        with host(binary, database, operator, port) as (_, reopened):
            assert port == reopened
            samples = {"selective": [], "empty": []}
            for index in range(26):
                for (actor, wanted), times in zip(expected, samples.values(), strict=True):
                    start = perf_counter_ns()
                    actual = actor.view(name)
                    elapsed = (perf_counter_ns() - start) / 1_000_000
                    assert actual == wanted, actual
                    if index:
                        times.append(elapsed)
        print(json.dumps({
            "host": kind,
            "pattern": name,
            "unrelatedRowsPerProvider": size,
            "layouts": layouts,
            "httpMedianMs": {case: round(median(times), 2) for case, times in samples.items()},
        }), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("native", type=Path)
    parser.add_argument("wasm", type=Path)
    parser.add_argument("--compare", type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    paths = [path.resolve() for path in (args.binary, args.native, args.wasm)]
    check(*paths, None)
    check(*paths, args.compare, captured=True)
