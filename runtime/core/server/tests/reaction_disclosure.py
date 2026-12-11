"""Verify the authored reaction picker and an installed lazy disclosure."""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4
import os

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

CHAT = "fabrichat"
TASKS = "workshop-tasks"


def check(release):
    binary = release / "commonfabric-row-server"
    with tempfile.TemporaryDirectory(prefix="reaction-disclosure-") as folder:
        directory = Path(folder)
        source = ROOT / "row-patterns/samples/checklist.tsx"
        authored = source.read_text()
        original = """<button
              type="button"
              onClick={() => verbs.check({ id: item.$key, done: true })}
            >
              Done
            </button>"""
        replacement = """<details data-mount-on-open="">
              <summary>Finish task</summary>
              <form data-close-details-on-reset="" onSubmit={submit(verbs.check, { id: item.$key, done: true })}>
                <button type="submit">Done</button>
              </form>
            </details>"""
        assert original in authored
        fixture = directory / "workshop-tasks.tsx"
        fixture.write_text(authored.replace(original, replacement))
        artifact = loader.compile_source(fixture, source.with_suffix(".lock.json"), "Workshop tasks")
        database, operator = directory / "trial.sqlite", directory / "op"
        with patch.dict(os.environ, {"CF_ROW_RELEASE": str(release)}):
            with host(binary, database, operator, 0) as (_, port):
                assert loader.install(operator, "default", TASKS, artifact)["installed"]
                owner = Actor(port)
                observer, cookie = call(port, "/api/session?role=reader")
                assert observer["actor"]["role"] == "reader"
                reader = cookie.split(";")[0]
                for text in ("Primary discussion", "Other message"):
                    owner.event(CHAT, "send", {"text": text})
                root = next(row["$key"] for row in owner.view(CHAT)["messages"]
                            if row["text"] == "Primary discussion")
                owner.event(CHAT, "reply", {"rootId": root, "text": "Reply in thread"})
                owner.event(TASKS, "add", {"title": "Label the sockets"})
                response = subprocess.check_output(
                    ["node", ROOT / "runtime/row-client/test/reaction-disclosure.cjs"],
                    input=json.dumps({
                        "origin": f"http://127.0.0.1:{port}", "owner": owner.cookie,
                        "reader": reader,
                    }),
                    cwd=ROOT, text=True, timeout=45,
                )
                results = json.loads(response)
                first = results[0]["body"]
                assert first["args"] == {"messageId": root, "emoji": "👍", "present": True}
                refusal, _ = call(port, "/api/event", reader, {**first, "id": str(uuid4())}, status=403)
                assert not refusal["ok"]
            with host(binary, database, operator, port):
                for entry in results:
                    replay, _ = call(port, "/api/event", owner.cookie, entry["body"])
                    assert replay == entry["receipt"]
                assert {entry["emoji"] for entry in owner.view(CHAT)["reactions"]} == {"👍", "🎉"}
                assert owner.view(TASKS)["items"][0]["done"] is True
    print("Authored FabriChat and Workshop Tasks disclosures keep reader isolation and exact receipts")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path)
    check(parser.parse_args().release.resolve())
