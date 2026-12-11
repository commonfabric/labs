"""Recover a partially delivered event-owned effect and a cleared private dialog."""

import argparse
import json
from pathlib import Path
from queue import Queue
import signal
from tempfile import TemporaryDirectory
from uuid import uuid4

from effects_loopback import ROOT, action, actor, connect, effect_path, first_frame, host, loader, request, sink
from local_chatbot import DialogConnector, compile_dialog

DIALOG = "local-chatbot"
DIALOG_QUERY = "workload=local-chatbot&verb=send"
PUBLIC_TEXT = "loopback-effect"
OLD_PROMPT = "Interrupted request"
NEW_PROMPT = "Keep this newer request"
PARTIAL = ("<b>abandoned attempt</b>", " second abandoned part")
RECOVERED = ("<i>fresh attempt</i>", " settled")
NEXT = ("New answer", " retained")
UNKNOWN = {"kind": "unknown", "text": None}


def text(parts):
    return {"kind": "text", "text": "".join(parts)}


def event(workload, verb, **args):
    return {"id": str(uuid4()), "workload": workload, "action": verb, "args": args}


def frame(stream, kind, expected):
    assert stream.status == 200
    marker = f"event: {kind}\ndata: ".encode()
    raw = first_frame(stream)
    assert raw.startswith(marker), raw
    assert json.loads(raw.removeprefix(marker)) == expected, raw


def fresh_dialog(stream, expected):
    assert stream.status == 200
    raw = first_frame(stream)
    assert raw.startswith(b"data: "), raw
    assert json.loads(raw.removeprefix(b"data: ")) == expected, raw


def no_terminal(db, effect_id):
    assert db.execute(
        "SELECT count(*) FROM crr_effect_response WHERE id=?", (effect_id,),
    ).fetchone() == (0,)


def terminal_row(db, effect_id):
    return db.execute(
        "SELECT kind,body FROM crr_effect_response WHERE id=?", (effect_id,),
    ).fetchone()


def settled(port, cookie, effect_id, result):
    with request(port, effect_path(effect_id, "stream"), cookie) as reply:
        frame(reply, "settled", result)
        assert reply.read() == b""


def announce_and_hold(db, permit, stream, effect_id, parts):
    no_terminal(db, effect_id)
    before = db.execute("PRAGMA data_version").fetchone()
    for part in parts:
        permit.put({"chunk": part})
        frame(stream, "chunk", part)
    assert db.execute("PRAGMA data_version").fetchone() == before
    no_terminal(db, effect_id)


def finish(permit):
    permit.put("end")
    permit.put(None)


def turn(effect, prompt, response):
    return {"turns": [{"id": effect, "prompt": prompt, "response": response}]}


