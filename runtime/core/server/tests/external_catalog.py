"""Load an independently compiled startup catalog, then add a pattern to an empty host."""
import argparse
import json
import os
from pathlib import Path
import selectors
import subprocess
import tempfile

from installed_pattern import ROOT, host, loader
from http_acceptance import Actor, call


def browser_check(port, mode, install=None):
    command = ["node", "runtime/row-client/test/catalog.cjs", f"http://127.0.0.1:{port}/", mode]
    with subprocess.Popen(command, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as child:
        try:
            if install:
                with selectors.DefaultSelector() as ready:
                    ready.register(child.stdout, selectors.EVENT_READ)
                    assert ready.select(timeout=15), "Browser did not reach the empty workspace"
                assert child.stdout.readline().strip() == "Ready for installation"
                install()
                child.stdin.write("installed\n")
                child.stdin.flush()
            assert child.wait(timeout=30) == 0
        finally:
            if child.poll() is None:
                child.kill()


def check(binary, browser=False):
    packaged = Path(subprocess.check_output([binary, "--catalog-path"], text=True).strip())
    programs = json.loads(packaged.read_bytes())
    source = ROOT / "row-patterns/samples/checklist.tsx"
    assert source.read_bytes() not in binary.read_bytes()
    artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Lab list"))
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="catalog-") as directory:
        root = Path(directory)
        catalog = root / "catalog.json"
        entry = {"id":"lab-list", "file":"checklist.tsx", "private":False,
                 "predict":False, "artifact":artifact}
        catalog.write_text(json.dumps([entry]))
        database = root / "rows.sqlite"
        operator = root / "operator"
        with host(binary, database, operator, 0, catalog=catalog) as (_, port):
            assert call(port,"/api/catalog")[0]["patterns"] == [{"id":"lab-list","title":"Lab list"}]
            actor = Actor(port)
            actor.event("lab-list", "add", {"title":"Externally compiled"})
            assert actor.view("lab-list")["items"][0]["title"] == "Externally compiled"
            if browser:
                browser_check(port, "seeded")
        for changed in ([{**entry,"private":True}], [{**entry,"predict":True}], []):
            catalog.write_text(json.dumps(changed))
            attempted = subprocess.run([binary,database,"0"], env={**os.environ,"CF_ROW_CATALOG":str(catalog)},
                                       capture_output=True,timeout=10)
            assert attempted.returncode != 0 and b"catalog" in attempted.stderr.lower()
        with host(binary, root/"empty.sqlite", operator, 0, catalog=catalog) as (_, port):
            assert call(port,"/api/catalog")[0]["patterns"] == []
            def install():
                assert loader.install(operator, "default", "lab-list", json.dumps(artifact))["installed"]
            if browser:
                browser_check(port, "empty", install)
            else:
                install()
            assert len(call(port,"/api/catalog")[0]["patterns"]) == 1
        assert len(programs) == 4
    print("Passed independent startup catalog, empty host hot install and persistent partition modes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary",type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.browser)
