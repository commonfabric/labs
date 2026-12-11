"""Exercise the installed text capability with a socket sink the test controls."""

import argparse
from contextlib import contextmanager
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import queue
import selectors
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, connect, restore
from installed_pattern import ROOT, loader


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        self.request.settimeout(6)
        request = json.loads(self.rfile.readline(65000))
        with self.server.guard:
            first = request["key"] not in self.server.received
            self.server.received.add(request["key"])
        self.server.calls.put(request)
        text = request["text"]
        try:
            if request.get("response") == "tool":
                if text in ("held tool", "cancel tool") and first and not self.server.release.wait(6):
                    return
                handle = "outside-table" if text == "unknown tool" else request["handle"]
                args = {"text": "label from connector", "approved": text != "verb refuses"}
                if text == "wrong tool arg":
                    args["approved"] = "true"
                elif text == "extra tool arg":
                    args["scope"] = "forbidden"
                self.part({"tool": {"handle": handle, "arguments": args}})
                return
            if request.get("response") == "record":
                if text == "held record" and first and not self.server.release.wait(6):
                    return
                if text == "wrong type":
                    self.part({"record": {"answer": "unsafe", "count": "3"}})
                elif text == "extra field":
                    self.part({"record": {"answer": "unsafe", "count": 3, "extra": True}})
                elif text == "text frame":
                    self.part({"chunk": "unsafe"})
                elif text == "overflow":
                    self.part({"record": {"answer": "unsafe", "count": 2**32}})
                elif text == "oversize":
                    self.part({"record": {"answer": "x" * (32 * 1024), "count": 1}})
                else:
                    self.part({"record": {"answer": "echo:" + text, "count": len(text)}})
                return
            if text == "authored stream":
                self.part({"chunk": "<b>literal</b>"})
                if not self.server.release.wait(6):
                    return
                self.part({"chunk": " settled"})
            elif text == "authored revoke":
                self.part({"chunk": "first"})
                if not self.server.release_revocation.wait(6):
                    return
                self.part({"chunk": " confidential after revocation"})
            elif text == "stream 500":
                self.part({"chunk": "<p>0</p>"})
                if not self.server.resume_chunks.wait(6):
                    return
                for number in range(1, 500):
                    self.part({"chunk": f"<p>{number}</p>"})
                if not self.server.release.wait(6):
                    return
            elif text in ("stream", "cancel-active", "held") and first:
                self.part({"chunk": "first"})
                if not self.server.release.wait(6):
                    return
                self.part({"chunk": "second"})
            elif text == "late":
                if not self.server.release.wait(6):
                    return
                self.part({"chunk": "late answer"})
            elif text == "broken":
                self.part({"unrecognized": True})
                return
            else:
                self.part({"chunk": "echo:" + text})
            self.part("end")
        except (BrokenPipeError, ConnectionResetError):
            pass

    def part(self, value):
        self.wfile.write(json.dumps(value).encode() + b"\n")
        self.wfile.flush()


@contextmanager
def sink(handler=Handler):
    class Sink(socketserver.ThreadingTCPServer):
        daemon_threads = True

    with Sink(("127.0.0.1", 0), handler) as server:
        server.calls = queue.Queue()
        server.received = set()
        server.guard = threading.Lock()
        server.release = threading.Event()
        server.resume_chunks = threading.Event()
        server.release_revocation = threading.Event()
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield server
        finally:
            server.release.set()
            server.resume_chunks.set()
            server.release_revocation.set()
            server.shutdown()
            worker.join(timeout=5)


@contextmanager
def host(binary, db, server, *, idempotent=True, protected=False, port=0,
         operator=None, pause_scheduled=False, tool=None, embedding=None):
    endpoint = "%s:%s" % server.server_address
    config = {"endpoint": endpoint, "idempotent": idempotent, "protected_ceiling": protected,
              "pause_scheduled": pause_scheduled}
    if tool is not None:
        config["tool"] = tool
    if embedding is not None:
        config["embedding"] = embedding
    args = [binary, db, str(port)]
    if operator is not None:
        args.extend(["--operator-dir", operator])
    with subprocess.Popen(
        args, stdout=subprocess.PIPE, text=True,
        env={**os.environ, "CF_ROW_LOOPBACK_EFFECT_FIXTURE": json.dumps(config)},
    ) as process:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                assert selector.select(timeout=10), "Effect server failed to start"
            line = process.stdout.readline()
            prefix = "Compiled row server listening on http://127.0.0.1:"
            assert line.startswith(prefix), line
            yield int(line[len(prefix):].rstrip("/\n")), process
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