def check_recovery(binary, root, workload, artifact, idempotent):
    name = f"{'dialog' if workload == DIALOG else 'public'}-{'retry' if idempotent else 'once'}"
    database, operator = root / f"{name}.sqlite", root / name
    with sink(DialogConnector) as connector:
        connector.responses = Queue()
        first_attempt = Queue()
        connector.responses.put(first_attempt)
        with host(binary, database, connector, operator=operator, idempotent=idempotent) as (port, process):
            assert loader.install(operator, "default", workload, artifact)["installed"]
            writer_id, owner = actor(port)
            stranger_id, stranger = actor(port)
            assert writer_id != stranger_id
            send = event(workload, "send", text=OLD_PROMPT)
            original = action(port, "/api/event", owner, send)
            effect_id = original["effectId"]
            wire = {"key": effect_id, "text": OLD_PROMPT}
            assert connector.calls.get(timeout=6) == wire
            with request(port, effect_path(effect_id, "stream"), stranger) as denied:
                assert denied.status == 404 and b"abandoned" not in denied.read()
            with connect(database, "ro") as db, request(port, effect_path(effect_id, "stream"), owner) as active:
                announce_and_hold(db, first_attempt, active, effect_id, PARTIAL)
                if workload == DIALOG:
                    assert action(port, f"/api/dialog?{DIALOG_QUERY}", owner) == turn(
                        effect_id, OLD_PROMPT, {"kind": "pending"},
                    )
                    clear = event(workload, "clear")
                    cleared = action(port, "/api/event", owner, clear)
                    assert action(port, f"/api/dialog?{DIALOG_QUERY}", owner) == {"turns": []}
                    action(port, "/api/dialog/stop", owner, {
                        "workload": workload, "verb": "send", "id": effect_id,
                    }, status=404)
                    assert action(port, effect_path(effect_id), owner) == {"kind": "pending"}
                    newer = event(workload, "send", text=NEW_PROMPT)
                    later = action(port, "/api/event", owner, newer)
                    # FIFO connector reservation leaves the new durable turn undispatched.
                    assert connector.calls.empty()
                    assert action(port, f"/api/dialog?{DIALOG_QUERY}", owner) == turn(
                        later["effectId"], NEW_PROMPT, {"kind": "pending"},
                    )
                no_terminal(db, effect_id)
                process.kill()
                assert process.wait(timeout=5) == -signal.SIGKILL
        first_attempt.put(None)

        retry_attempt, later_attempt = Queue(), Queue()
        if idempotent:
            connector.responses.put(retry_attempt)
        if workload == DIALOG:
            connector.responses.put(later_attempt)
        recovered = text(RECOVERED) if idempotent else UNKNOWN

        with host(binary, database, connector, operator=operator, port=port, idempotent=idempotent):
            if idempotent:
                assert connector.calls.get(timeout=6) == wire
                with connect(database, "ro") as db, request(port, effect_path(effect_id, "stream"), owner) as resumed:
                    announce_and_hold(db, retry_attempt, resumed, effect_id, RECOVERED)
                    finish(retry_attempt)
                    frame(resumed, "settled", recovered)
                    assert resumed.read() == b""
            else:
                settled(port, owner, effect_id, UNKNOWN)
            if workload == DIALOG:
                later_id = later["effectId"]
                assert connector.calls.get(timeout=6) == {"key": later_id, "text": NEW_PROMPT}
                with request(port, f"/api/dialog/subscribe?{DIALOG_QUERY}", owner) as dialog:
                    fresh_dialog(dialog, turn(later_id, NEW_PROMPT, {"kind": "pending"}))
                    assert action(port, f"/api/dialog?{DIALOG_QUERY}", stranger) == {"turns": []}
                    assert action(port, "/api/event", owner, clear) == cleared
                    assert action(port, "/api/event", owner, newer) == later
                    with connect(database, "ro") as db, request(port, effect_path(later_id, "stream"), owner) as displayed:
                        announce_and_hold(db, later_attempt, displayed, later_id, NEXT)
                        finish(later_attempt)
                        frame(displayed, "settled", text(NEXT))
                    fresh_dialog(dialog, turn(later_id, NEW_PROMPT, text(NEXT)))
                assert connector.calls.empty()
            else:
                assert connector.calls.empty()

            assert action(port, "/api/event", owner, send) == original
            action(port, effect_path(effect_id), stranger, status=404)
            settled(port, owner, effect_id, recovered)
            with connect(database, "ro") as db:
                assert terminal_row(db, effect_id) == (recovered["kind"], recovered["text"])
                count = db.execute("SELECT count(*) FROM crr_effect_response").fetchone()[0]
                expected_count = 2 if workload == DIALOG else 1
                assert count == expected_count
                assert db.execute(
                    "SELECT count(*) FROM crr_scheduled_effect WHERE done=1"
                ).fetchone() == (expected_count,)

        with host(binary, database, connector, operator=operator, port=port, idempotent=idempotent):
            settled(port, owner, effect_id, recovered)
            assert action(port, "/api/event", owner, send) == original
            if workload == DIALOG:
                assert action(port, "/api/event", owner, clear) == cleared
                assert action(port, f"/api/dialog?{DIALOG_QUERY}", owner) == turn(
                    later_id, NEW_PROMPT, text(NEXT),
                )
                assert action(port, f"/api/dialog?{DIALOG_QUERY}", stranger) == {"turns": []}
            assert connector.calls.empty()
    print(f"{name}: killed after two observed parts; kept one terminal per request")


def check_decoded_bound(binary, root, artifact):
    database, operator = root / "bytes.sqlite", root / "bytes"
    limit = 32 * 1024
    # The connector wire uses JSON escapes for this Unicode text. The
    # response ceiling counts decoded UTF-8 bytes, not wire bytes or glyphs.
    part = "🍎" * (limit // 8)
    boundary = (part, part)
    assert len("".join(boundary).encode()) == limit
    with sink(DialogConnector) as connector:
        connector.responses = Queue()
        with host(binary, database, connector, operator=operator) as (port, _):
            assert loader.install(operator, "default", PUBLIC_TEXT, artifact)["installed"]
            _, owner = actor(port)
            for over in (False, True):
                permit = Queue()
                connector.responses.put(permit)
                send = event(PUBLIC_TEXT, "send", text="Overflow" if over else "Exact boundary")
                admitted = action(port, "/api/event", owner, send)
                effect_id = admitted["effectId"]
                assert connector.calls.get(timeout=6) == {"key": effect_id, "text": send["args"]["text"]}
                with connect(database, "ro") as db, request(port, effect_path(effect_id, "stream"), owner) as stream:
                    announce_and_hold(db, permit, stream, effect_id, boundary)
                    if over:
                        permit.put({"chunk": "x"})
                        permit.put(None)
                        expected = {"kind": "error", "text": None}
                    else:
                        finish(permit)
                        expected = text(boundary)
                    frame(stream, "settled", expected)
                    assert stream.read() == b""
                    assert terminal_row(db, effect_id) == (expected["kind"], expected["text"])
                settled(port, owner, effect_id, expected)
    print("Decoded payload boundary: 32,768 bytes accepted, 32,769 bytes refused without persisting partial text")


def check(binary):
    fixture = ROOT / "base/pattern-compiler/test/fixtures/loopback-effect.tsx"
    public = loader.compile_source(fixture, fixture.with_suffix(".lock.json"), "Stream recovery")
    dialog = compile_dialog()
    with TemporaryDirectory(dir="/tmp", prefix="row-stream-crash-") as folder:
        root = Path(folder)
        for workload, artifact in ((PUBLIC_TEXT, public), (DIALOG, dialog)):
            for idempotent in (True, False):
                check_recovery(binary, root, workload, artifact, idempotent)
        check_decoded_bound(binary, root, public)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
