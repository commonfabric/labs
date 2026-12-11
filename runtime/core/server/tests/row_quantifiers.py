"""Install authored relation quantifiers and observe ordinary writer commits in Chromium."""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile

from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

SOURCE = ROOT / "base/pattern-compiler/test/fixtures/quantified-inventory.tsx"
WORKLOAD = "quantified-inventory"


def check(binary):
    artifact = subprocess.check_output([
        "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", "--artifact-view-inputs",
        SOURCE, SOURCE.with_suffix(".lock.json"), "Instrument Inventory",
    ], cwd=ROOT, text=True)
    with tempfile.TemporaryDirectory(prefix="row-quantifier-") as folder:
        directory = Path(folder)
        operator = directory / "op"
        with host(binary, directory / "rows.sqlite", operator, 0) as (_, port):
            assert loader.install(operator, "default", WORKLOAD, artifact)["installed"]
            actor = Actor(port)
            assert actor.view(WORKLOAD) == {"allReviewed": True, "someAvailable": False}
            subprocess.run(["node", "runtime/row-client/test/row-quantifiers.cjs"], cwd=ROOT,
                           input=json.dumps({"origin": f"http://127.0.0.1:{port}", "writer": actor.cookie}),
                           text=True, check=True, timeout=35)
            assert actor.view(WORKLOAD) == {"allReviewed": True, "someAvailable": False}
    print("Authored some/every matched installed SQLite commits and the rendered view")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
