"""Install ordinary query inputs and compare native and Wasm route windows."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary, native, wasm):
    name = "route-board"
    source = ROOT / f"row-patterns/samples/{name}.ts"
    compiler = [
        "deno", "run", "--frozen", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts",
    ]
    artifact = subprocess.check_output([
        *compiler, "--artifact-view-inputs", source,
        source.with_suffix(".lock.json"), "Route board",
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

            assert read(ada) == read(bo) == {"departures": [], "reminders": []}
            ada.event(name, "selectRoute", {"route": "A"})
            bo.event(name, "selectRoute", {"route": "A"})
            assert read(ada) == {"departures": ["Main Street"], "reminders": ["Bring ticket"]}
            assert read(bo) == {"departures": ["Main Street"], "reminders": ["Bring book"]}
            ada.event(name, "selectRoute", {"route": "B"})
            assert read(ada) == {"departures": ["Harbor"], "reminders": ["Take umbrella"]}
            assert read(bo) == {"departures": ["Main Street"], "reminders": ["Bring book"]}

    subprocess.run([
        "node", "runtime/core/tests/composition/query-inputs.mjs", native, wasm,
    ], cwd=ROOT, check=True, input=artifact)
    print("Installed one read pattern with two providers and actor-owned route changes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("native", type=Path)
    parser.add_argument("wasm", type=Path)
    args = parser.parse_args()
    check(*(path.resolve() for path in (args.binary, args.native, args.wasm)))
