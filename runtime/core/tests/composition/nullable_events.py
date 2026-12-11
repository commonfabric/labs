"""Exercise authored null and omission through the installed event API."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "catalog-notes"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    artifact = subprocess.check_output([
        "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs",
        source, source.with_suffix(".lock.json"), "Catalogue notes",
    ], cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix="row-notes-", dir="/tmp") as scratch:
        root = Path(scratch)
        db, operator = root / "notes.sqlite", root / "op"
        with host(binary, db, operator, 0) as (_, port):
            loader.install(operator, "default", name, artifact)
            writer, viewer = Actor(port), Actor(port)
            writer.event(name, "file", {"sku": "N", "memo": "retain", "limit": 5, "checked": True})

            def annotate(notes, status=200):
                return writer.event(name, "annotate", {"batch": {"notes": notes}}, status=status)

            def assert_note(memo, limit, checked):
                assert viewer.view(name)["stock"] == [{
                    "sku": "N", "memo": memo, "limit": limit, "checked": checked,
                }]

            annotate([{"sku": "N"}])
            assert_note("retain", 5, True)
            annotate([{"sku": "N", "memo": None, "limit": None, "checked": None}])
            assert_note("Auto", 5, False)
            annotate([{"sku": "N", "memo": "", "limit": 0, "checked": False}])
            assert_note("", 0, False)

            malformed = annotate([{"sku": "N", "memo": "changed"}, {"sku": "N", "checked": 0}], status=422)
            assert malformed["error"]["code"] == "invalid_args"
            annotate([{"sku": "N", "memo": "changed"}, {"sku": "missing", "memo": None}], status=422)
            assert_note("", 0, False)
        with host(binary, db, operator, 0) as (_, port):
            assert Actor(port).view(name)["stock"] == [{
                "sku": "N", "memo": "", "limit": 0, "checked": False,
            }]
    print("Installed nullable fields distinguish omission, explicit null, empty, zero and false")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    check(args.binary.resolve())
