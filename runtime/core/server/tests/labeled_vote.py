"""Exercise the installed ballot through ordinary HTTP events and reads."""

import argparse
from contextlib import closing, contextmanager
from hashlib import sha256
import json
from http.client import HTTPConnection
from pathlib import Path
import select
import sqlite3
from tempfile import TemporaryDirectory
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

WORKLOAD = "labeled-vote"


def install(operator, owner, artifact, *, status=200, workload=WORKLOAD):
    path = f"/spaces/default/install/{workload}"
    if owner is not None:
        path += f"?observationOwner={owner}"
    with closing(loader.OperatorConnection(operator)) as conn:
        conn.request("POST", path, json.dumps(artifact), {"Content-Type": "application/json"})
        with conn.getresponse() as response:
            reply = json.load(response)
            assert response.status == status, reply
            return reply


def view(actor, workload=WORKLOAD):
    return call(actor.port, f"/api/view?workload={workload}", actor.cookie)[0]


@contextmanager
def changes(actor):
    with closing(HTTPConnection("127.0.0.1", actor.port, timeout=5)) as conn:
        conn.request("GET", "/api/changes", headers={"Cookie": actor.cookie})
        with conn.getresponse() as response:
            assert response.status == 200
            assert response.readline().strip() == b"data: *"
            assert response.readline() == b"\n"
            yield response


@contextmanager
def subscription(actor, workload):
    with closing(HTTPConnection("127.0.0.1", actor.port, timeout=5)) as conn:
        conn.request("GET", f"/api/subscribe?workload={workload}", headers={"Cookie": actor.cookie})
        with conn.getresponse() as response:
            assert response.status == 200
            yield response


def frame(response):
    line = response.readline()
    assert line.startswith(b"data: "), line
    assert response.readline() == b"\n"
    return json.loads(line[6:])


