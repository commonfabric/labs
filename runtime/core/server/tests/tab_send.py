"""Qualify a predicted draft clear, actual refusal and transport retry."""

from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader


def notebook_artifact(directory, source):
    notebook = directory / "tab-notebook.tsx"
    notebook.write_text(source.read_text().replace("messages", "notes").replace(
        "Tab send", "Tab notebook").replace("text", "body")
        .replace('type="body"', 'type="text"'))
    lock = notebook.with_suffix(".lock.json")
    lock.write_bytes(subprocess.check_output([
        "deno", "run", "--frozen", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts", notebook, "--create-lock", "sample:tab-notebook",
    ], cwd=ROOT))
    return loader.compile_source(notebook, lock, "Tab notebook")


def check(binary):
    source = ROOT / "row-patterns/samples/tab-send.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Tab send")
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-tab-send-") as folder:
        root = Path(folder)
        database, operator = root / "rows.sqlite", root / "op"
        notebook = notebook_artifact(root, source)
        with host(binary, database, operator, 0) as (_, port):
            assert loader.install(operator, "default", "tab-send", artifact)["installed"]
            assert loader.install(operator, "default", "tab-notebook", notebook)["installed"]
            for slug, change in [
                ("wrong-relation", lambda bad:
                 bad["sessionTransfers"]["sendDraft"].update(relation="messages")),
                ("missing-release", lambda bad: bad["sessionTransfers"].clear()),
                ("no-client-clear", lambda bad:
                 bad["sessionPlan"]["events"]["sendDraft"].clear()),
            ]:
                invalid = json.loads(artifact)
                change(invalid)
                try:
                    loader.install(operator, "default", slug, json.dumps(invalid))
                except ValueError:
                    continue
                raise AssertionError(f"An invalid session transfer installed: {slug}")
            actor = Actor(port)
            actor.event("tab-send", "sendDraft", {}, status=400)
            actor.event("tab-send", "sendDraft", {"$session": False}, status=400)
            actor.event("tab-send", "keepDraft", {"text": "never admitted"}, status=400)
            descriptor, _ = call(port, "/api/descriptor?workload=tab-send")
            assert descriptor["sessionTransfers"] == {"sendDraft": {"relation": "draft", "fallback": ""}}
            assert [verb["name"] for verb in descriptor["verbs"]].count("sendDraft") == 1
            subprocess.run(
                ["node", "runtime/row-client/test/tab-send.cjs", f"http://127.0.0.1:{port}/", "tab-send"],
                cwd=ROOT, check=True,
            )
            recorded = actor.view("tab-send")
            subprocess.run(
                ["node", "runtime/row-client/test/tab-send.cjs", f"http://127.0.0.1:{port}/", "tab-notebook"],
                cwd=ROOT, check=True,
            )
            assert actor.view("tab-send") == recorded
            assert all("body" in note for note in actor.view("tab-notebook")["notes"])
            payload = {"$session": "Accepted by a normal author"}
            idempotent = str(uuid4())
            receipt = actor.event("tab-send", "sendDraft", payload, event_id=idempotent)
        with closing(sqlite3.connect(database)) as db:
            assert db.execute(
                "SELECT relation,count(*) FROM rows WHERE workload='tab-send' GROUP BY relation"
            ).fetchall() == [("messages", 4)]
            requests = db.execute("SELECT request,status FROM receipts WHERE workload='tab-send'").fetchall()
            assert len(requests) == 5
            assert sum(status == 422 for _, status in requests) == 1
            assert all(len(request) == 64 for request, _ in requests)
            assert b"disposable suffix 8301" not in database.read_bytes()
        with host(binary, database, operator, port):
            assert actor.event("tab-send", "sendDraft", payload, event_id=idempotent) == receipt
            actor.event("tab-send", "sendDraft", {"$session": "Changed"}, event_id=idempotent, status=409)
            assert len(actor.view("tab-send")["messages"]) == 4
        print(json.dumps({
            "sessionPlanBytes": len(json.dumps(descriptor["sessionPlan"], separators=(",", ":")).encode()),
            "sessionTransfersBytes": len(json.dumps(descriptor["sessionTransfers"], separators=(",", ":")).encode()),
        }))


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
