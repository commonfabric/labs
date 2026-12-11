"""Exercise authored compare-and-clear in admitted rooms."""

from contextlib import closing
from copy import deepcopy
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from named_room_admission import bind, grant, room
from shared_chat import rooms
from view_subscription import subscribe


WORKLOAD = "room-draft"


def keep(actor, instance, value):
    actor.event(WORKLOAD, "keepDraft", {"value": value}, instance=instance)
    view = actor.view(WORKLOAD, instance=instance)
    assert view["draftValue"] == value
    assert view["draftRevision"].startswith("cfrow1:")
    return {"value": value, "revision": view["draftRevision"]}


def text_binding(nodes):
    for node in nodes:
        if isinstance(node, dict):
            if "input" in node:
                return node["input"]
            binding = text_binding(node.get("children", []))
            if binding is not None:
                return binding
    return None


def check(binary, browser):
    source = ROOT / "row-patterns/samples/room-draft.tsx"
    artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Room drafts"))
    capture = artifact["plan"]["events"]["sendDraft"]
    assert [step["value"]["$"] for step in capture if step["op"] == "capture"] == ["exists", "get", "get"]
    assert artifact["plan"]["tables"]["draft"]["read"] == "self"
    assert artifact["plan"]["tables"]["draft"]["write"] == "self"
    artifact["roomAdmission"] = "ownerSelectedRoster"
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-room-draft-") as folder:
        root = Path(folder)
        database, operator = root / "data.sqlite", root / "op"
        with host(binary, database, operator, 0) as (_, port):
            forged = deepcopy(artifact)
            binding = text_binding(forged["display"]["template"])
            assert binding == {"verb": "keepDraft", "arg": "value"}
            binding["verb"] = "sendDraft"
            try:
                loader.install(operator, "default", "forged-input", json.dumps(forged))
            except ValueError as refusal:
                assert "HTTP 409" in str(refusal) and "unsupported or unbounded bindings" in str(refusal)
            else:
                raise AssertionError("Installed a send verb as a text input")
            assert loader.install(operator, "default", WORKLOAD, json.dumps(artifact))["installed"]
            owner, member, outsider = [Actor(port) for _ in range(3)]
            key, study = room(owner, "Study room")
            second, quiet = room(owner, "Quiet room")
            for target in [key, second]:
                grant(owner, target, member.id)
                bind(owner, target, WORKLOAD)
            assert outsider.view(WORKLOAD, instance=study, status=404) is None
            outsider.event(WORKLOAD, "keepDraft", {"value": "Denied"}, instance=study, status=404)
            reader, cookie = call(port, "/api/session?role=reader")
            grant(owner, key, reader["actor"]["id"])
            call(port, "/api/event", cookie.split(";")[0], {
                "id": str(uuid4()), "workload": WORKLOAD, "instance": study,
                "action": "keepDraft", "args": {"value": "Denied reader"},
            }, status=403)

            if browser:
                subprocess.run([
                    "node", "runtime/row-client/test/room-draft.cjs", f"http://127.0.0.1:{port}/",
                    study, member.cookie, owner.cookie,
                ], cwd=ROOT, check=True)
            assert owner.view(WORKLOAD, instance=study)["draftValue"] is None
            earlier = keep(member, study, "Repeated text")
            current = keep(member, study, "Repeated text")
            assert earlier["revision"] != current["revision"]
            quiet_draft = keep(member, quiet, "Elsewhere")
            owner_draft = keep(owner, study, "Owner text")
            member.event(WORKLOAD, "sendDraft", earlier, instance=study)
            assert member.view(WORKLOAD, instance=study)["draftRevision"] == current["revision"]
            member.event(WORKLOAD, "sendDraft", current | {"value": "Changed text"}, instance=study)
            assert member.view(WORKLOAD, instance=study)["draftValue"] == "Repeated text"
            refused = current | {"value": "Refuse this message"}
            member.event(WORKLOAD, "sendDraft", refused, instance=study, status=422)
            assert member.view(WORKLOAD, instance=study)["draftValue"] == "Repeated text"
            exact = str(uuid4())
            receipt = member.event(WORKLOAD, "sendDraft", current, instance=study, event_id=exact)
            assert member.view(WORKLOAD, instance=study)["draftValue"] == ""
            assert member.view(WORKLOAD, instance=quiet)["draftValue"] == quiet_draft["value"]
            assert owner.view(WORKLOAD, instance=study)["draftValue"] == owner_draft["value"]
            with subscribe(member, WORKLOAD, study) as stream:
                rooms(owner, {"action": "revoke", "room": key, "member": member.id})
                assert stream.response.readline() == b""
            member.event(WORKLOAD, "sendDraft", current, instance=study, event_id=exact, status=404)

        with host(binary, database, operator, port):
            assert member.view(WORKLOAD, instance=study, status=404) is None
            assert member.view(WORKLOAD, instance=quiet)["draftValue"] == quiet_draft["value"]
            grant(owner, key, member.id)
            assert member.event(WORKLOAD, "sendDraft", current, instance=study, event_id=exact) == receipt
            assert member.view(WORKLOAD, instance=study)["draftValue"] == ""
        with closing(sqlite3.connect(database)) as db:
            rows = db.execute("SELECT scope,row_key FROM row_values WHERE workload=? AND relation='draft'", (WORKLOAD,)).fetchall()
            assert len(rows) == 3 and {actor for _, actor in rows} == {owner.id, member.id}
    print("Confirmed PerUser draft revision, room admission, and durable replay")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(), "--browser" in sys.argv)