def check(binary):
    source = ROOT / "row-patterns/samples/labeled-vote.ts"
    artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Labeled vote"))
    observation = json.loads(source.with_suffix(".observation.json").read_text())
    artifact["observation"] = observation
    # CRSF v1 with one Boolean parameter and a literal false return.
    literal = [67, 82, 83, 70, 1, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0, 0, 3, 1]
    alternate = {**artifact, "observation": {**observation, "module": literal}}
    renamed = "renamed-observation"
    with TemporaryDirectory(dir="/tmp", prefix="compiled-labeled-vote-") as directory:
        root = Path(directory)
        database, operator = root / "vote.sqlite", root / "op"
        with host(binary, database, operator, 0) as (process, port):
            owner, viewer = Actor(port), Actor(port)
            for name, binding in [
                ("publicRecordLookup", {"window": "votes", "fields": ["color"]}),
                ("publicSearchLookup", {"window": "votes", "position": "ordinal", "title": "title", "body": "body"}),
                ("publicReferenceLookup", {"window": "votes", "links": "links", "sourceKey": "source", "targetKey": "target", "output": "related", "fields": ["color"]}),
            ]:
                public = {**artifact, "display": {**artifact.get("display", {}), name: binding}}
                refusal = install(operator, owner.id, public, status=409)
                assert "unavailable for scalar observation artifacts" in refusal["error"]["message"]
            files = {**artifact, "attachmentView": {"relation": "votes", "source": "votes", "output": "files"}}
            refusal = install(operator, owner.id, files, status=409)
            assert "unavailable for scalar observation artifacts" in refusal["error"]["message"]
            install(operator, None, artifact, status=422)
            install(operator, str(uuid4()), artifact, status=422)
            install(operator, owner.id, {**artifact, "observation": {**observation, "entry": 1}}, status=422)
            malformed = {**observation, "module": observation["module"] + [0]}
            install(operator, owner.id, {**artifact, "observation": malformed}, status=422)
            install(operator, owner.id, {**artifact, "observation": {**observation, "field": "wrong"}}, status=422)
            primary = install(operator, owner.id, artifact)
            assert primary["installed"]
            assert not install(operator, owner.id, artifact)["installed"]
            install(operator, owner.id, alternate, status=409)
            install(operator, viewer.id, artifact, status=409)
            assert view(owner)["view"]["ballot"] == {"kind": "empty"}
            hidden = view(viewer)
            assert hidden["revision"] == 0 and hidden["view"]["ballot"] == {"kind": "withheld"}, hidden
            assert "prediction" not in hidden
            first, _ = call(port, f"/api/first?workload={WORKLOAD}&existing=true", viewer.cookie)
            assert first["view"] == hidden["view"] and first["revision"] == 0 and "prediction" not in first
            viewer.event(WORKLOAD, "cast", {"support": True}, status=403)
            owner.event(WORKLOAD, "cast", {"support": False, "issuer": viewer.id}, status=422)
            with (changes(owner) as owner_stream, changes(viewer) as viewer_stream,
                  subscription(owner, WORKLOAD) as owner_view, subscription(viewer, WORKLOAD) as viewer_view):
                assert frame(owner_view)["view"]["ballot"] == {"kind": "empty"}
                viewer_snapshot = frame(viewer_view)
                assert viewer_snapshot["view"] == hidden["view"] and "prediction" not in viewer_snapshot
                for revision, support in enumerate((True, False), 1):
                    args = {"support": support}
                    event = str(uuid4())
                    receipt = owner.event(WORKLOAD, "cast", args, event_id=event)
                    assert receipt["revision"] == revision
                    assert owner.event(WORKLOAD, "cast", args, event_id=event) == receipt
                    assert view(owner)["view"]["ballot"] == {"kind": "value", "value": support}
                    assert view(viewer) == hidden
                    assert owner_stream.readline().strip() == b"data: labeled-vote"
                    assert owner_stream.readline() == b"\n"
                    delta = frame(owner_view)
                    assert delta["kind"] == "delta" and delta["revision"] == revision
                    assert not select.select([viewer_stream.fileno(), viewer_view.fileno()], [], [], 0.25)[0]
            with sqlite3.connect(database) as db:
                assert db.execute(
                    "SELECT scope,row_key,body FROM row_values WHERE workload=? AND relation='ballots'",
                    (WORKLOAD,),
                ).fetchall() == [(owner.id, owner.id, '{"support":false}')]
                assert db.execute(
                    "SELECT count(*) FROM receipts WHERE workload=? AND actor=? AND status=200",
                    (WORKLOAD, owner.id),
                ).fetchone() == (2,)
                meaning, = db.execute(
                    """SELECT c.meaning
                       FROM crr_declared_policy p JOIN crr_confidentiality c
                         ON c.space=p.space AND c.id=p.confidentiality
                       WHERE p.space=? AND p.name='ballots.support'""",
                    (WORKLOAD,),
                ).fetchone()
                assert json.loads(meaning) == [[{"user": owner.id}]]
            # Hold the restore journal across the first attempt. The primary can
            # commit, but a new binding must stay unpublished until checkpointed.
            with closing(sqlite3.connect(str(database) + ".restore.sqlite")) as journal:
                journal.execute("BEGIN IMMEDIATE")
                install(operator, viewer.id, alternate, workload=renamed, status=500)
                call(port, f"/plans/{renamed}.json", status=404)
            installed = install(operator, viewer.id, alternate, workload=renamed)
            assert not installed["installed"] and installed["digest"] != primary["digest"]
            for name, executable, declaration in [
                (WORKLOAD, primary, observation), (renamed, installed, alternate["observation"]),
            ]:
                with closing(HTTPConnection("127.0.0.1", port, timeout=5)) as conn:
                    conn.request("GET", f"/plans/{name}.json?digest=" + executable["digest"])
                    with conn.getresponse() as response:
                        body = response.read()
                        assert response.status == 200 and sha256(body).hexdigest() == executable["digest"]
                        assert json.loads(body)["observation"] == declaration
            call(port, f"/plans/{renamed}.json?digest=" + primary["digest"], status=404)
            alternate_hidden = view(owner, renamed)
            assert alternate_hidden["view"]["ballot"] == {"kind": "withheld"}
            viewer.event(renamed, "cast", {"support": True})
            assert view(viewer, renamed)["view"]["ballot"] == {"kind": "value", "value": False}
            assert view(owner, renamed) == alternate_hidden, view(owner, renamed)
            process.kill()
            process.wait(timeout=5)
        with host(binary, database, operator, port):
            assert view(viewer) == hidden
            assert view(owner)["view"]["ballot"] == {"kind": "value", "value": False}
            assert owner.event(WORKLOAD, "cast", args, event_id=event) == receipt
            assert view(viewer) == hidden
            assert view(viewer, renamed)["view"]["ballot"] == {"kind": "value", "value": False}
            assert view(owner, renamed) == alternate_hidden, view(owner, renamed)
    print("Compiled ballot delivery agrees across hidden worlds and retains owner state across restart")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
