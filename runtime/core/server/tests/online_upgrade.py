"""Cut over compatible installed field changes while a host stays online."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import http.client
import json
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
import time
from uuid import uuid4

from http_acceptance import call
from installed_pattern import ROOT, host, loader
from view_subscription import read_frame

TARGET = "target"
NAME = "checklist"
TITLE = "Shared checklist"


def artifacts(directory):
    source = ROOT / "row-patterns/samples/checklist.tsx"
    lock = source.with_suffix(".lock.json")
    original = loader.compile_source(source, lock, TITLE)
    renamed_text = (source.read_text()
        .replace("interface Item {\n  title:", "interface Item {\n  caption:")
        .replace("(Item & { $key: string })[]", "{ title: string; done: boolean; $key: string }[]")
        .replace("title: title,", "caption: title,")
        .replace("title: item.title,", "caption: item.caption,")
        .replace("title: row.title,", "title: row.caption,"))
    renamed_source = directory / "renamed.tsx"
    renamed_source.write_text(renamed_text)
    changes = [
        {"kind": "rename", "relation": "items", "from": "title", "to": "caption"},
        {"kind": "add", "relation": "items", "field": "marked", "type": "boolean"},
    ]
    locks = json.loads(subprocess.check_output([
        "deno", "eval", "--frozen",
        """import { parseFieldLock, evolveFieldLock } from "./base/pattern-compiler/src/field-lock.ts";
        let lock = parseFieldLock(JSON.parse(Deno.args[0]));
        const output = [];
        for (const change of JSON.parse(Deno.args[1])) {
          lock = await evolveFieldLock(lock, [change]);
          output.push(lock);
        }
        console.log(JSON.stringify(output));""",
        lock.read_text(), json.dumps(changes),
    ], cwd=ROOT))
    renamed_lock, added_lock = (directory / name for name in ["rename.json", "add.json"])
    renamed_lock.write_text(json.dumps(locks[0]))
    added_lock.write_text(json.dumps(locks[1]))
    rename = loader.compile_source(renamed_source, renamed_lock, TITLE)
    added_source = directory / "added.tsx"
    added_source.write_text(renamed_text
        .replace("interface Item {", "interface Item {\n  marked: boolean;")
        .replace("caption: title,", "caption: title,\n    marked: false,")
        .replace("caption: item.caption, done:", "caption: item.caption, marked: false, done:"))
    addition = loader.compile_source(added_source, added_lock, TITLE)
    assert json.loads(original)["plan"] == json.loads(rename)["plan"], [json.loads(x)["plan"] for x in [original, rename]]
    assert json.loads(original)["display"] == json.loads(addition)["display"]
    added = next(field["id"] for field in locks[1]["relations"][0]["fields"] if field["name"] == "marked")
    return original, rename, addition, added, locks[0]["revision"] - 1


def prefix(space):
    return f"/spaces/{space}/api"


def authenticate(port, space):
    _, cookie = call(port, prefix(space) + "/session")
    return cookie.split(";")[0]


def add(title):
    return {"id": str(uuid4()), "workload": NAME, "action": "add", "args": {"title": title}}


def upgrade(operator, artifact, digest, revision, defaults=None, name=NAME):
    return loader.upgrade(operator, TARGET, name, artifact, digest, revision, defaults)


def expect_conflict(run, text):
    try:
        run()
        raise AssertionError("Upgrade unexpectedly succeeded")
    except ValueError as error:
        assert text in str(error), error


def operator_metrics(operator, space):
    with closing(loader.OperatorConnection(operator)) as connection:
        connection.request("GET", f"/spaces/{space}/metrics")
        with connection.getresponse() as response:
            assert response.status == 200
            return json.load(response)


def check(binary):
    with TemporaryDirectory(dir="/tmp", prefix="online-cutover-") as directory:
        root = Path(directory)
        spaces = root / "spaces"
        spaces.mkdir()
        (spaces / "spaces.json").write_text(json.dumps({
            "spaces": [TARGET, "neighbor"], "idle_seconds": 1,
        }))
        operator = root / "op"
        database = spaces / f"{TARGET}.sqlite"
        original, renamed, added, field_id, prior_revision = artifacts(root)
        with host(binary, spaces, operator, 0) as (process, port):
            original_install = loader.install(operator, TARGET, NAME, original)
            digest = original_install["digest"]
            cookie = authenticate(port, TARGET)
            other = authenticate(port, "neighbor")
            base_event = add("Before cutover")
            base_receipt, _ = call(port, prefix(TARGET) + "/event", cookie, base_event)
            previous_view, _ = call(port, prefix(TARGET) + f"/view?workload={NAME}", cookie)
            [first] = previous_view["view"]["items"]

            expect_conflict(lambda: upgrade(operator, renamed, "0" * 64, prior_revision), "HTTP 409")
            rename = upgrade(operator, renamed, digest, prior_revision)
            assert rename["from"] == rename["to"] == digest and rename["rewrittenRows"] == 0
            expect_conflict(lambda: upgrade(operator, renamed, digest, prior_revision), "HTTP 409")
            assert call(port, prefix(TARGET) + "/event", cookie, base_event)[0] == base_receipt
            between = {
                "id": str(uuid4()), "workload": NAME, "action": "check",
                "args": {"id": first["$key"], "done": False},
            }
            assert call(port, prefix(TARGET) + "/event", cookie, between)[0]["ok"]
            checked = {**between, "id": str(uuid4()), "args": {"id": first["$key"], "done": True}}
            assert call(port, prefix(TARGET) + "/event", cookie, checked)[0]["ok"]
            undo_path = prefix(TARGET) + f"/{NAME}/undo"
            undo_request = {"id": str(uuid4()), "originalEventId": checked["id"]}
            undo_receipt, _ = call(port, undo_path, cookie, undo_request)
            assert undo_receipt["undo"] == "restored"
            expect_conflict(
                lambda: upgrade(operator, added, digest, prior_revision + 1, {field_id: "bad"}),
                "bounded typed default",
            )

            incompatible = json.loads(added)
            incompatible["plan"]["view"]["items"]["project"].append("marked")
            expect_conflict(
                lambda: upgrade(operator, json.dumps(incompatible), digest, prior_revision + 1, {field_id: False}),
                "changes a view",
            )
            expect_conflict(lambda: loader.install(operator, TARGET, NAME, original), "HTTP 409")
            assert not loader.install(operator, TARGET, NAME, renamed)["installed"]

            with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as stream:
                stream.request("GET", prefix(TARGET) + f"/subscribe?workload={NAME}", headers={"Cookie": cookie})
                with stream.getresponse() as response, ThreadPoolExecutor(max_workers=8) as pool:
                    assert response.status == 200
                    snapshot = read_frame(response)
                    assert snapshot["view"]["items"] == [first]
                    blocker = sqlite3.connect(database)
                    try:
                        blocker.execute("BEGIN IMMEDIATE")
                        pending = pool.submit(upgrade, operator, added, digest, prior_revision + 1, {field_id: False})
                        writes = [
                            pool.submit(call, port, prefix(TARGET) + "/event", cookie, add(f"Concurrent {index}"))
                            for index in range(5)
                        ]
                        neighbor_event = {
                            "id": str(uuid4()), "workload": "topics", "action": "file",
                            "args": {"title": "Neighbor progresses", "body": ""},
                        }
                        assert call(port, prefix("neighbor") + "/event", other, neighbor_event)[0]["ok"]
                        assert not pending.done(), "Target cutover never overlapped neighboring progress"
                    finally:
                        blocker.rollback()
                        blocker.close()
                    report = pending.result(timeout=10)
                    assert report["from"] == digest and report["to"] != digest and report["rewrittenRows"] >= 1
                    assert all(write.result(timeout=10)[0]["ok"] for write in writes)
                    old_action = {
                        "id": str(uuid4()), "workload": NAME, "action": "check",
                        "args": {"id": first["$key"], "done": True},
                    }
                    final_receipt, _ = call(port, prefix(TARGET) + "/event", cookie, old_action)
                    frame = read_frame(response)
                    while frame["revision"] < final_receipt["revision"]:
                        frame = read_frame(response)
                    assert frame["kind"] == "delta" and frame["revision"] == final_receipt["revision"]
                    final, _ = call(port, prefix(TARGET) + f"/view?workload={NAME}", cookie)
                    assert len(final["view"]["items"]) == 6
                    assert next(row for row in final["view"]["items"] if row["$key"] == first["$key"])["done"]
                    assert call(port, prefix(TARGET) + "/event", cookie, old_action)[0] == final_receipt

            with sqlite3.connect(database) as saved:
                assert saved.execute(
                    "SELECT count(*) FROM row_values WHERE workload=? AND relation='items' AND json_extract(body,'$.marked')=0",
                    (NAME,),
                ).fetchone() == (6,)
                rows = saved.execute(
                    """SELECT b.sequence,p.digest,p.lock_revision FROM event_batches b
                       JOIN crr_batch_plan p USING(sequence) WHERE b.workload=? ORDER BY b.sequence""",
                    (NAME,),
                ).fetchall()
                assert rows[0][1:] == (digest, prior_revision)
                assert rows[1][1:] == (digest, prior_revision + 1)
                assert rows[-1][1:] == (report["to"], prior_revision + 2)
                assert all((seq <= report["throughBatch"]) == (plan == digest) for seq, plan, _ in rows)
            large_name = "oversized"
            loader.install(operator, TARGET, large_name, renamed)
            with ThreadPoolExecutor(max_workers=24) as pool:
                futures = [
                    pool.submit(call, port, prefix(TARGET) + "/event", cookie, {
                        **add(f"Bound {index}"), "workload": large_name,
                    })
                    for index in range(513)
                ]
                assert all(future.result(timeout=10)[0]["ok"] for future in futures)
            expect_conflict(
                lambda: upgrade(operator, added, digest, prior_revision + 1, {field_id: False}, large_name),
                "row or byte bound",
            )
            with sqlite3.connect(database) as saved:
                assert saved.execute(
                    "SELECT count(*) FROM row_values WHERE workload=? AND relation='items' AND json_type(body,'$.marked') IS NULL",
                    (large_name,),
                ).fetchone() == (513,)

            deadline = time.monotonic() + 10
            while operator_metrics(operator, TARGET)["sharedViews"] is not None:
                assert time.monotonic() < deadline, "Target did not park"
                time.sleep(0.1)
            assert call(port, prefix(TARGET) + f"/view?workload={NAME}", cookie)[0]["view"] == final["view"]
            assert call(port, undo_path, cookie, undo_request)[0] == undo_receipt
            fresh_undo = {"id": str(uuid4()), "originalEventId": old_action["id"]}
            call(port, undo_path, cookie, fresh_undo, status=403)
            process.kill()
            process.wait(timeout=5)

        with host(binary, spaces, operator, port):
            assert call(port, undo_path, cookie, undo_request)[0] == undo_receipt
            call(port, undo_path, cookie, fresh_undo, status=403)
            assert call(port, prefix(TARGET) + f"/view?workload={NAME}", cookie)[0]["view"] == final["view"]
            assert call(port, prefix(TARGET) + "/event", cookie, base_event)[0] == base_receipt
    print("Online compatible cutovers preserved receipts, subscriptions, old event contracts and neighboring progress")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