@contextmanager
def request(port, path, cookie=None, payload=None):
    connection = HTTPConnection("127.0.0.1", port, timeout=8)
    try:
        reply = json.dumps(payload) if payload is not None else None
        headers = {"Content-Type": "application/json"}
        if cookie:
            headers["Cookie"] = cookie
        connection.request("POST" if payload is not None else "GET", path, reply, headers)
        yield connection.getresponse()
    finally:
        connection.close()


def action(port, path, cookie=None, payload=None, status=200):
    with request(port, path, cookie, payload) as reply:
        data = json.loads(reply.read())
        assert reply.status == status, (path, reply.status, data)
        return data


def actor(port):
    with request(port, "/api/session") as reply:
        assert reply.status == 200
        return json.loads(reply.read())["actor"]["id"], reply.getheader("Set-Cookie").split(";")[0]


def enqueue(port, cookie, text, handler="public_echo", status=200, event_id=None):
    return action(port, "/api/effects", cookie, {
        "event_id": event_id or str(uuid.uuid4()), "handler": handler,
        "text": text, "ttl_seconds": 60,
    }, status=status)


def effect_path(request_id, action_name=None):
    return f"/api/effects/{request_id}" + (f"/{action_name}" if action_name else "")


def dispatch(port, cookie, effect_id):
    return request(port, effect_path(effect_id, "dispatch"), cookie, {})


def first_frame(http_reply):
    lines = []
    while True:
        line = http_reply.readline()
        assert line, lines
        if line in (b"\n", b"\r\n"):
            return b"".join(lines)
        lines.append(line)


def basic(binary, root):
    with sink() as server:
        database = root / "effects.sqlite"
        with host(binary, database, server) as (port, _):
            _, cookie = actor(port)
            _, other_cookie = actor(port)
            enqueue(port, cookie, "secret", "protected_echo", status=422)
            immediate = enqueue(port, cookie, "immediate")["id"]
            with dispatch(port, cookie, immediate) as reply:
                assert reply.status == 200
                payload = reply.read()
                assert b"event: chunk" in payload and b"echo:immediate" in payload and b"event: finished" in payload
            assert server.calls.get(timeout=3)["key"] == immediate
            assert action(port, effect_path(immediate), cookie) == {"kind":"text","text":"echo:immediate"}
            with connect(database, "ro") as conn:
                assert conn.execute("SELECT payload FROM crr_outbox WHERE id=?", [immediate]).fetchone() == (None,)
            action(port, effect_path(immediate), other_cookie, status=404)
            assert action(port, effect_path(immediate, "cancel"), cookie, {}) == {"cancelled": False}

            late = enqueue(port, cookie, "late")["id"]
            with dispatch(port, cookie, late) as reply:
                assert server.calls.get(timeout=3)["key"] == late
                assert action(port, effect_path(late), cookie)["kind"] == "pending"
                server.release.set()
                assert b"late answer" in reply.read()
            assert action(port, effect_path(late), cookie)["text"] == "late answer"
            server.release.clear()

            streamed = enqueue(port, cookie, "stream")["id"]
            with dispatch(port, cookie, streamed) as reply:
                assert reply.status == 200
                assert b'first' in first_frame(reply)
                assert server.calls.get(timeout=3)["key"] == streamed
                assert action(port, effect_path(streamed), cookie) == {"kind":"pending"}
                server.release.set()
                assert b"second" in reply.read()
            assert action(port, effect_path(streamed), cookie) == {"kind":"text","text":"firstsecond"}
            server.release.clear()

            pending_cancel = enqueue(port, cookie, "never-send")["id"]
            assert action(port, effect_path(pending_cancel, "cancel"), cookie, {})["cancelled"]
            action(port, effect_path(pending_cancel, "dispatch"), cookie, {}, status=422)
            assert action(port, effect_path(pending_cancel), cookie)["kind"] == "cancelled"

            active = enqueue(port, cookie, "cancel-active")["id"]
            with dispatch(port, cookie, active) as reply:
                assert b"first" in first_frame(reply)
                assert server.calls.get(timeout=3)["key"] == active
                assert action(port, effect_path(active, "cancel"), cookie, {})["cancelled"]
                assert b"event: finished" in reply.read()
            assert action(port, effect_path(active), cookie)["kind"] == "cancelled"
            assert server.calls.empty()
            server.release.set()

            broken = enqueue(port, cookie, "broken")["id"]
            with dispatch(port, cookie, broken) as reply:
                assert b"event: finished" in reply.read()
            assert server.calls.get(timeout=3)["key"] == broken
            assert action(port, effect_path(broken), cookie)["kind"] == "error"

            actor_id, victim = actor(port)
            revoked = enqueue(port, victim, "authority changed")["id"]
            expired = enqueue(port, cookie, "expired")["id"]
            with connect(database, "rw") as conn, conn:
                conn.execute("INSERT INTO session_observers VALUES (?)", [actor_id])
                conn.execute("UPDATE crr_outbox SET expires=0 WHERE id=?", [expired])
            action(port, effect_path(revoked, "dispatch"), victim, {}, status=422)
            action(port, effect_path(expired, "dispatch"), cookie, {}, status=422)
            assert action(port, effect_path(revoked), victim)["kind"] == "error"
            assert action(port, effect_path(expired), cookie)["kind"] == "error"
            assert server.calls.empty()


