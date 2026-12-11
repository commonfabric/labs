"""Run the original ProductIdea assertions using the compiled local effect connector."""

import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import queue
import selectors
import struct
import subprocess
import tempfile
import time

from effects_loopback import Handler, ROOT, action, actor, connect, host, loader, request as http_request, sink


class RecordConnector(Handler):
    def handle(self):
        self.request.settimeout(6)
        request = json.loads(self.rfile.readline(65000))
        release = self.server.responses.get(timeout=6)
        self.server.calls.put(request)
        frame = release.get(timeout=6)
        self.part(frame)


def commits(database):
    """Count commit markers in a single generation of this small test WAL."""
    wal = database.with_name(database.name + "-wal").read_bytes()
    pagesize, = struct.unpack_from(">I", wal, 8)
    assert pagesize >= 512 and len(wal) < 4 * 1024 * 1024
    stride = 24 + pagesize
    count = 0
    for offset in range(32, len(wal) - stride + 1, stride):
        if wal[offset + 8:offset + 16] != wal[16:24]:
            break
        count += struct.unpack_from(">I", wal, offset + 4)[0] != 0
    return (wal[16:24], count)


def since(database, earlier):
    salt, current = commits(database)
    assert salt == earlier[0], "WAL generation changed during measurement"
    return current - earlier[1]


def browser_message(browser, kind):
    with selectors.DefaultSelector() as pending:
        pending.register(browser.stdout, selectors.EVENT_READ)
        assert pending.select(timeout=10), f"Browser did not report {kind}"
    message = json.loads(browser.stdout.readline())
    assert message["kind"] == kind, message
    return message


@contextmanager
def run_browser(port, writer, outsider, script="product-idea.cjs"):
    with subprocess.Popen(
        ["node", f"runtime/row-client/test/{script}", f"http://127.0.0.1:{port}"],
        cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
    ) as browser:
        try:
            print(json.dumps({"writer": writer, "outsider": outsider}), file=browser.stdin, flush=True)
            yield browser
        finally:
            if browser.poll() is None:
                browser.terminate()


def check(binary, root):
    source = ROOT / "row-patterns/samples/product-idea.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "GenerateObject Error Handling Test")
    plan = json.loads(artifact)["plan"]
    product_contract = {"name": "string", "description": "string", "price": "number"}
    product_instruction = plan["events"]["generate"][-1]
    assert product_instruction["sink"] == "loopback-typed-record"
    assert product_instruction["response"] == product_contract
    availability = ROOT / "base/pattern-compiler/test/fixtures/availability-effect.tsx"
    availability_artifact = loader.compile_source(
        availability, availability.with_suffix(".lock.json"), "Availability fixture"
    )
    availability_contract = {"available": "boolean", "fraction": "number"}
    assert json.loads(availability_artifact)["plan"]["events"]["check"][-1][
        "response"
    ] == availability_contract
    database = root / "product.sqlite"
    operator = root / "o"
    writer_receipts = []
    rows = []
    with sink(RecordConnector) as server:
        server.responses = queue.Queue()
        with host(binary, database, server, operator=operator) as (port, _):
            loader.install(operator, "default", "product-idea", artifact)
            loader.install(operator, "default", "availability", availability_artifact)
            invalid = json.loads(artifact)
            product = next(
                node for node in invalid["display"]["template"][0]["children"]
                if isinstance(node, dict) and "effectRecord" in node
            )
            product["children"] = [{"recordField": "undeclared"}]
            try:
                loader.install(operator, "default", "invalid-product", json.dumps(invalid))
            except ValueError as error:
                assert "unsupported or unbounded bindings" in str(error), error
            else:
                raise AssertionError("The host accepted an undeclared effect projection")
            _, writer = actor(port)
            _, outsider = actor(port)
            with run_browser(port, writer, outsider) as browser:
                browser_message(browser, "ready")
                assert server.calls.empty()
                for prompt, frame, kind in [
                    ("a self-watering plant pot", {"record": {
                        "name": "AquaPot", "description": "A pot that waters the plant from a hidden reservoir.",
                        "price": 25,
                    }}, "record"),
                    ("a lamp that reads aloud", {"unavailable": True}, "error"),
                    ("a malformed fixture", {"record": {
                        "name": "Fake", "description": "Do not display", "price": "25",
                    }}, "error"),
                ]:
                    start = commits(database)
                    permit = queue.Queue()
                    server.responses.put(permit)
                    print(json.dumps({"prompt": prompt}), file=browser.stdin, flush=True)
                    request = server.calls.get(timeout=6)
                    pending = browser_message(browser, "pending")
                    effect_id = pending["receipt"]["effectId"]
                    assert request == {
                        "key": effect_id, "text": prompt, "response": "typed-record",
                        "fields": product_contract,
                    }
                    assert action(port, f"/api/effects/{effect_id}", writer)["kind"] == "pending"
                    action(port, f"/api/effects/{effect_id}", outsider, status=404)
                    with http_request(port, f"/api/effects/{effect_id}/stream", outsider) as denied:
                        assert denied.status == 404
                    assert since(database, start) == 2
                    before_response = commits(database)
                    released = time.monotonic()
                    permit.put(frame)
                    visible = browser_message(browser, "visible")
                    release_to_visible_ms = (time.monotonic() - released) * 1000
                    response = action(port, f"/api/effects/{effect_id}", writer)
                    assert response["kind"] == kind
                    if kind == "record":
                        assert response["value"] == frame["record"]
                    else:
                        assert response["text"] is None
                    assert since(database, before_response) == 2
                    assert since(database, start) == 4
                    writer_receipts.append((pending["event"], pending["receipt"], response))
                    rows.append({
                        "response": kind, "submitToPendingMs": round(visible["pendingMs"], 2),
                        "submitToVisibleMs": round(visible["resultMs"], 2),
                        "releaseToBrowserNoticeMs": round(release_to_visible_ms, 2),
                        "admissionAndReservationCommits": 2,
                        "terminalRecordAndPublishCommits": 2,
                    })
                permit = queue.Queue()
                server.responses.put(permit)
                print(json.dumps({"availability": True}), file=browser.stdin, flush=True)
                request = server.calls.get(timeout=6)
                admitted = browser_message(browser, "availability-admitted")
                effect_id = admitted["receipt"]["effectId"]
                assert request == {
                    "key": effect_id, "text": "availability sample", "response": "typed-record",
                    "fields": availability_contract,
                }
                second_shape = {"available": True, "fraction": 0.4}
                permit.put({"record": second_shape})
                browser_message(browser, "availability-visible")
                response = action(port, f"/api/effects/{effect_id}", writer)
                assert response == {"kind": "record", "value": second_shape}
                writer_receipts.append((admitted["event"], admitted["receipt"], response))
                browser.stdin.close()
                assert browser.wait(timeout=8) == 0
            with connect(database, "ro") as db:
                assert db.execute("SELECT count(*) FROM crr_effect_response").fetchone() == (4,)
                assert db.execute("SELECT count(*) FROM crr_outbox WHERE payload IS NOT NULL").fetchone() == (0,)
        with host(binary, database, server, operator=operator, port=port) as (port, _):
            for event, receipt, response in writer_receipts:
                assert action(port, "/api/event", writer, event) == receipt
                assert action(port, f"/api/effects/{receipt['effectId']}", writer) == response
            assert server.calls.empty()
    print(json.dumps({"fixture": "product-idea", "runs": rows}, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="row-product-", dir="/tmp") as directory:
        check(args.server.resolve(), Path(directory))
