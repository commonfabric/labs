"""Verify explicit public checkpoint/fork/compare with a second installed pattern."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import sqlite3
from tempfile import TemporaryDirectory
from unittest.mock import patch
from uuid import uuid4

from checklist_lifecycle import image, run
from http_acceptance import Actor, call, running_server
from installed_pattern import ROOT, host, loader

WORKLOAD = "tool-library"


def compile_sample(source, title):
    return loader.compile_source(source, source.with_suffix(".lock.json"), title)



def check_legacy_checkpoint(binary, main, checkpoints, root):
    point = Path(run(binary, "--checkpoint-workload", main, "checklist", checkpoints))
    recorded = json.loads(point.read_bytes())
    recorded.pop("workload")
    recorded.update(format=1, rows=recorded["rows"]["items"])
    recorded["artifact"]["display"] = {"title": "Checklist rehearsal"}
    encoded = json.dumps(recorded, separators=(",", ":")).encode()
    legacy = checkpoints / (sha256(encoded).hexdigest() + ".json")
    legacy.write_bytes(encoded)
    legacy.chmod(0o400)
    branch = root / "legacy-branch"
    run(binary, "--fork-workload", legacy, branch)
    report = json.loads(run(binary, "--compare-workload", legacy, main, branch))
    assert report["workload"] == "checklist" and report["changes"] == []

def check(binary):
    with TemporaryDirectory(prefix="row-workload-history-", dir="/tmp") as scratch:
        root = Path(scratch)
        main = root / "main.sqlite"
        checkpoints = root / "points"
        branch = root / "branch"
        checkpoints.mkdir(mode=0o700)
        source = Path(__file__).with_name("fixtures") / "equipment-inventory.ts"
        inventory = compile_sample(source, "Tool library")
        checklist = compile_sample(ROOT / "row-patterns/samples/checklist.tsx", "Checklist")
        private = compile_sample(ROOT / "row-patterns/samples/personal-queue.tsx", "Private queue")
        with host(binary, main, root / "operator", 0) as (_, port):
            for name, artifact in [(WORKLOAD, inventory), ("checklist", checklist), ("private-queue", private)]:
                assert loader.install(root / "operator", "default", name, artifact)["installed"]
            operator = Actor(port)
            outsider = Actor(port)
            operator.event("checklist", "add", {"title": "Sibling data"})
            event_id = str(uuid4())
            added = operator.event(WORKLOAD, "add", {"label": "Shared drill"}, event_id=event_id)
            original = image(main)
            before = operator.view(WORKLOAD)
            key = before["inventory"][0]["$key"]
            checkpoint = Path(run(binary, "--checkpoint-workload", main, WORKLOAD, checkpoints))
            point = json.loads(checkpoint.read_bytes())
            assert point["workload"] == WORKLOAD and point["artifact"] == json.loads(inventory)
            assert set(point["rows"]) == {"equipment"}
            run(binary, "--checkpoint-workload", main, "private-queue", checkpoints,
                error="public local workload")
            run(binary, "--checkpoint-workload", main, "missing", checkpoints,
                error="No matching operator-installed")
            assert list(checkpoints.iterdir()) == [checkpoint]
            branch_db = Path(run(binary, "--fork-workload", checkpoint, branch))
            assert image(main) == original
            with sqlite3.connect(branch_db) as db:
                for table in ("sessions", "receipts", "event_batches"):
                    assert db.execute(f"SELECT count(*) FROM {table}").fetchone() == (0,)
            with patch.dict(os.environ, {"CF_ROW_CATALOG": str(branch / "catalog.json")}):
                with running_server(binary, branch_db) as branch_port:
                    call(branch_port, f"/api/view?workload={WORKLOAD}", operator.cookie, status=401)
                    call(branch_port, f"/api/view?workload={WORKLOAD}", outsider.cookie, status=401)
                    fork_writer = Actor(branch_port)
                    assert fork_writer.id != operator.id and fork_writer.view(WORKLOAD) == before
                    assert [item["id"] for item in call(branch_port, "/api/catalog")[0]["patterns"]] == [WORKLOAD]
                    fork_writer.event(WORKLOAD, "reserve", {"key": key, "open": False})
                    operator.event(WORKLOAD, "rename", {"key": key, "label": "Main drill"})
                with running_server(binary, branch_db, branch_port):
                    assert fork_writer.view(WORKLOAD)["inventory"][0]["available"] is False
            assert operator.event(WORKLOAD, "add", {"label": "Shared drill"}, event_id=event_id) == added
            before_compare = image(main)
            result = json.loads(run(binary, "--compare-workload", checkpoint, main, branch))
            change, = result["changes"]
            assert result["workload"] == WORKLOAD
            assert change == {
                "relation": "equipment", "key": key, "kind": "conflict",
                "base": {"label": "Shared drill", "available": True},
                "main": {"label": "Main drill", "available": True},
                "branch": {"label": "Shared drill", "available": False},
            }
            assert image(main) == before_compare
            check_legacy_checkpoint(binary, main, checkpoints, root)
            changed_display = point["artifact"]
            changed_display["fieldLock"]["revision"] += 1
            changed_display["display"]["title"] = "Renamed tool library"
            artifact = root / "new-display.json"
            artifact.write_text(json.dumps(changed_display))
            with patch.dict(os.environ, {"CF_ROW_CATALOG": str(branch / "catalog.json")}):
                run(binary, "--upgrade-workload", branch_db, WORKLOAD, artifact)
            run(binary, "--compare-workload", checkpoint, main, branch,
                error="requires the checkpoint's installed artifact")



if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
    print("Public workload selection, exact artifact, fresh actors, conflict and retained origin receipt verified")