def tightened_ceiling(binary, root):
    with sink() as server:
        db = root / "tighten.sqlite"
        with host(binary, db, server, protected=True) as (port, _):
            _, cookie = actor(port)
            private = enqueue(port, cookie, "protected fixture text", "protected_echo")["id"]
            action(port, effect_path(private), cookie, status=404)
            assert server.calls.empty()
        with host(binary, db, server, port=port) as (port, _):
            action(port, effect_path(private, "dispatch"), cookie, {}, status=422)
            action(port, effect_path(private), cookie, status=404)
            assert server.calls.empty()


def crash_restore(binary, root, idempotent):
    with sink() as server:
        db = root / f"crash-{idempotent}.sqlite"
        snapshot = root / f"snapshot-{idempotent}.sqlite"
        with host(binary, db, server, idempotent=idempotent) as (port, process):
            _, cookie = actor(port)
            retry = str(uuid.uuid4())
            backup(db, snapshot, binary=binary)
            queued = enqueue(port, cookie, "held", event_id=retry)["id"]
            with dispatch(port, cookie, queued) as reply:
                assert b"first" in first_frame(reply)
                request = server.calls.get(timeout=3)
                assert request["key"] == queued
                process.kill()
                process.wait(timeout=5)
        server.release.set()
        restore(snapshot, db, binary=binary)
        with host(binary, db, server, port=port, idempotent=idempotent) as (port, _):
            assert enqueue(port, cookie, "held", event_id=retry)["id"] == queued
            with dispatch(port, cookie, queued) as reply:
                assert reply.status == 200
                reply.read()
            if idempotent:
                assert server.calls.get(timeout=3) == request
                assert action(port, effect_path(queued), cookie) == {"kind":"text","text":"echo:held"}
            else:
                assert server.calls.empty()
                assert action(port, effect_path(queued), cookie) == {"kind":"unknown","text":None}
            assert len(server.received) == 1
        restore(snapshot, db, binary=binary)
        with host(binary, db, server, port=port, idempotent=idempotent) as (port, _):
            kind = "text" if idempotent else "unknown"
            assert action(port, effect_path(queued), cookie)["kind"] == kind
            action(port, effect_path(queued, "dispatch"), cookie, {})
            assert server.calls.empty()


def stopped_restore(binary, root):
    with sink() as server:
        db = root / "stop.sqlite"
        snapshot = root / "before-stop.sqlite"
        with host(binary, db, server, idempotent=False) as (port, _):
            _, cookie = actor(port)
            victim, other = actor(port)
            pending = enqueue(port, cookie, "cancel after snapshot")["id"]
            refused = enqueue(port, other, "rejected after snapshot")["id"]
            backup(db, snapshot, binary=binary)
            late = enqueue(port, cookie, "new cancellation")["id"]
            for item in (pending, late):
                assert action(port, effect_path(item, "cancel"), cookie, {})["cancelled"]
            with connect(db, "rw") as conn, conn:
                conn.execute("INSERT INTO session_observers VALUES (?)", [victim])
            action(port, effect_path(refused, "dispatch"), other, {}, status=422)
            uncertain = enqueue(port, cookie, "broken")["id"]
            with dispatch(port, cookie, uncertain) as reply:
                assert b"event: finished" in reply.read()
            assert server.calls.get(timeout=3)["key"] == uncertain
            assert action(port, effect_path(uncertain), cookie)["kind"] == "unknown"
        for _ in range(2):
            restore(snapshot, db, binary=binary)
            with host(binary, db, server, port=port, idempotent=False):
                for item in (pending, late):
                    assert action(port, effect_path(item), cookie)["kind"] == "cancelled"
                    with dispatch(port, cookie, item) as reply:
                        assert reply.status in (200, 422)
                assert action(port, effect_path(refused), other)["kind"] == "error"
                action(port, effect_path(refused, "dispatch"), other, {})
                assert action(port, effect_path(uncertain), cookie)["kind"] == "unknown"
                assert server.calls.empty()


