"""Cut over a populated generic pattern to its compiled authoring template."""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader


def check(binary):
    source = ROOT / "row-patterns/samples/checklist.tsx"
    lock = source.with_suffix(".lock.json")
    compiled = loader.compile_source(source, lock, "Shared checklist")
    previous = json.loads(compiled)
    assert previous["display"].pop("template")
    previous["fieldLock"]["revision"] -= 1
    with tempfile.TemporaryDirectory(prefix="row-template-") as root, tempfile.TemporaryDirectory(
        dir="/tmp", prefix="row-op-"
    ) as operator:
        directory = Path(root)
        operator = Path(operator)
        database = directory / "fixture.sqlite"
        artifact = directory / "candidate.json"
        artifact.write_bytes(compiled)
        with host(binary, database, operator, 0) as (_, port):
            receipt = loader.install(operator, "default", "checklist", json.dumps(previous))
            actor = Actor(port)
            actor.event("checklist", "add", {"title": "Keep this item"})
            populated = actor.view("checklist")
            assert call(port, "/api/descriptor?workload=checklist")[0]["template"] is None

        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "checklist", artifact],
            text=True,
        ))
        assert report["from"] == report["to"] == receipt["digest"], report
        assert report["rewrittenRows"] == 0 and report["instances"] == 1
        with host(binary, database, operator, port) as (_, reopened):
            assert actor.view("checklist") == populated
            descriptor = call(reopened, "/api/descriptor?workload=checklist")[0]
            assert descriptor["digest"] == receipt["digest"]
            assert descriptor["template"] == json.loads(compiled)["display"]["template"]
            [item] = populated["items"]
            actor.event("checklist", "check", {"id": item["$key"], "done": True})
            assert actor.view("checklist")["items"] == [{**item, "done": True}]
    print("Checklist template cutover preserved the executable digest, row, session and next write")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
