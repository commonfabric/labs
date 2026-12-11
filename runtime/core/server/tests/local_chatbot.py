"""Rehearse the original Chatbot's caller-owned dialog against the local text sink."""

import argparse
import json
from pathlib import Path
import queue
import subprocess
import tempfile
from uuid import uuid4

from effects_loopback import ROOT, Handler, action, actor, connect, first_frame, host, loader, request, sink
from product_idea import browser_message, commits, run_browser, since


class DialogConnector(Handler):
    def handle(self):
        self.request.settimeout(6)
        incoming = json.loads(self.rfile.readline(65000))
        responses = self.server.responses.get(timeout=6)
        self.server.calls.put(incoming)
        try:
            for frame in iter(lambda: responses.get(timeout=6), None):
                self.part(frame)
        except (BrokenPipeError, ConnectionResetError):
            pass


def compile_dialog():
    source = ROOT / "row-patterns/samples/local-chatbot.tsx"
    return loader.compile_source(source, source.with_suffix(".lock.json"), "Untitled Chat")


def terminal_dialog(port, cookie, effect_id):
    route = "/api/dialog/subscribe?workload=local-chatbot&verb=send"
    with request(port, route, cookie) as feed:
        assert feed.status == 200
        while True:
            view = json.loads(first_frame(feed).removeprefix(b"data: "))
            turn = next(turn for turn in view["turns"] if turn["id"] == effect_id)
            if turn["response"]["kind"] not in ("pending", "stopping"):
                return turn["response"]


def check(binary, root, previous):
    artifact = compile_dialog()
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
                    ("stop", "Stop this dispatched turn"),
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
                    stop_request = {"workload": "local-chatbot", "verb": "send", "id": effect}
                    if name == "stop":
                        action(port, "/api/dialog/stop", outsider, stop_request, status=404)
                        action(port, "/api/dialog/stop", writer, {**stop_request, "verb": "clear"}, status=404)
                        print(json.dumps({"allowStop": True}), file=browser.stdin, flush=True)
                        stopped = browser_message(browser, "stopped")
                        assert stopped["status"] == 200
                    elif name == "stream":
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
                        print(json.dumps({"resumeStop": True}), file=browser.stdin, flush=True)
                        stale = browser_message(browser, "stale-stop")
                        assert stale["status"] == 404
                        assert action(port, f"/api/effects/{effect}", writer)["kind"] == "pending"
                        assert since(database, before_response) == 1
                        before_response = commits(database)
                        permit.put({"chunk": "Do not redisplay"})
                        permit.put("end")
                    permit.put(None)
                    if name == "stop":
                        settled = terminal_dialog(port, writer, effect)
                    else:
                        with request(port, f"/api/effects/{effect}/stream", writer) as delivered:
                            assert delivered.status == 200
                            frames = delivered.read().split(b"event: settled\ndata: ")
                        assert len(frames) == 2, frames
                        settled = json.loads(frames[1])
                    expected_kind = {"error": "error", "stop": "cancelled"}.get(name, "text")
                    assert settled["kind"] == expected_kind, settled
                    assert since(database, before_response) == (3 if name == "stop" else 2)
                    if name == "stop":
                        assert action(port, "/api/dialog/stop", writer, stop_request) == {"cancelled": False}
                    if name == "clear":
                        assert action(port, dialog_path, writer) == {"turns": []}
                    print(json.dumps({"settled": True}), file=browser.stdin, flush=True)
                    measure = browser_message(browser, "verified")
                    assert action(port, dialog_path, outsider) == {"turns": []}
                    results.append((admitted["event"], admitted["receipt"], settled))
                    trace = {"turn": name, "terminalCommits": 2}
                    if name == "stop":
                        trace["cancellationRequestCommits"] = 1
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