def terminal(port, cookie, effect_id):
    deadline = time.monotonic() + 6
    while True:
        result = action(port, effect_path(effect_id), cookie)
        if result["kind"] != "pending":
            return result
        if time.monotonic() >= deadline:
            raise AssertionError("Scheduled effect did not finish")
        time.sleep(0.02)


def scheduled(binary, root, idempotent):
    fixture = ROOT / "base/pattern-compiler/test/fixtures/loopback-effect.tsx"
    lock = fixture.with_suffix(".lock.json")
    artifact = loader.compile_source(fixture, lock, "Local Loopback Fixture")
    database = root / ("scheduled-idem.sqlite" if idempotent else "scheduled-once.sqlite")
    snapshot = root / ("before-idem.sqlite" if idempotent else "before-once.sqlite")
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-effect-op-") as path, sink() as server:
        operator = Path(path)
        with host(binary, database, server, operator=operator, pause_scheduled=True,
                  idempotent=idempotent) as (port, process):
            invalid = json.loads(artifact)
            invalid["plan"]["events"]["send"][-1]["site"] = "0" * 64
            try:
                loader.install(operator, "default", "wrong-site", json.dumps(invalid))
                raise AssertionError("A mismatched scheduled effect site installed")
            except ValueError as error:
                assert "locked exports and sites" in str(error), error
            installed = loader.install(operator, "default", "loopback-effect", artifact)
            assert installed["installed"]
            _, cookie = actor(port)
            backup(database, snapshot, binary=binary)
            send = {
                "id": str(uuid.uuid4()), "workload": "loopback-effect", "action": "send",
                "args": {"text": "  held  "},
            }
            refused = {**send, "id": str(uuid.uuid4()), "args": {"text": " "}}
            action(port, "/api/event", cookie, refused, status=422)
            receipt = action(port, "/api/event", cookie, send)
            effect_id = receipt["effectId"]
            assert effect_id.startswith("cfrow1:")
            assert action(port, "/api/event", cookie, send) == receipt
            assert server.calls.empty()
            with connect(database, "ro") as db:
                assert db.execute("SELECT COUNT(*) FROM row_values WHERE workload='loopback-effect'").fetchone() == (1,)
                assert db.execute("SELECT id,done FROM crr_scheduled_effect").fetchone() == (effect_id, 0)
                assert db.execute("SELECT COUNT(*) FROM crr_effect_attempt").fetchone() == (0,)
            process.kill()
            process.wait(timeout=5)
        with host(binary, database, server, operator=operator,
                  idempotent=idempotent, port=port) as (_, process):
            first = server.calls.get(timeout=6)
            assert first == {"key": effect_id, "text": "held"}, first
            with connect(database, "ro") as db:
                assert db.execute("SELECT id FROM crr_effect_attempt").fetchone() == (effect_id,)
            process.kill()
            process.wait(timeout=5)
            server.release.set()
        with host(binary, database, server, operator=operator,
                  idempotent=idempotent, port=port):
            if idempotent:
                assert server.calls.get(timeout=6) == first
                assert terminal(port, cookie, effect_id) == {"kind":"text","text":"echo:held"}
            else:
                assert terminal(port, cookie, effect_id) == {"kind":"unknown","text":None}
                assert server.calls.empty()
            assert action(port, "/api/event", cookie, send) == receipt
            with connect(database, "ro") as db:
                assert db.execute("SELECT id,done FROM crr_scheduled_effect").fetchone() == (effect_id, 1)
                assert db.execute("SELECT COUNT(*) FROM crr_effect_response").fetchone() == (1,)
            assert len(server.received) == 1
        restore(snapshot, database, binary=binary)
        with host(binary, database, server, operator=operator, idempotent=idempotent, port=port):
            assert terminal(port, cookie, effect_id)["kind"] == ("text" if idempotent else "unknown")
            with connect(database, "ro") as db:
                assert db.execute("SELECT id,done FROM crr_scheduled_effect").fetchone() == (effect_id, 1)
            restored_replay = action(port, "/api/event", cookie, send)
            assert restored_replay["effectId"] == effect_id
            assert server.calls.empty()

