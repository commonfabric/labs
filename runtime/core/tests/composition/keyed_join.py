"""Compile and install a public keyed join, then compare native and Wasm."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary, native, wasm):
    source = ROOT / "row-patterns/samples/room-assignments.tsx"
    lock = source.with_suffix(".lock.json")
    name = "room-assignments"
    with tempfile.TemporaryDirectory(prefix="row-join-", dir="/tmp") as scratch:
        root = Path(scratch)
        artifact = root / "checked.json"
        artifact.write_bytes(subprocess.check_output([
            "deno", "run", "--frozen", "--allow-read", "--allow-env",
            "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs", source, lock, "Room assignments",
        ], cwd=ROOT))
        with host(binary, root / "joined.sqlite", root / "operator", 0) as (_, port):
            loader.install(root / "operator", "default", name, artifact.read_bytes())
            writer, peer = Actor(port), Actor(port)
            writer.event(name, "reserve", {"roomCode": "A", "attendee": "Blair"})
            assert peer.view(name)["assignments"] == []
            writer.event(name, "addRoom", {"code": "A", "name": "Annex"})
            [first] = peer.view(name)["assignments"]
            assert (first["room"], first["attendee"]) == ("Annex", "Blair")
            writer.event(name, "reserve", {"roomCode": "A", "attendee": "Blair"})
            joined = peer.view(name)["assignments"]
            assert len(joined) == 2 and len({pair["$key"] for pair in joined}) == 2
            assert first in joined and writer.view(name)["assignments"] == joined
        subprocess.run(
            ["node", ROOT / "runtime/core/tests/composition/keyed_join.mjs", native, wasm, artifact],
            cwd=ROOT, check=True,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("native", type=Path)
    parser.add_argument("wasm", type=Path)
    args = parser.parse_args()
    check(*(path.resolve() for path in (args.binary, args.native, args.wasm)))
