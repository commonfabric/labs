"""Exercise the private Checklist checkpoint and branch comparison commands."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import stat
import subprocess
from tempfile import TemporaryDirectory

from http_acceptance import Actor, call, running_server
from installed_pattern import ROOT, host, loader
from unittest.mock import patch


def run(binary, verb, *paths, error=None):
    result = subprocess.run([binary, verb, *paths], capture_output=True, text=True)
    if error is not None:
        assert result.returncode and error in result.stderr, result.stderr
    else:
        assert not result.returncode, result.stderr
        return result.stdout.strip()


def rows(actor):
    return {row["title"]: row for row in actor.view("checklist")["items"]}


def image(path):
    """Read the tables whose logical state the archival commands must preserve."""
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True) as db:
        return tuple(
            db.execute("SELECT * FROM " + table + " ORDER BY 1,2").fetchall()
            for table in (
                "writer_meta", "row_values", "receipts", "event_batches", "sessions", "spaces",
                "crr_installed_patterns",
            )
        )


def check(binary):
    with TemporaryDirectory(prefix="row-history-", dir="/tmp") as tmp:
        folder = Path(tmp)
        store = folder / "main.sqlite"
        checkpoint_dir = folder / "points"
        checkpoint_dir.mkdir(mode=0o700)
        branch = folder / "branch"
        source = ROOT / "row-patterns/samples/checklist.tsx"
        artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Checklist")
        with host(binary, store, folder / "main-op", 0) as (_, main_port):
            loader.install(folder / "main-op", "default", "checklist", artifact)
            author = Actor(main_port)
            for title in ("Conflicting", "Same change", "Baseline only"):
                author.event("checklist", "add", {"title": title})
            base = rows(author)
            original = image(store)
            point = Path(run(binary, "--checkpoint-checklist", store, checkpoint_dir))
            assert point.is_file() and stat.S_IMODE(point.stat().st_mode) == 0o400
            original_bytes = point.read_bytes()
            run(binary, "--checkpoint-checklist", store, checkpoint_dir, error="File exists")
            branch_db = Path(run(binary, "--fork-checklist", point, branch))
            assert branch_db == branch / "branch.sqlite"
            assert stat.S_IMODE(branch.stat().st_mode) == 0o700
            assert image(store) == original and point.read_bytes() == original_bytes
            with sqlite3.connect(branch_db) as db:
                assert db.execute("SELECT count(*) FROM sessions").fetchone() == (0,)
                assert db.execute("SELECT count(*) FROM receipts").fetchone() == (0,)
                assert db.execute("SELECT count(*) FROM event_batches").fetchone() == (0,)
                assert db.execute("SELECT count(*) FROM shared_chat_members").fetchone() == (0,)
            run(binary, "--fork-checklist", point, branch, error="File exists")
            assert json.loads(run(binary, "--compare-checklist", point, store, branch))["changes"] == []
            with patch.dict(os.environ, {"CF_ROW_CATALOG": str(branch / "catalog.json")}):
                with running_server(binary, branch_db) as branch_port:
                    assert [item["id"] for item in call(branch_port, "/api/catalog")[0]["patterns"]] == ["checklist"]
                    call(branch_port, "/api/view?workload=checklist", author.cookie, status=401)
                    fork_author = Actor(branch_port)
                    assert rows(fork_author) == base and fork_author.id != author.id
                    for title in ("Conflicting", "Same change"):
                        fork_author.event("checklist", "check", {"id": base[title]["$key"], "done": True})
                    fork_author.event("checklist", "add", {"title": "Branch addition"})
                    branch_state = rows(fork_author)
                    assert image(store) == original
                    assert rows(author) == base
                    # Main changed the conflicting value and later returned to the base.
                    for done in (True, False):
                        author.event("checklist", "check", {"id": base["Conflicting"]["$key"], "done": done})
                    author.event("checklist", "check", {"id": base["Same change"]["$key"], "done": True})
                    author.event("checklist", "add", {"title": "Main addition"})
                with running_server(binary, branch_db, branch_port):
                    assert rows(fork_author) == branch_state

            after_main = image(store)
            report = json.loads(run(binary, "--compare-checklist", point, store, branch))
            kinds = {
                (change["branch"] or change["main"])["title"]: change["kind"]
                for change in report["changes"]
            }
            assert kinds == {
                "Conflicting": "conflict", "Same change": "agreement",
                "Main addition": "main-only", "Branch addition": "branch-only",
            }
            assert image(store) == after_main and point.read_bytes() == original_bytes
            newer = Path(run(binary, "--checkpoint-checklist", store, checkpoint_dir))
            run(binary, "--compare-checklist", newer, store, branch, error="does not descend")

        altered = folder / point.name
        altered.write_bytes(original_bytes + b" ")
        altered.chmod(0o400)
        run(binary, "--fork-checklist", altered, folder / "bad", error="content hash")
        assert not (folder / "bad").exists()
        with sqlite3.connect(store) as db:
            db.execute("UPDATE writer_meta SET generation=generation+1")
        run(binary, "--compare-checklist", point, store, branch, error="checkpoint lineage")
        with sqlite3.connect(store) as db:
            db.execute("INSERT INTO crr_label_position(space,policy,grant) VALUES ('checklist',1,0)")
        run(binary, "--checkpoint-checklist", store, checkpoint_dir, error="requires an unlabeled")
    print("Checklist checkpoint and branch: immutable bytes, isolated events, overlap, reopen and refusal")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