def scheduled_record(binary, root):
    fixture = ROOT / "base/pattern-compiler/test/fixtures/loopback-effect.tsx"
    source = root / "record-fixture.tsx"
    source.write_text(
        fixture.read_text().replace("scheduleLoopback", "scheduleLoopbackRecord")
        .replace("  effectText,\n", "")
        .replace('      <p aria-label="Loopback response" role="status">\n'
                 '        {effectText(verbs.send)}\n      </p>\n', "")
    )
    lock = source.with_suffix(".lock.json")
    lock_data = json.loads(fixture.with_suffix(".lock.json").read_text())
    lock_data["declarations"][0]["path"] = ["effect", "send", "loopback-record"]
    lock.write_text(json.dumps(lock_data))
    artifact = loader.compile_source(source, lock, "Typed record fixture")
    assert json.loads(artifact)["plan"]["events"]["send"][-1]["sink"] == "loopback-record"
    database = root / "scheduled-record.sqlite"
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-record-op-") as path, sink() as server:
        operator = Path(path)
        with host(binary, database, server, operator=operator) as (port, process):
            loader.install(operator, "default", "record-effect", artifact)
            _, cookie = actor(port)
            event = {"id": str(uuid.uuid4()), "workload": "record-effect", "action": "send",
                     "args": {"text": "  held record  "}}
            receipt = action(port, "/api/event", cookie, event)
            key = receipt["effectId"]
            first = server.calls.get(timeout=6)
            assert first == {"key": key, "text": "held record", "response": "record"}
            assert action(port, "/api/event", cookie, event) == receipt
            with connect(database, "ro") as db:
                assert db.execute("SELECT sink FROM crr_outbox WHERE id=?", (key,)).fetchone() == ("loopback-record/v1",)
                assert db.execute("SELECT count(*) FROM crr_effect_attempt WHERE id=?", (key,)).fetchone() == (1,)
            process.kill()
            process.wait(timeout=5)
            server.release.set()
        with host(binary, database, server, operator=operator, port=port):
            assert server.calls.get(timeout=6) == first
            wanted = {"kind": "record", "value": {"answer": "echo:held record", "count": 11}}
            assert terminal(port, cookie, key) == wanted
            assert action(port, "/api/event", cookie, event) == receipt
            _, other = actor(port)
            action(port, effect_path(key), other, status=404)
            failures = []
            for text in ("wrong type", "extra field", "text frame", "overflow", "oversize"):
                entry = {**event, "id": str(uuid.uuid4()), "args": {"text": text}}
                refused = action(port, "/api/event", cookie, entry)
                failed = refused["effectId"]
                assert server.calls.get(timeout=6)["key"] == failed
                assert terminal(port, cookie, failed) == {"kind": "error", "text": None}
                assert action(port, "/api/event", cookie, entry) == refused
                failures.append(failed)
            with connect(database, "ro") as db:
                assert db.execute(
                    "SELECT count(*) FROM row_values WHERE workload='record-effect'"
                ).fetchone() == (1 + len(failures),)
                assert db.execute("SELECT kind,body FROM crr_effect_response WHERE id=?", (key,)).fetchone()[0] == "record"
                for failed in failures:
                    assert db.execute("SELECT kind,body FROM crr_effect_response WHERE id=?", (failed,)).fetchone() == ("error", None)
        with host(binary, database, server, operator=operator, port=port):
            assert action(port, effect_path(key), cookie) == wanted
            assert all(action(port, effect_path(item), cookie) == {"kind": "error", "text": None} for item in failures)
            assert server.calls.empty()
    print("Typed loopback record: durable result and five refused shapes with no value")


