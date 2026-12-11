"""Exercise fractional projections and numeric boundary values through an installed pattern."""

from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "route-planning"
    source = ROOT / "base/pattern-compiler/test/fixtures/route-planning.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Route planning")
    with TemporaryDirectory(dir="/tmp", prefix="row-route-planning-") as folder:
        database, operator = Path(folder) / "routes.sqlite", Path(folder) / "op"
        with host(binary, database, operator, 0) as (_, port):
            assert loader.install(operator, "default", name, artifact)["installed"]
            writer = Actor(port)

            def plan(key, minutes, interval, capacity, status=200):
                return writer.event(name, "plan", {
                    "key": key, "minutes": minutes, "interval": interval, "capacity": capacity,
                }, status=status)

            plan("full", 30, 0, 5)
            plan("negative", -20, 50, 7)
            plan("empty", 0, 0, 3, 422)
            plan("unrenderable", 10, 2, 0, 422)
            subprocess.run([
                "node", "runtime/row-client/test/route-planning.cjs",
                f"http://127.0.0.1:{port}/default/{name}",
            ], cwd=ROOT, check=True)
            expected = [
                {"$key": "full", "hours": 0, "bays": 5, "ratio": 1},
                {"$key": "negative", "hours": 0, "bays": 0, "ratio": 0},
                {"$key": "north", "hours": 2, "bays": 3, "ratio": 0.75},
            ]
            assert writer.view(name)["routes"] == expected
        with host(binary, database, operator, port):
            assert writer.view(name)["routes"] == expected


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
