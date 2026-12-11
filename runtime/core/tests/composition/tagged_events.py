"""Exercise closed authored event variants through the installed event API."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "catalog-commands"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    artifact = subprocess.check_output([
        "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs",
        source, source.with_suffix(".lock.json"), "Catalogue commands",
    ], cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix="row-commands-", dir="/tmp") as scratch:
        root = Path(scratch)
        db, operator = root / "commands.sqlite", root / "op"
        final_row = {"sku": "N", "units": 8, "memo": "new"}
        with host(binary, db, operator, 0) as (_, port):
            loader.install(operator, "default", name, artifact)
            writer, viewer = Actor(port), Actor(port)
            writer.event(name, "file", {"sku": "N", "units": 2, "memo": "keep"})

            def apply(change, status=200):
                return writer.event(name, "apply", {"change": change}, status=status)

            apply({"kind": "recount", "sku": "N", "units": 8})
            assert viewer.view(name)["stock"] == [{"sku": "N", "units": 8, "memo": "keep"}]
            apply({"kind": "label", "sku": "N", "memo": "new"})
            for malformed in [
                {"kind": "missing", "sku": "N", "memo": "wrong"},
                {"sku": "N", "memo": "wrong"},
                {"kind": "label", "sku": "N", "memo": "wrong", "units": 3},
                {"kind": "label", "sku": "N", "units": 3},
                {"kind": "recount", "sku": "N", "units": "3"},
            ]:
                assert apply(malformed, status=422)["error"]["code"] == "invalid_args"
            apply({"kind": "recount", "sku": "N", "units": -1}, status=422)
            assert viewer.view(name)["stock"] == [final_row]
        with host(binary, db, operator, 0) as (_, port):
            assert Actor(port).view(name)["stock"] == [final_row]
    print("Installed Catalogue Commands admitted exact variants and reopened both writes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    check(args.binary.resolve())
