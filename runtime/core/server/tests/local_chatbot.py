"""Rehearse the original Chatbot's caller-owned dialog against the local text sink."""

import argparse
import json
from pathlib import Path
import queue
import subprocess
import tempfile
from uuid import uuid4

from effects_loopback import ROOT, Handler, action, actor, host, loader, request, sink
from product_idea import browser_message, commits, run_browser, since


class DialogConnector(Handler):
    def handle(self):
        self.request.settimeout(6)
        incoming = json.loads(self.rfile.readline(65000))
        responses = self.server.responses.get(timeout=6)
        self.server.calls.put(incoming)
        for frame in iter(lambda: responses.get(timeout=6), None):
            self.part(frame)


def check(binary, root, previous):
    source = ROOT / "row-patterns/samples/local-chatbot.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Untitled Chat")
    database = root / "chat.sqlite"
    operator = root / "o"
    results = []
    dialog_path = "/api/dialog?workload=local-chatbot&verb=send"
    clear_retry = None
    with sink(DialogConnector) as server:
        server.responses = queue.Queue()
        planned_port = 0
        if previous is not None:
            with host(binary, database, server, operator=operator) as (planned_port, _):
                loader.install(operator, "default", "local-chatbot", previous.read_bytes())
                _, writer = actor(planned_port)
                _, outsider = actor(planned_port)
                old = {
                    "id": str(uuid4()), "workload": "local-chatbot", "action": "send",
                    "args": {"text": "Transient before the upgrade"},
                }
                permit = queue.Queue()
                server.responses.put(permit)
                old_receipt = action(planned_port, "/api/event", writer, old)
                prior_effect = old_receipt["effectId"]
                assert server.calls.get(timeout=6) == {
                    "key": prior_effect, "text": old["args"]["text"],
                }
                permit.put({"chunk": "Retained old receipt"})
                permit.put("end")
                permit.put(None)
                with request(planned_port, f"/api/effects/{prior_effect}/stream", writer) as delivered:
                    assert b"event: settled" in delivered.read()
            candidate = root / "local-chatbot.artifact.json"
            candidate.write_bytes(artifact)
            upgraded = json.loads(subprocess.check_output(
                [binary, "--upgrade-workload", database, "local-chatbot", candidate],
                text=True,
            ))
            assert upgraded["addedEvents"] == ["clear"]
            assert upgraded["rewrittenRows"] == 0
        with host(binary, database, server, port=planned_port, operator=operator) as (port, _):
            if previous is None:
                loader.install(operator, "default", "local-chatbot", artifact)
                _, writer = actor(port)
                _, outsider = actor(port)
            else:
                assert action(port, "/api/event", writer, old) == old_receipt
                assert action(port, f"/api/effects/{prior_effect}", writer) == {
                    "kind": "text", "text": "Retained old receipt",
                }
                assert action(port, dialog_path, writer) == {"turns": []}
            invalid = json.loads(artifact)
            region = next(
                node for node in invalid["display"]["template"][0]["children"]
                if isinstance(node, dict) and "effectDialog" in node
            )
            region["prompt"] = "unrelated"
            try:
                loader.install(operator, "default", "unbound-dialog", json.dumps(invalid))
            except ValueError as error:
                assert "unsupported or unbounded bindings" in str(error), error
            else:
                raise AssertionError("The host accepted a dialog with an unbound prompt")
            with run_browser(port, writer, outsider, "local-chatbot.cjs") as browser:
                browser_message(browser, "ready")
                assert server.calls.empty()
                for name, prompt in [
                    ("error", "Summarize the pasted words"),
                    ("stream", "Show a literal tag"),
                    ("clear", "Wait until I clear"),
                ]:
                    start = commits(database)
                    permit = queue.Queue()
                    server.responses.put(permit)
                    print(json.dumps({"name": name, "prompt": prompt}), file=browser.stdin, flush=True)
                    received = server.calls.get(timeout=6)
                    admitted = browser_message(browser, "pending")
                    effect = admitted["receipt"]["effectId"]
                    assert received == {"key": effect, "text": prompt}
                    assert action(port, f"/api/effects/{effect}", writer)["kind"] == "pending"
                    with request(port, f"/api/effects/{effect}/stream", outsider) as denied:
                        assert denied.status == 404
                    assert since(database, start) == 2
                    before_response = commits(database)
                    if name == "stream":
                        permit.put({"chunk": "<b>literal</b>"})
                        first_chunk = browser_message(browser, "chunk")
                        assert since(database, before_response) == 0
                        permit.put({"chunk": " result"})
                        permit.put("end")
                    elif name == "clear":
                        cleared = browser_message(browser, "cleared")
                        clear_retry = (cleared["event"], cleared["receipt"])
                        assert action(port, dialog_path, writer) == {"turns": []}
                        assert since(database, before_response) == 1
                        before_response = commits(database)
                        permit.put({"chunk": "Do not redisplay"})
                        permit.put("end")
                    permit.put(None)
                    with request(port, f"/api/effects/{effect}/stream", writer) as delivered:
                        assert delivered.status == 200
                        frames = delivered.read().split(b"event: settled\ndata: ")
                    assert len(frames) == 2, frames
                    settled = json.loads(frames[1])
                    assert settled["kind"] == ("error" if name == "error" else "text"), settled
                    assert since(database, before_response) == 2
                    if name == "clear":
                        assert action(port, dialog_path, writer) == {"turns": []}
                    print(json.dumps({"settled": True}), file=browser.stdin, flush=True)
                    measure = browser_message(browser, "verified")
                    assert action(port, dialog_path, outsider) == {"turns": []}
                    results.append((admitted["event"], admitted["receipt"], settled))
                    trace = {"turn": name, "terminalCommits": 2}
                    if name == "stream":
                        trace["submitToFirstChunkMs"] = first_chunk["elapsedMs"]
                        trace["chunkDeliveryCommits"] = 0
                    if "elapsedMs" in measure:
                        trace["submitToTerminalVisibleMs"] = measure["elapsedMs"]
                    print(json.dumps(trace))
                browser.stdin.close()
                assert browser.wait(timeout=8) == 0
            permit = queue.Queue()
            server.responses.put(permit)
            later = {
                "id": str(uuid4()), "workload": "local-chatbot", "action": "send",
                "args": {"text": "After Clear"},
            }
            replayable = action(port, "/api/event", writer, later)
            effect = replayable["effectId"]
            assert server.calls.get(timeout=6) == {"key": effect, "text": "After Clear"}
            permit.put({"chunk": "Still here after restart"})
            permit.put("end")
            permit.put(None)
            with request(port, f"/api/effects/{effect}/stream", writer) as delivered:
                assert delivered.status == 200
                assert b"event: settled" in delivered.read()
            expected = {"turns": [{
                "id": effect, "prompt": "After Clear",
                "response": {"kind": "text", "text": "Still here after restart"},
            }]}
            assert clear_retry is not None
            assert action(port, "/api/event", writer, clear_retry[0]) == clear_retry[1]
            assert action(port, dialog_path, writer) == expected
        with host(binary, database, server, operator=operator, port=port) as (port, _):
            for event, receipt, settled in results:
                assert action(port, "/api/event", writer, event) == receipt
                assert action(port, f"/api/effects/{receipt['effectId']}", writer) == settled
            assert action(port, "/api/event", writer, later) == replayable
            assert action(port, dialog_path, writer) == expected
            assert action(port, dialog_path, outsider) == {"turns": []}
            assert server.calls.empty()
            with run_browser(port, writer, outsider, "local-chatbot.cjs") as browser:
                browser_message(browser, "ready")
                print(json.dumps({"reopen": True}), file=browser.stdin, flush=True)
                browser_message(browser, "reopened")
                browser.stdin.close()
                assert browser.wait(timeout=8) == 0
    print("Passed dialog delivery, same-actor tabs, durable clear, restart, and actor isolation")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--previous", type=Path, help="Optional lock-1 transient Chatbot artifact")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="row-dialog-", dir="/tmp") as path:
        check(args.server.resolve(), Path(path), args.previous)
