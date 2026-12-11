"""Run an authored record-array transform at its bound and through a real input control."""

from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "dispatch-transforms"
    source = ROOT / "base/pattern-compiler/test/fixtures/dispatch-transforms.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Dispatch planner")
    with TemporaryDirectory(dir="/tmp", prefix="row-transform-") as folder:
        root = Path(folder)
        database, operator = root / "data.sqlite", root / "op"
        with host(binary, database, operator, 0) as (_, port):
            assert loader.install(operator, "default", name, artifact)["installed"]
            writer = Actor(port)
            load = {"code": " A ", "units": 5}

            def dispatch(key, loads, status=200):
                return writer.event(name, "dispatch", {"id": key, "loads": loads, "reserve": 2}, status=status)

            for key, loads in [
                ("malformed", [{"code": "A", "units": "5"}]), ("oversized", [load] * 129),
                ("empty", []), ("unavailable", [{"code": "A", "units": 1}]),
            ]:
                dispatch(key, loads, 422)
            assert writer.view(name)["decisions"] == []
            _, cookie = call(port, "/api/session?role=reader")
            call(port, "/api/event", cookie.split(";")[0], {
                "workload": name, "action": "dispatch", "id": str(uuid4()),
                "args": {"id": "reader", "loads": [load], "reserve": 2},
            }, status=403)
            assert dispatch("max", [load] * 128)["ok"]
            subprocess.run([
                "node", "runtime/row-client/test/dispatch-transforms.cjs",
                f"http://127.0.0.1:{port}/default/{name}",
            ], cwd=ROOT, check=True)
            expected = [
                {"$key": "browser", "first": "North", "count": 2, "next": 3},
                {"$key": "max", "first": "A", "count": 128, "next": 3},
            ]
            assert writer.view(name)["decisions"] == expected
        with host(binary, database, operator, port):
            assert writer.view(name)["decisions"] == expected


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