def dispatched_unknown(binary, root):
    artifact = compile_dialog()
    database = root / "non-idempotent.sqlite"
    operator = root / "non-idempotent"
    with sink(DialogConnector) as server:
        server.responses = queue.Queue()
        with host(binary, database, server, operator=operator, idempotent=False) as (port, _):
            loader.install(operator, "default", "local-chatbot", artifact)
            _, writer = actor(port)
            _, outsider = actor(port)
            with run_browser(port, writer, outsider, "local-chatbot.cjs") as browser:
                browser_message(browser, "ready")
                permit = queue.Queue()
                server.responses.put(permit)
                print(json.dumps({
                    "name": "stop", "prompt": "A dispatched non-idempotent request",
                    "stopText": "No confirmed response.",
                }), file=browser.stdin, flush=True)
                received = server.calls.get(timeout=6)
                admitted = browser_message(browser, "pending")
                effect = admitted["receipt"]["effectId"]
                assert received["key"] == effect
                print(json.dumps({"allowStop": True}), file=browser.stdin, flush=True)
                assert browser_message(browser, "stopped")["status"] == 200
                permit.put(None)
                assert terminal_dialog(port, writer, effect) == {"kind": "unknown", "text": None}
                print(json.dumps({"settled": True}), file=browser.stdin, flush=True)
                browser_message(browser, "verified")
                browser.stdin.close()
                assert browser.wait(timeout=8) == 0
        with host(binary, database, server, operator=operator, idempotent=False, port=port) as (port, _):
            assert action(port, f"/api/effects/{effect}", writer) == {"kind": "unknown", "text": None}
            assert server.calls.empty()
    print("Dispatched non-idempotent Stop retains unknown through restart")


def queued_stop(binary, root):
    artifact = compile_dialog()
    database = root / "queued-stop.sqlite"
    operator = root / "queued-stop"
    with sink(DialogConnector) as server:
        server.responses = queue.Queue()
        with host(binary, database, server, operator=operator, pause_scheduled=True) as (port, _):
            loader.install(operator, "default", "local-chatbot", artifact)
            _, writer = actor(port)
            event = {
                "id": str(uuid4()), "workload": "local-chatbot", "action": "send",
                "args": {"text": "Stop before opening a socket"},
            }
            effect = action(port, "/api/event", writer, event)["effectId"]
            stop = {"workload": "local-chatbot", "verb": "send", "id": effect}
            assert action(port, "/api/dialog/stop", writer, stop) == {"cancelled": True}
            view = action(port, "/api/dialog?workload=local-chatbot&verb=send", writer)
            assert view["turns"][0]["response"] == {"kind": "stopping"}
            action(port, "/api/event", writer, {
                "id": str(uuid4()), "workload": "local-chatbot", "action": "clear", "args": {},
            })
            assert action(port, "/api/dialog?workload=local-chatbot&verb=send", writer) == {"turns": []}
            assert server.calls.empty()
        with host(binary, database, server, operator=operator, port=port) as (port, _):
            permit = queue.Queue()
            server.responses.put(permit)
            sentinel = {**event, "id": str(uuid4()), "args": {"text": "After Stop then Clear"}}
            fresh = action(port, "/api/event", writer, sentinel)["effectId"]
            assert server.calls.get(timeout=6) == {"key": fresh, "text": "After Stop then Clear"}
            permit.put({"chunk": "Only the new turn reached the connector"})
            permit.put("end")
            permit.put(None)
            assert terminal_dialog(port, writer, fresh)["kind"] == "text"
            assert action(port, f"/api/effects/{effect}", writer) == {"kind": "cancelled", "text": None}
            with connect(database, "ro") as db:
                assert db.execute("SELECT kind FROM crr_effect_response WHERE id=?", (effect,)).fetchone() == ("cancelled",)
            assert server.calls.empty()
    print("Queued Stop before Clear recovers without contacting the sink")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--previous", type=Path, help="Optional lock-1 transient Chatbot artifact")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="row-dialog-", dir="/tmp") as path:
        check(args.server.resolve(), Path(path), args.previous)
        dispatched_unknown(args.server.resolve(), Path(path))
        queued_stop(args.server.resolve(), Path(path))