def tool_confirmation(binary, root):
    source = ROOT / "base/pattern-compiler/test/fixtures/loopback-tool.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Caller-confirmed tool")
    database = root / "scheduled-tool.sqlite"
    before_confirmation = root / "tool-before-confirmation.sqlite"
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-tool-op-") as path, sink() as server:
        operator = Path(path)
        with host(binary, database, server, operator=operator) as (port, _):
            digest = loader.install(operator, "default", "loopback-tool", artifact)["digest"]
            owner, cookie = actor(port)
            _, outside = actor(port)
            unbound = {"id": str(uuid.uuid4()), "workload": "loopback-tool", "action": "ask",
                       "args": {"text": "No ambient tool"}}
            action(port, "/api/event", cookie, unbound, status=422)
            assert server.calls.empty()
            with connect(database, "ro") as db:
                assert db.execute("SELECT count(*) FROM crr_outbox").fetchone() == (0,)
        spec = {"handle": "record-label", "workload": "loopback-tool", "digest": digest,
                "proposer": "ask", "action": "write"}

        def ask(text):
            event = {"id": str(uuid.uuid4()), "workload": "loopback-tool", "action": "ask",
                     "args": {"text": text}}
            receipt = action(port, "/api/event", cookie, event)
            return event, receipt

        def confirm(effect, *, who=cookie, status=200):
            return action(port, effect_path(effect, "confirm-tool"), who, {}, status=status)

        def count():
            return action(port, "/api/view?workload=loopback-tool", cookie)["view"]["count"]

        with host(binary, database, server, operator=operator, port=port, tool=spec) as (_, child):
            event, receipt = ask("held tool")
            key = receipt["effectId"]
            first = server.calls.get(timeout=6)
            assert first == {"key": key, "text": "held tool", "response": "tool", "handle": "record-label"}
            confirm(key, status=409)
            assert count() == 0
            child.kill()
            child.wait(timeout=5)
            server.release.set()
        with host(binary, database, server, operator=operator, port=port, tool=spec):
            assert server.calls.get(timeout=6) == first
            proposal = terminal(port, cookie, key)
            assert proposal == {"kind": "record", "value": {
                "handle": "record-label", "arguments": {"text": "label from connector", "approved": True},
            }}
            assert count() == 0
            confirm(key, who=outside, status=404)
            backup(database, before_confirmation, binary=binary)
            applied = confirm(key)
            assert applied["ok"] and count() == 1
            with connect(database, "ro") as db:
                body, = db.execute(
                    "SELECT body FROM row_values WHERE workload='loopback-tool' AND relation='marks'"
                ).fetchone()
                assert json.loads(body) == {"text": "label from connector"}
                ingress, = db.execute("SELECT ingress FROM crr_local_tool_receipts WHERE id=?", (key,)).fetchone()
                assert db.execute(
                    """SELECT count(*) FROM event_batches b JOIN json_each(b.events) e
                       WHERE b.workload='loopback-tool' AND e.value=?""",
                    (str(int.from_bytes(ingress, "big")),),
                ).fetchone() == (1,)
            assert confirm(key) == applied
            assert action(port, "/api/event", cookie, event) == receipt

            for text in ("unknown tool", "wrong tool arg", "extra tool arg", "verb refuses"):
                _, candidate = ask(text)
                bad = candidate["effectId"]
                assert server.calls.get(timeout=6)["key"] == bad
                assert terminal(port, cookie, bad)["kind"] == "record"
                failure = confirm(bad, status=422)
                if text == "verb refuses":
                    assert failure["error"]["code"] == "refused"
                    assert confirm(bad, status=422) == failure
                assert count() == 1

            server.release.clear()
            _, candidate = ask("cancel tool")
            cancelled = candidate["effectId"]
            assert server.calls.get(timeout=6)["key"] == cancelled
            assert action(port, effect_path(cancelled, "cancel"), cookie, {}) == {"cancelled": True}
            server.release.set()
            assert terminal(port, cookie, cancelled)["kind"] == "cancelled"
            confirm(cancelled, status=404)
            assert count() == 1
        with host(binary, database, server, operator=operator, port=port, tool={**spec, "handle": "replacement"}):
            confirm(key, status=404)
            assert count() == 1 and server.calls.empty()
        with host(binary, database, server, operator=operator, port=port, tool=spec):
            assert confirm(key) == applied and count() == 1
            with connect(database, "rw") as db:
                assert db.execute("SELECT count(*) FROM crr_local_tool_receipts").fetchone() == (2,)
                db.execute("INSERT INTO session_observers VALUES(?)", (owner,))
                db.commit()
            confirm(key, status=403)
            assert server.calls.empty()
        restore(before_confirmation, database, binary=binary)
        with host(binary, database, server, operator=operator, port=port, tool=spec):
            assert count() == 0
            confirm(key, status=404)
            assert server.calls.empty()
    print("Caller-confirmed tool: restart, ordinary commit, exact retry, restore fence, input and authority refusals, cancellation")


