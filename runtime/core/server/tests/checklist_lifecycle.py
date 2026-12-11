"""Exercise the private Checklist checkpoint and branch comparison commands."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
from uuid import uuid4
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


def park_legacy_undo_evidence(store):
    with sqlite3.connect(store) as db:
        db.executescript("""
            CREATE TABLE IF NOT EXISTS crr_checklist_undo_receipts(
                actor TEXT NOT NULL, event_id TEXT NOT NULL, request TEXT NOT NULL,
                status INTEGER NOT NULL, response TEXT NOT NULL,
                ingress BLOB NOT NULL CHECK(length(ingress)=8),
                PRIMARY KEY(actor,event_id)
            ) STRICT, WITHOUT ROWID;
            INSERT INTO crr_checklist_undo_receipts
                SELECT actor,event_id,request,status,response,ingress
                FROM crr_boolean_undo_receipts WHERE workload='checklist' AND scope='';
            DELETE FROM crr_boolean_undo_receipts WHERE workload='checklist' AND scope='';
            CREATE TABLE IF NOT EXISTS crr_checklist_event_changes(
                ingress BLOB PRIMARY KEY CHECK(length(ingress)=8),
                row_key TEXT NOT NULL, before_done INTEGER CHECK(before_done IN (0,1)),
                after_done INTEGER CHECK(after_done IN (0,1)),
                direct_check INTEGER NOT NULL CHECK(direct_check IN (0,1))
            ) STRICT, WITHOUT ROWID;
            INSERT INTO crr_checklist_event_changes
                SELECT e.ingress,e.row_key,e.before_value,e.after_value,e.direct
                FROM crr_boolean_event_changes e JOIN receipts r USING(ingress)
                WHERE r.workload='checklist' AND r.scope='';
            DELETE FROM crr_boolean_event_changes WHERE ingress IN (
                SELECT ingress FROM crr_checklist_event_changes
            );
        """)


def undo(binary):
    with TemporaryDirectory(prefix="row-checklist-undo-", dir="/tmp") as tmp:
        folder = Path(tmp)
        store, operator = folder / "undo.sqlite", folder / "op"
        source = ROOT / "row-patterns/samples/checklist.tsx"
        artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Checklist")
        first, changed, undo_id = [str(uuid4()) for _ in range(3)]
        probe = folder / "author-undo.tsx"
        authored = source.read_text().replace("check", "undoCheck")
        lock_data = json.loads(source.with_suffix(".lock.json").read_text())
        lock_data["lineage"] += "-independent"
        for declaration in lock_data["declarations"]:
            declaration["path"] = ["undoCheck" if token == "check" else token for token in declaration["path"]]
        probe.write_text(authored)
        probe_lock = probe.with_suffix(".lock.json")
        probe_lock.write_text(json.dumps(lock_data))
        probe_artifact = loader.compile_source(probe, probe_lock, "Authored undo verb")

        def reverse(actor, original, *, event_id=None, status=200):
            return call(actor.port, "/api/checklist/undo", actor.cookie, {
                "id": event_id or str(uuid4()), "originalEventId": original,
            }, status=status)[0]
        with host(binary, store, operator, 0) as (process, port):
            loader.install(operator, "default", "checklist", artifact)
            loader.install(operator, "default", "author-undo", probe_artifact)
            author, other = Actor(port), Actor(port)
            author.event("author-undo", "add", {"title": "Independent"})
            author.event("checklist", "add", {"title": "Restore this"})
            author.event("checklist", "add", {"title": "Keep their change"})
            ids = {title: row["$key"] for title, row in rows(author).items()}
            first_args = {"id": ids["Restore this"], "done": True}
            changed_args = {"id": ids["Keep their change"], "done": True}
            original = author.event("checklist", "check", first_args, event_id=first)
            author.event("checklist", "check", changed_args, event_id=changed)
            other.event("checklist", "check", {**changed_args, "done": False})
            other.event("checklist", "check", changed_args)
            assert all(row["done"] for row in rows(author).values())
            assert reverse(other, first, status=422)["error"]["code"] == "undo_unavailable"
            skipped_id = str(uuid4())
            skipped = reverse(author, changed, event_id=skipped_id)
            assert skipped["undo"] == "skipped" and rows(author)["Keep their change"]["done"]
            probe_id = author.view("author-undo")["items"][0]["$key"]
            for i in range(260):
                author.event("author-undo", "undoCheck", {"id": probe_id, "done": i % 2 == 1},
                             event_id=undo_id if i == 259 else None)
            assert author.view("author-undo")["items"][0]["done"] is True
            restored = reverse(author, first, event_id=undo_id)
            assert restored["undo"] == "restored"
            assert restored["revision"] == skipped["revision"] + 1
            assert reverse(author, first, event_id=undo_id) == restored
            ordinary = author.event("checklist", "check", {**first_args, "done": False}, event_id=undo_id)
            assert ordinary["revision"] == restored["revision"] and "undo" not in ordinary
            assert reverse(author, first, event_id=undo_id) == restored
            assert {title: row["done"] for title, row in rows(other).items()} == {
                "Restore this": False, "Keep their change": True,
            }
            author.event("checklist", "add", {"title": "Retained evidence"})
            retained = rows(author)["Retained evidence"]["$key"]
            retained_id, retained_skip = str(uuid4()), str(uuid4())
            author.event("checklist", "check", {"id": retained, "done": True}, event_id=retained_id)
            # A second actor changes the value away and back.
            other.event("checklist", "check", {"id": retained, "done": False})
            other.event("checklist", "check", {"id": retained, "done": True}, event_id=retained_skip)
            process.kill()
            process.wait(timeout=5)
        park_legacy_undo_evidence(store)
        with host(binary, store, operator, port):
            assert reverse(author, first, event_id=undo_id) == restored
            assert reverse(author, changed, event_id=skipped_id) == skipped
            assert reverse(other, retained_id, status=422)["error"]["code"] == "undo_unavailable"
            assert reverse(author, retained_id)["undo"] == "skipped"
            restored_latest = reverse(other, retained_skip)
            assert restored_latest["undo"] == "restored"
            assert rows(author)["Retained evidence"]["done"] is False
            assert author.view("author-undo")["items"][0]["done"] is True
            call(port, "/api/author-undo/undo", author.cookie, {
                "id": undo_id, "originalEventId": retained_id,
            }, status=403)
            reverse(author, changed, event_id=undo_id, status=409)
            assert author.event("checklist", "check", first_args, event_id=first) == original
            assert rows(author)["Restore this"]["done"] is False
            assert rows(author)["Keep their change"]["done"] is True
            with sqlite3.connect(store) as db:
                pending = db.execute("SELECT count(*) FROM crr_boolean_undo_receipts WHERE workload='checklist' AND scope=''").fetchone()
                assert pending == (6,)
                archived = db.execute(
                    """SELECT old.status,old.response,new.status,new.response
                       FROM crr_checklist_undo_receipts old
                       JOIN crr_boolean_undo_receipts new USING(actor,event_id)
                       WHERE new.workload='checklist' AND new.scope=''"""
                ).fetchall()
                assert len(archived) == 3
                assert all((status, reply) == (copied_status, copied_reply)
                           for status, reply, copied_status, copied_reply in archived)
                uncopied = db.execute(
                    """SELECT count(*) FROM crr_checklist_event_changes old
                       LEFT JOIN crr_boolean_event_changes new USING(ingress,row_key)
                       WHERE new.ingress IS NULL"""
                ).fetchone()
                assert uncopied == (0,)
                history_plan = db.execute(
                    """EXPLAIN QUERY PLAN
                       SELECT batch.events,batch.prior_rows,plan.digest FROM event_batches batch
                       LEFT JOIN crr_batch_plan plan USING(sequence)
                       WHERE batch.workload='checklist' AND batch.scope=''
                       ORDER BY batch.sequence DESC LIMIT 257"""
                ).fetchall()
                assert any("crr_partition_batch_history" in row[-1] for row in history_plan), history_plan
                db.execute("INSERT INTO session_observers(actor) VALUES(?)", (author.id,))
            assert "undo" not in reverse(author, first, event_id=undo_id, status=403)
            assert "undo" not in reverse(author, changed, event_id=skipped_id, status=403)
            assert "undo" not in reverse(author, changed, status=403)
            with sqlite3.connect(store) as db:
                assert db.execute("SELECT count(*) FROM crr_boolean_undo_receipts WHERE workload='checklist' AND scope=''").fetchone() == pending
                db.execute("DELETE FROM session_observers WHERE actor=?", (author.id,))
                db.execute("INSERT INTO crr_label_position(space,policy,grant) VALUES ('checklist',1,0)")
            reverse(author, first, status=403)
            with sqlite3.connect(store) as db:
                assert db.execute("SELECT count(*) FROM crr_boolean_undo_receipts WHERE workload='checklist' AND scope=''").fetchone() == pending
                db.execute("DELETE FROM crr_label_position WHERE space='checklist'")
            expiry = str(uuid4())
            author.event("checklist", "check", first_args, event_id=expiry)
            for _ in range(257):
                other.event("checklist", "check", changed_args)
            assert reverse(author, expiry, status=422)["error"]["code"] == "undo_unavailable"
            assert rows(author)["Restore this"]["done"] is True
    print("Checklist undo restored its own retained write and skipped a later writer's ABA")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    check(binary)
    undo(binary)
