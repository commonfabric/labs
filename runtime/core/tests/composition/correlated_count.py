"""Compile an ordinary correlated count and exercise it through the installed host."""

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
    name = "room-bookings"
    source = ROOT / f"row-patterns/samples/{name}.ts"
    artifact = subprocess.check_output([
        "deno", "run", "--frozen", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs", source,
        source.with_suffix(".lock.json"), "Room bookings",
    ], cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix="row-count-", dir="/tmp") as scratch:
        root = Path(scratch)
        operator = root / "op"
        with host(binary, root / "bookings.sqlite", operator, 0) as (_, port):
            loader.install(operator, "default", name, artifact)
            writer, viewer = Actor(port), Actor(port)
            for code, title in [("A", "Annex"), ("B", "Balcony"), ("A", "Annex overflow")]:
                writer.event(name, "addRoom", {"code": code, "name": title})
            prior = {row["room"]: row for row in viewer.view(name)["rooms"]}
            assert all(row["bookings"] == 0 for row in prior.values())
            for code, attendee in [("A", "Alex"), ("A", "Blair"), ("C", "Chris")]:
                writer.event(name, "book", {"roomCode": code, "attendee": attendee})
            assert {row["room"]: row for row in viewer.view(name)["rooms"]} == {
                **prior,
                "Annex": {**prior["Annex"], "bookings": 2},
                "Annex overflow": {**prior["Annex overflow"], "bookings": 2},
            }
    snapshot = {
        "rooms": {
            "left-a": {"code": "A", "name": "Annex"},
            "left-b": {"code": "B", "name": "Balcony"},
        },
        "reservations": {
            "right-1": {"roomCode": "A", "attendee": "Alex"},
            "right-2": {"roomCode": "A", "attendee": "Alex"},
            "right-3": {"roomCode": "absent", "attendee": "Chris"},
        },
    }
    request = {
        "op": "read", "plan": json.loads(artifact)["plan"], "snapshot": snapshot,
        "actor": {"id": "fixture-reader", "role": "reader"},
    }
    subprocess.run([
        "node", "--input-type=module", "-", native, wasm,
    ], cwd=ROOT, text=True, check=True, input=f"""
        import assert from "node:assert/strict";
        import {{ parity }} from "./runtime/core/tests/composition/parity.mjs";
        const [native, wasm] = process.argv.slice(2);
        const {{ exact, close }} = await parity(native, wasm);
        try {{
          const {{ result }} = await exact({json.dumps(request)});
          assert.equal(result.ok, true, JSON.stringify(result));
          assert.deepEqual(result.view.rooms, [
            {{ $key: "left-a", room: "Annex", bookings: 2 }},
            {{ $key: "left-b", room: "Balcony", bookings: 0 }},
          ]);
        }} finally {{
          close();
        }}
    """)
    print("Installed correlated count preserves parent identity and matches native/Wasm output")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("native", type=Path)
    parser.add_argument("wasm", type=Path)
    args = parser.parse_args()
    check(*(path.resolve() for path in (args.binary, args.native, args.wasm)))