def scheduled_rechecks(binary, root):
    fixture = ROOT / "base/pattern-compiler/test/fixtures/loopback-effect.tsx"
    artifact = loader.compile_source(fixture, fixture.with_suffix(".lock.json"), "Local Loopback Fixture")
    for constraint in ("viewer-role", "endpoint"):
        database = root / f"scheduled-{constraint}.sqlite"
        with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-effect-op-") as path, sink() as server, sink() as other:
            operator = Path(path)
            with host(binary, database, server, operator=operator, pause_scheduled=True) as (port, _):
                loader.install(operator, "default", "loopback-effect", artifact)
                owner, cookie = actor(port)
                receipt = action(port, "/api/event", cookie, {
                    "id": str(uuid.uuid4()), "workload": "loopback-effect", "action": "send",
                    "args": {"text": "Call only under the committed binding"},
                })
            if constraint == "viewer-role":
                with connect(database, "rw") as db:
                    db.execute("INSERT INTO session_observers VALUES(?)", (owner,))
                    db.commit()
            destination = other if constraint == "endpoint" else server
            with host(binary, database, destination, port=port):
                assert terminal(port, cookie, receipt["effectId"]) == {"kind":"error","text":None}
                assert server.calls.empty() and other.calls.empty()



def scheduled_egress_contention(binary, root):
    fixture = ROOT / "base/pattern-compiler/test/fixtures/loopback-effect.tsx"
    artifact = loader.compile_source(fixture, fixture.with_suffix(".lock.json"), "Local Loopback Fixture")
    database = root / "scheduled-contention.sqlite"
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-effect-op-") as path, sink() as server:
        operator = Path(path)
        with host(binary, database, server, operator=operator) as (port, _):
            loader.install(operator, "default", "loopback-effect", artifact)
            _, cookie = actor(port)
            receipt = action(port, "/api/event", cookie, {
                "id": str(uuid.uuid4()), "workload": "loopback-effect", "action": "send",
                "args": {"text": "held"},
            })
            effect_id = receipt["effectId"]
            assert server.calls.get(timeout=6) == {"key":effect_id, "text":"held"}
            with connect(database, "rw") as db:
                db.execute("BEGIN IMMEDIATE")
                server.release.set()
                # Hold the primary write lock beyond the server's busy timeout.
                time.sleep(5.8)
                db.rollback()
            assert terminal(port, cookie, effect_id) == {"kind":"text", "text":"firstsecond"}
            assert server.calls.empty(), "Persisting the connector response sent it twice"

def subscribed_chunks(binary, root):
    source = ROOT / "base/pattern-compiler/test/fixtures/loopback-effect.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Stream fixture")
    database = root / "subscribed.sqlite"
    with tempfile.TemporaryDirectory(prefix="row-effects-stream-") as path, sink() as server:
        operator = Path(path)
        with host(binary, database, server, operator=operator) as (port, _):
            loader.install(operator, "default", "loopback-effect", artifact)
            _, cookie = actor(port)
            _, other_cookie = actor(port)
            event = {
                "id": str(uuid.uuid4()), "workload": "loopback-effect",
                "action": "send", "args": {"text": "stream 500"},
            }
            receipt = action(port, "/api/event", cookie, event)
            effect_id = receipt["effectId"]
            path = effect_path(effect_id, "stream")
            assert server.calls.get(timeout=3)["key"] == effect_id
            with request(port, path, other_cookie) as denied:
                assert denied.status == 404 and b"<p>" not in denied.read()
            with connect(database, "ro") as db, request(port, path, cookie) as first:
                assert first.status == 200
                before = db.execute("PRAGMA data_version").fetchone()
                expected = [f"<p>{number}</p>" for number in range(500)]
                assert first_frame(first) == b'event: chunk\ndata: "<p>0</p>"\n'
                # The connector holds the next part until the late consumer has
                # received the first one from the same attempt's memory.
                with request(port, path, cookie) as late:
                    assert first_frame(late) == b'event: chunk\ndata: "<p>0</p>"\n'
                server.resume_chunks.set()
                for part in expected[1:]:
                    assert first_frame(first) == b"event: chunk\ndata: " + json.dumps(part).encode() + b"\n"
                assert db.execute("PRAGMA data_version").fetchone() == before
                assert db.execute("SELECT COUNT(*) FROM crr_effect_response").fetchone() == (0,)
                server.release.set()
                settled = first_frame(first)
                assert settled.startswith(b"event: settled\ndata: ")
                result = {"kind": "text", "text": "".join(expected)}
                assert json.loads(settled.split(b"data: ", 1)[1]) == result
            assert action(port, "/api/event", cookie, event) == receipt
            assert server.calls.empty()

            server.release.clear()
            cancelled = action(port, "/api/event", cookie, {
                **event, "id": str(uuid.uuid4()), "args": {"text": "cancel-active"},
            })["effectId"]
            assert server.calls.get(timeout=3)["key"] == cancelled
            with request(port, effect_path(cancelled, "stream"), cookie) as active:
                assert first_frame(active) == b'event: chunk\ndata: "first"\n'
                assert action(port, effect_path(cancelled, "cancel"), cookie, {}) == {"cancelled": True}
                frame = first_frame(active)
                assert frame.startswith(b"event: settled\ndata: ")
                assert json.loads(frame.split(b"data: ", 1)[1])["kind"] == "cancelled"
                assert active.read() == b""

            revoked_actor, revoked_cookie = actor(port)
            revocable = action(port, "/api/event", revoked_cookie, {
                **event, "id": str(uuid.uuid4()), "args": {"text": "held"},
            })["effectId"]
            assert server.calls.get(timeout=3)["key"] == revocable
            with request(port, effect_path(revocable, "stream"), revoked_cookie) as held:
                assert first_frame(held) == b'event: chunk\ndata: "first"\n'
                # This fixture has no grant editor. Revoking the test session
                # underneath its open socket exercises the delivery gate.
                with connect(database, "rw") as db:
                    assert db.execute("DELETE FROM sessions WHERE actor=?", (revoked_actor,)).rowcount == 1
                    db.commit()
                server.release.set()
                assert held.read() == b""

        with host(binary, database, server, operator=operator, port=port):
            with request(port, path, cookie) as replayed:
                settled = first_frame(replayed)
                assert settled.startswith(b"event: settled\ndata: ")
                assert json.loads(settled.split(b"data: ", 1)[1]) == result
                assert replayed.read() == b""
            with request(port, effect_path(revocable, "stream"), revoked_cookie) as denied:
                assert denied.status in (401, 403)
            assert server.calls.empty()



