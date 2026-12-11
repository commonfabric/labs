"""Compile and install grouped summaries, then compare native and Wasm execution."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary, native, wasm):
    name = "room-utilization"
    source = ROOT / f"row-patterns/samples/{name}.tsx"
    with tempfile.TemporaryDirectory(prefix="row-summary-", dir="/tmp") as scratch:
        root = Path(scratch)
        artifact = root / "checked.json"
        artifact.write_bytes(subprocess.check_output([
            "deno", "run", "--frozen", "--allow-read", "--allow-env",
            "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs", source,
            source.with_suffix(".lock.json"), "Room utilization",
        ], cwd=ROOT))
        with host(binary, root / "summary.sqlite", root / "operator", 0) as (_, port):
            loader.install(root / "operator", "default", name, artifact.read_bytes())
            writer, reader = Actor(port), Actor(port)
            writer.event(name, "addRoom", {"code": "A", "name": "Annex"})
            writer.event(name, "addRoom", {"code": "B", "name": "Balcony"})
            before = {row["room"]: row for row in reader.view(name)["utilization"]}
            assert len(before) == 2
            assert all(
                (row["bookings"], row["occupied"], row["smallest"], row["largest"]) ==
                (0, 0, None, None) for row in before.values()
            )
            for seats in (3, 5):
                writer.event(name, "reserve", {"roomCode": "A", "seats": seats})
            after = {row["room"]: row for row in reader.view(name)["utilization"]}
            assert after == {
                "Annex": {**before["Annex"], "bookings": 2, "occupied": 8,
                          "smallest": 3, "largest": 5},
                "Balcony": before["Balcony"],
            }
        subprocess.run(
            ["node", ROOT / "runtime/core/tests/composition/grouped_summary.mjs",
             native, wasm, artifact], cwd=ROOT, check=True,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("native", type=Path)
    parser.add_argument("wasm", type=Path)
    args = parser.parse_args()
    check(*(path.resolve() for path in (args.binary, args.native, args.wasm)))
