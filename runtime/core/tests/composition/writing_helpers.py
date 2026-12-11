"""Exercise one checked writing helper from independently installed verbs."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def artifact(source, lock, title):
    return subprocess.check_output([
        "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs",
        source, lock, title,
    ], cwd=ROOT)


def check(binary):
    name = "inventory-helpers"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    package = artifact(source, source.with_suffix(".lock.json"), "Inventory helpers")
    with tempfile.TemporaryDirectory(prefix="row-inventory-", dir="/tmp") as scratch:
        root = Path(scratch)
        operator, db = root / "op", root / "inventory.sqlite"
        private_name = "own-inventory"
        private_source = root / f"{private_name}.ts"
        private_source.write_text(source.read_text().replace(
            ', "writer">', ', "self", "self">',
        ))
        private_lock = private_source.with_suffix(".lock.json")
        private_lock.write_bytes(subprocess.check_output([
            "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
            "base/pattern-compiler/src/cli.ts", private_source, "--create-lock", private_name,
        ], cwd=ROOT))
        private = artifact(private_source, private_lock, "Own inventory")

        with host(binary, db, operator, 0) as (_, port):
            loader.install(operator, "default", name, package)
            loader.install(operator, "default", private_name, private)
            a, b = Actor(port), Actor(port)
            a.event(name, "seed", {"key": "notebook", "units": 4})
            b.event(name, "restock", {"key": "missing", "movement": "absent", "units": 10}, status=422)
            b.event(name, "restock", {"key": "notebook", "movement": "add", "units": 10})
            a.event(name, "ship", {"key": "notebook", "movement": "refused", "units": 11}, status=422)
            a.event(name, "ship", {"key": "notebook", "movement": "send", "units": 3})
            expected = [
                {"id": "add", "before": 4, "after": 10},
                {"id": "send", "before": 10, "after": 7},
            ]
            assert b.view(name)["movements"] == expected

            a.event(private_name, "seed", {"key": a.id, "units": 5})
            for action, units in (("restock", 11), ("ship", 1)):
                b.event(private_name, action, {
                    "key": a.id, "movement": b.id, "units": units,
                }, status=422)
            assert b.view(private_name)["movements"] == []
            assert a.view(private_name)["movements"] == []
            a.event(private_name, "ship", {"key": a.id, "movement": a.id, "units": 1})
            assert a.view(private_name)["movements"] == [{"id": a.id, "before": 5, "after": 4}]

        with host(binary, db, operator, 0) as (_, port):
            writer = Actor(port)
            assert writer.view(name)["movements"] == expected
    print("Both installed verbs enforce the shared check and preserve eager arguments across writes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    check(args.binary.resolve())
