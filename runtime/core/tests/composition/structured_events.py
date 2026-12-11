"""Exercise bounded typed records and arrays through installed event admission."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "catalog-adjustments"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    artifact = subprocess.check_output([
        "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs",
        source, source.with_suffix(".lock.json"), "Catalogue adjustments",
    ], cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix="row-adjustment-", dir="/tmp") as scratch:
        root = Path(scratch)
        db, operator = root / "catalog.sqlite", root / "op"
        with host(binary, db, operator, 0) as (_, port):
            loader.install(operator, "default", name, artifact)
            writer, viewer = Actor(port), Actor(port)
            writer.event(name, "file", {"sku": "N", "units": 2, "memo": "clear"})
            writer.event(name, "file", {"sku": "P", "units": 7, "memo": "retain"})
            initial = viewer.view(name)["stock"]

            def apply(changes, status=200):
                return writer.event(name, "apply", {"batch": {"changes": changes}}, status=status)

            invalid = [
                '[{"sku":"N","delta":3}]',
                {"sku": "N", "delta": 1},
                [{"sku": "N"}],
                [{"sku": "N", "delta": "1"}],
                [{"sku": "N", "delta": 0.5}],
                [{"sku": "N", "delta": 1, "memo": None}],
                [{"sku": "N", "delta": 1, "extra": ""}],
                [{"sku": "N", "delta": 1}] * 129,
                [{"sku": "N", "delta": 3}, {"sku": "P", "delta": "1"}],
            ]
            for data in invalid:
                assert apply(data, status=422)["error"]["code"] == "invalid_args"
            apply([{"sku": "N", "delta": -5}, {"sku": "N", "delta": 3}], status=422)
            apply([{"sku": "P", "delta": 1}, {"sku": "unfiled", "delta": 2}], status=422)
            assert viewer.view(name)["stock"] == initial

            apply([
                {"sku": "N", "delta": 3},
                {"sku": "N", "delta": -5, "memo": ""},
                {"sku": "P", "delta": 0},
            ])
            apply([{"sku": "P", "delta": 1}] * 128)
            expected = [
                {"sku": "N", "units": 0, "memo": ""},
                {"sku": "P", "units": 135, "memo": "retain"},
            ]
            assert viewer.view(name)["stock"] == expected
        with host(binary, db, operator, 0) as (_, port):
            assert Actor(port).view(name)["stock"] == expected
    print("Installed record arrays preserve order, omission and empty values, and atomically refuse invalid batches")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    check(args.binary.resolve())