def authored_browser_stream(binary, root):
    source = ROOT / "base/pattern-compiler/test/fixtures/loopback-effect.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Stream fixture")
    database = root / "authored-stream.sqlite"
    with tempfile.TemporaryDirectory(prefix="row-effect-browser-") as path, sink() as server:
        operator = Path(path)
        with host(binary, database, server, operator=operator) as (port, _):
            loader.install(operator, "default", "loopback-effect", artifact)
            script = ROOT / "runtime/row-client/test/effects-stream.cjs"
            with subprocess.Popen(
                ["node", script, f"http://127.0.0.1:{port}/"],
                stdout=subprocess.PIPE,
                text=True,
            ) as browser, selectors.DefaultSelector() as selector:
                try:
                    selector.register(browser.stdout, selectors.EVENT_READ)
                    assert selector.select(timeout=15), "Missing visible browser chunk"
                    assert browser.stdout.readline().strip() == "received markup"
                    initial = server.calls.get(timeout=3)
                    assert initial["text"] == "authored stream"
                    server.release.set()

                    assert selector.select(timeout=15), "Missing revocation test request"
                    message = json.loads(browser.stdout.readline())
                    assert server.calls.get(timeout=3)["text"] == "authored revoke"
                    with connect(database, "rw") as db:
                        count = db.execute("DELETE FROM sessions WHERE actor=?", (message["actor"],)).rowcount
                        assert count == 1
                        db.commit()
                    server.release_revocation.set()
                    assert browser.wait(timeout=10) == 0
                finally:
                    if browser.poll() is None:
                        browser.kill()
                        browser.wait(timeout=5)
            with connect(database, "ro") as db:
                assert db.execute(
                    "SELECT COUNT(*) FROM crr_effect_response WHERE id=? AND body=?",
                    (initial["key"], "<b>literal</b> settled"),
                ).fetchone() == (1,)



def check(binary, browser=False):
    with tempfile.TemporaryDirectory(prefix="row-effect-fixture-") as directory:
        root = Path(directory)
        basic(binary, root)
        tightened_ceiling(binary, root)
        stopped_restore(binary, root)
        crash_restore(binary, root, True)
        crash_restore(binary, root, False)
        scheduled(binary, root, True)
        scheduled(binary, root, False)
        scheduled_record(binary, root)
        tool_confirmation(binary, root)
        scheduled_rechecks(binary, root)
        scheduled_egress_contention(binary, root)
        subscribed_chunks(binary, root)
        if browser:
            authored_browser_stream(binary, root)
    print("Passed authored and direct loopback commits, live chunks, cancellation, rechecks, crash and restore")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.browser)
