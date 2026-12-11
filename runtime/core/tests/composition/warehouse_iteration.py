"""Check whole-relation handler iteration through the installed SQLite host."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess
import sys
import tempfile
from time import perf_counter

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary, scale):
    name = "warehouse-reset"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    artifact = subprocess.check_output([
        "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs",
        source, source.with_suffix(".lock.json"), "Warehouse reset",
    ], cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix="row-wh-", dir="/tmp") as scratch:
        root = Path(scratch)
        db, operator = root / "bins.sqlite", root / "op"
        with host(binary, db, operator, 0) as (_, port):
            loader.install(operator, "default", name, artifact)
            writer, viewer = Actor(port), Actor(port)
            for key, aisle, held in [("a", "north", 14), ("b", "south", 20), ("z", "north", -1)]:
                writer.event(name, "putBin", {"key": key, "aisle": aisle, "held": held})
            before = viewer.view(name)["bins"]
            writer.event(name, "clearHolds", {"aisle": "north"}, status=422)
            assert viewer.view(name)["bins"] == before
            writer.event(name, "putBin", {"key": "z", "aisle": "north", "held": 5})
            writer.event(name, "clearHolds", {"aisle": "north"})
            expected = [
                {"aisle": "north", "held": 0},
                {"aisle": "south", "held": 20},
                {"aisle": "north", "held": 0},
            ]
            assert viewer.view(name)["bins"] == expected

            if scale:
                writers = [Actor(port) for _ in range(8)]

                def seed(worker):
                    for index in range(worker, 1021, len(writers)):
                        writers[worker].event(name, "putBin", {
                            "key": f"batch-{index:05}", "aisle": "scale", "held": 1,
                        })

                with ThreadPoolExecutor(len(writers)) as pool:
                    list(pool.map(seed, range(len(writers))))
                start = perf_counter()
                writer.event(name, "clearHolds", {"aisle": "scale"})
                print(f"1024-row installed event {(perf_counter() - start) * 1000:.2f} ms")
                assert len(rows := viewer.view(name)["bins"]) == 1024
                assert all(row["held"] == 0 for row in rows if row["aisle"] == "scale")
                writer.event(name, "putBin", {"key": "overflow", "aisle": "scale", "held": 1})

        with host(binary, db, operator, 0) as (_, port):
            writer = Actor(port)
            if scale:
                start = perf_counter()
                refusal = writer.event(name, "clearHolds", {"aisle": "scale"}, status=422)
                print(f"1025-row cold installed refusal {(perf_counter() - start) * 1000:.2f} ms")
                assert refusal["error"]["code"] == "refused"
                rows = writer.view(name)["bins"]
                assert len(rows) == 1025
                assert sum(row["held"] for row in rows if row["aisle"] == "scale") == 1
            else:
                assert writer.view(name)["bins"] == expected
    print("Installed iteration commits selected rows together and rolls back late refusal")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--scale", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.scale)
