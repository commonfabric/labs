"""Exercise persisted flatMap rows against plain evaluation and scoped HTTP reads."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

NAME = "notice-items"


def snapshot(database):
    with sqlite3.connect(database) as db:
        return {"notices": dict(
            (key, json.loads(row)) for key, row in db.execute(
                "SELECT row_key,body FROM row_values WHERE workload=? AND relation='notices'",
                (NAME,),
            )
        )}


def derived(database):
    with sqlite3.connect(database) as db:
        return db.execute(
            "SELECT owner_key,issuer,ordinal,body FROM row_kept_flat_map WHERE workload=? ORDER BY 1,3",
            (NAME,),
        ).fetchall()


def work(database, issuer):
    with sqlite3.connect(database) as db:
        if issuer is None:
            sql = """SELECT body FROM row_kept_flat_map
                     WHERE workload=? AND scope='' AND output='items'
                     ORDER BY owner_key,ordinal LIMIT 32"""
            params, expected = (NAME,), "PRIMARY KEY"
        else:
            sql = """SELECT body FROM row_kept_flat_map INDEXED BY row_kept_by_issuer
                     WHERE workload=? AND scope='' AND output='items'
                     AND issuer=? ORDER BY owner_key,ordinal LIMIT 32"""
            params, expected = (NAME, issuer), "row_kept_by_issuer"
        explanation = db.execute("EXPLAIN QUERY PLAN " + sql, params).fetchall()
        assert all(expected in step[-1] for step in explanation), explanation
        count = 0

        def step():
            nonlocal count
            count += 1
            return 0

        db.set_progress_handler(step, 1)
        selected = db.execute(sql, params).fetchall()
        return count, selected


def public_audience(binary):
    mixed = Path(__file__).resolve().parent / "fixtures/public-notice-items.ts"
    with tempfile.TemporaryDirectory(prefix="row-kept-shared-") as folder, \
         tempfile.TemporaryDirectory(dir="/tmp", prefix="row-kept-op-") as short:
        scratch = Path(folder)
        database, operator = scratch / "mixed.sqlite", Path(short)
        lock = scratch / "notice-items.lock.json"
        lock.write_bytes(subprocess.check_output([
            "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
            "base/pattern-compiler/src/cli.ts", str(mixed),
            "--create-lock", "compiled-row-local/shared-notice-test",
        ], cwd=ROOT))
        artifact = loader.compile_source(mixed, lock, "Shared notices")

        def read(actor):
            reply, _ = call(actor.port, f"/api/view?workload={NAME}", actor.cookie)
            return reply["view"], reply["revision"]

        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", NAME, artifact.decode())
            owner, peer = Actor(port), Actor(port)
            args = {"title": "public", "told": True, "expanded": False}
            owner.event(NAME, "add", args)
            before = read(owner)
            assert read(peer) == before and before[1] > 0
            baseline = work(database, None)
            for index in range(128):
                owner.event(NAME, "draft", {**args, "title": f"private {index}"})
            finished = work(database, None)
            assert finished == baseline, (baseline, finished)
            assert len(derived(database)) == 1
            assert read(owner) == read(peer) == before
            peer.event(NAME, "add", {**args, "title": "other public"})
            after = read(owner)
            assert after == read(peer) and after[1] == before[1] + 1
            assert {item["label"] for item in after[0]["items"]} == {"public", "other public"}
        with host(binary, database, operator, port):
            assert read(owner) == read(peer) == after
        print(f"Public kept read used {baseline[0]} VM steps after 128 issuer-only drafts")


def check(binary, native, wasm):
    source = ROOT / "row-patterns/samples/notice-items.ts"
    lock = source.with_suffix(".lock.json")
    artifact = json.loads(loader.compile_source(source, lock, "Notice items"))
    cases = []
    with tempfile.TemporaryDirectory(prefix="row-kept-flat-map-") as folder, \
         tempfile.TemporaryDirectory(dir="/tmp", prefix="row-kept-op-") as short:
        scratch = Path(folder)
        database = scratch / "kept.sqlite"
        operator = Path(short)
        plain_source = scratch / source.name
        plain_source.write_text(source.read_text().replace("const items: Kept<Item[]>", "const items: Item[]"))
        plain = json.loads(loader.compile_source(plain_source, lock, "Unkept notices"))
        compiled = deepcopy(plain["plan"])
        compiled["view"]["items"]["kept"] = True
        assert compiled == artifact["plan"]

        def record(*actors):
            state = snapshot(database)
            for actor in actors:
                cases.append(dict(kept=artifact["plan"], unkept=plain["plan"], snapshot=state,
                                  actor={"id": actor.id, "role": "writer"}, stored=actor.view(NAME)))

        def read(actor):
            return call(actor.port, f"/api/view?workload={NAME}", actor.cookie)[0]

        with host(binary, database, operator, 0) as (_, port):
            bad = deepcopy(artifact)
            bad["plan"]["view"]["items"]["callback"]["test"] = {"$": "actor"}
            try:
                loader.install(operator, "default", "invalid-flat-map", json.dumps(bad))
            except ValueError as error:
                assert "failed verification" in str(error), error
            else:
                raise AssertionError("The native verifier accepted a viewer-dependent callback")
            loader.install(operator, "default", NAME, json.dumps(artifact))
            owner, peer = Actor(port), Actor(port)
            args = {"title": "\ufeff  同じ\x85", "told": True, "expanded": True}
            first = str(uuid.uuid4())
            receipt = owner.event(NAME, "add", args, event_id=first)
            record(owner, peer)
            left, right = read(owner)["view"]["items"]
            assert left["label"] == right["label"] == "同じ\x85"
            assert left["$key"] != right["$key"]
            original = read(owner)
            key, branch = json.loads(left["$key"])
            assert branch == "summary"
            baseline = work(database, owner.id)
            for index in range(128):
                peer.event(NAME, "add", {**args, "title": str(index)})
            after = work(database, owner.id)
            assert after[1] == baseline[1]
            # Reaching the end of the index can skip its boundary check.
            assert abs(after[0] - baseline[0]) <= 2, (baseline[0], after[0])
            assert read(owner) == original
            assert len(peer.view(NAME)["items"]) == 32 and len(derived(database)) == 258
            peer.event(NAME, "edit", {**args, "id": key}, status=422)
            record(owner, peer)

            owner.event(NAME, "edit", {**args, "id": key, "title": "changed", "expanded": False})
            assert read(owner)["view"]["items"] == [{"$key": left["$key"], "label": "changed"}]
            record(owner, peer)
            owner.event(NAME, "edit", {**args, "id": key, "title": "  "})
            assert read(owner)["view"]["items"] == []
            record(owner, peer)
            owner.event(NAME, "edit", {**args, "id": key, "told": False})
            assert read(owner)["view"]["items"] == []
            record(owner, peer)
            owner.event(NAME, "edit", {**args, "id": key})
            assert read(owner)["view"]["items"] == [left, right]

            with sqlite3.connect(database) as db:
                db.execute("""CREATE TRIGGER test_kept_fault BEFORE INSERT ON row_kept_flat_map
                    BEGIN SELECT RAISE(ABORT,'test materialization rollback'); END""")
            rollback = str(uuid.uuid4())
            edit = {**args, "id": key, "title": "after retry"}
            saved = (snapshot(database), derived(database), read(owner))
            owner.event(NAME, "edit", edit, event_id=rollback, status=500)
            assert (snapshot(database), derived(database), read(owner)) == saved
            with sqlite3.connect(database) as db:
                db.execute("DROP TRIGGER test_kept_fault")
            owner.event(NAME, "edit", edit, event_id=rollback)
            record(owner, peer)

        with host(binary, database, operator, port):
            assert owner.event(NAME, "add", args, event_id=first) == receipt
            record(owner, peer)
            rows_before = derived(database)
            owner.event(NAME, "remove", {"id": key})
            assert len(derived(database)) == len(rows_before) - 2
            assert all(row[0] != key for row in derived(database))
            record(owner, peer)
    subprocess.run(
        ["node", ROOT / "runtime/core/tests/composition/notice-items.mjs", native, wasm],
        input=json.dumps(cases), text=True, check=True,
    )
    print(f"Indexed issuer window used {baseline[0]} SQLite VM steps before and after 128 other source rows")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("native", type=Path)
    parser.add_argument("wasm", type=Path)
    args = parser.parse_args()
    check(args.server.resolve(), args.native.resolve(), args.wasm.resolve())
    public_audience(args.server.resolve())
