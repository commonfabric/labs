"""Check mutable authored handler locals through install and portable parity."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary, native, wasm, browser):
    name = "delivery-estimate"
    source = ROOT / "row-patterns/samples/delivery-estimate.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Delivery estimate")
    with tempfile.TemporaryDirectory(prefix="row-delivery-estimate-", dir="/tmp") as scratch:
        folder = Path(scratch)
        compiled = folder / "artifact.json"
        compiled.write_bytes(artifact)
        for index, (before, after, diagnosis) in enumerate([
            ('let label = event.preferred.trim();', 'let label: string; label = event.preferred.trim();', 'Initialize a named scalar handler local'),
            ('label = event.fallback.trim();', 'label += event.fallback.trim();', 'Use plain scalar local assignments'),
            ('label = event.fallback.trim();',
             'label = event.fallback.trim(); estimates.putKey("bad", {label, first: 0, second: 0});',
             'Use plain scalar local assignments'),
        ]):
            malformed = folder / f"invalid-{index}.tsx"
            malformed.write_text(source.read_text().replace(before, after))
            result = subprocess.run([
                "deno", "run", "--frozen", "--allow-read", "--allow-env",
                "base/pattern-compiler/src/cli.ts", malformed,
                "--create-lock", f"sample:invalid-{index}",
            ], cwd=ROOT, text=True, capture_output=True)
            assert result.returncode and diagnosis in result.stderr, result.stderr
        operator, db = folder / "op", folder / "rows.sqlite"
        with host(binary, db, operator, 0) as (_, port):
            assert loader.install(operator, "default", name, artifact)["installed"]
            writer = Actor(port)
            writer.event(name, "estimate", {
                "preferred": " Existing dock ", "fallback": "",
                "priority": False, "minutes": 90, "interval": 60,
            })
            assert writer.view(name)["estimates"] == [
                {"$key": "current", "label": "Existing dock", "first": 175, "second": 225},
            ]
            if browser:
                subprocess.run([
                    "node", ROOT / "runtime/row-client/test/handler-locals.cjs",
                    f"http://127.0.0.1:{port}/",
                ], cwd=ROOT, check=True, timeout=60)
        subprocess.run([
            "node", ROOT / "runtime/core/tests/composition/handler_locals.mjs",
            native, wasm, compiled,
        ], cwd=ROOT, check=True)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for option in ("binary", "native", "wasm"):
        cli.add_argument(option, type=Path)
    cli.add_argument("--browser", action="store_true")
    args = cli.parse_args()
    check(args.binary.resolve(), args.native.resolve(), args.wasm.resolve(), args.browser)
