"""Exercise named Fabric paths in single-store and configured-space Chromium sessions."""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile
from uuid import uuid4

from http_acceptance import call
from installed_pattern import ROOT, host, loader


def seed(port, api, space):
    _, token = call(port, api + "/session")
    cookie = token.split(";")[0]
    for index in range(1, 3):
        call(port, api + "/event", cookie, {
            "id": str(uuid4()), "workload": "topics", "action": "file",
            "args": {"title": f"{space} path topic {index}", "body": f"Body in {space}"},
        })



def tabbed_checklist(directory):
    source = ROOT / "row-patterns/samples/checklist.tsx"
    tabbed = directory / "tabbed-checklist.tsx"
    text = source.read_text().replace(
        '<section aria-label="Shared checklist">',
        """<div>
          <div aria-label="Checklist sections">
            <a data-shell-tab="items">Items</a>
            <a data-shell-tab="summary">Summary</a>
          </div>
          <section data-shell-panel="items" aria-label="Shared checklist">""",
    ).replace(
        "</section>",
        """</section>
          {view.items.length && (
            <section data-shell-panel="summary" aria-label="Summary">
              <h2>Checklist summary</h2>
              <p>This checklist has items.</p>
            </section>
          )}
        </div>""",
    )
    tabbed.write_text(text)
    return loader.compile_source(tabbed, source.with_suffix(".lock.json"), "Routed checklist")

def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-path-") as folder, \
         tempfile.TemporaryDirectory(prefix="row-path-op-", dir="/tmp") as operator:
        directory = Path(folder)
        single_operator = Path(operator) / "single"
        named_operator = Path(operator) / "named"
        single_operator.mkdir(mode=0o700)
        named_operator.mkdir(mode=0o700)
        artifact = tabbed_checklist(directory)
        with host(binary, directory / "single.sqlite", single_operator, 0) as (_, port):
            loader.install(single_operator, "default", "route-checklist", artifact)
            seed(port, "/api", "default")
            subprocess.run([
                "node", "runtime/row-client/test/path-navigation.cjs",
                f"http://127.0.0.1:{port}", "single",
            ], cwd=ROOT, check=True)
        catalog_path = subprocess.check_output([binary, "--catalog-path"], text=True).strip()
        lunch = next(entry for entry in json.loads(Path(catalog_path).read_bytes()) if entry["id"] == "lunch_poll")
        routes = directory / "launch.json"
        routes.write_text(json.dumps([{
            "id": "route-checklist", "description": 'Open "tasks" & <notes>.',
            "private": False, "predict": False, "file": "tabbed-checklist.tsx",
            "artifact": json.loads(artifact),
        }, lunch]))
        with host(binary, directory / "launch.sqlite", single_operator, 0, catalog=routes) as (_, port):
            subprocess.run([
                "node", "runtime/row-client/test/path-navigation.cjs",
                f"http://127.0.0.1:{port}", "launch",
            ], cwd=ROOT, check=True)
        spaces = directory / "spaces"
        spaces.mkdir()
        (spaces / "spaces.json").write_text(json.dumps({
            "spaces": ["red", "blue"], "idle_seconds": 30,
        }))
        with host(binary, spaces, named_operator, 0) as (_, port):
            loader.install(named_operator, "red", "route-checklist", artifact)
            seed(port, "/spaces/red/api", "red")
            seed(port, "/spaces/blue/api", "blue")
            subprocess.run([
                "node", "runtime/row-client/test/path-navigation.cjs",
                f"http://127.0.0.1:{port}", "named",
            ], cwd=ROOT, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
