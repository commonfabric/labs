"""Exercise a shared parent row, a bound child input and sparse viewer state."""

import argparse
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from view_subscription import subscribe

NAME = "shared-occurrences"


def mark(row, done):
    return {"$child": {"site": "Card", "key": row["$key"],
                       "token": row["$childBindings"]["Card"]}, "done": done}


def stored(database):
    with sqlite3.connect(database) as db:
        return [(key, json.loads(body)) for key, body in db.execute(
            "SELECT row_key,body FROM row_values WHERE workload=? AND relation='progress'",
            (NAME,),
        )]


def rejected_artifact(operator, packed, variant, change):
    artifact = json.loads(packed)
    change(artifact["plan"])
    try:
        loader.install(operator, "default", "bad-" + variant, json.dumps(artifact))
    except ValueError as error:
        assert "unsupported or unbounded bindings" in str(error), error
    else:
        raise AssertionError(f"An unbound child artifact installed ({variant})")


def check(binary):
    source = ROOT / "row-patterns/samples/shared-occurrences.tsx"
    packed = loader.compile_source(source, source.with_suffix(".lock.json"), "Shared items")
    with tempfile.TemporaryDirectory(prefix="row-shared-items-") as scratch, \
         tempfile.TemporaryDirectory(prefix="row-shared-op-", dir="/tmp") as operator:
        database = Path(scratch, "shared.sqlite")
        operator = Path(operator)
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", NAME, packed)
            rejected_artifact(operator, packed, "other-owner", lambda plan:
                plan["events"]["setDone"][0]["fields"]["seenTitle"].update(key="another"))
            rejected_artifact(operator, packed, "unbound-field", lambda plan:
                plan["events"]["setDone"][0]["fields"]["seenTitle"].update(field="issuer"))
            rejected_artifact(operator, packed, "leak", lambda plan:
                plan["events"]["rename"][0]["fields"].update(title={
                    "$": "get", "table": "progress", "key": {"$": "arg", "name": "id"},
                    "field": "seenTitle",
                }))

            owner, member = Actor(port), Actor(port)
            owner.event(NAME, "add", {"title": "Original"})
            (owner_row,), (member_row,) = (actor.view(NAME)["shown"] for actor in (owner, member))
            key = owner_row["$key"]
            assert member_row["$key"] == key
            assert owner_row["done"] is member_row["done"] is False
            assert owner_row["seenTitle"] == member_row["seenTitle"] == ""
            assert stored(database) == []
            observer, observer_token = call(port, "/api/session?role=reader")
            assert observer["actor"]["role"] == "reader"
            (observed,) = call(
                port, f"/api/view?workload={NAME}", observer_token.split(";")[0]
            )[0]["view"]["shown"]
            assert "$childBindings" not in observed and observed["done"] is False

            event_id = str(uuid.uuid4())
            initial_args = mark(member_row, True)
            with subscribe(owner, NAME) as owner_stream, subscribe(member, NAME) as member_stream:
                assert owner_stream.revision == member_stream.revision == 1
                first = member.event(NAME, "setDone", initial_args, event_id=event_id)
                assert first["revision"] == 2
                member_stream.delta(2)
                owner_stream.assert_fresh()
                assert member_stream.state["view"]["shown"][0]["seenTitle"] == "Original"
                assert owner.event(NAME, "setDone", initial_args, status=403)["error"]["message"] == \
                    "Child owner binding refused"
                assert member.event(NAME, "rename", {"id": key, "title": "Forged"}, status=422)["error"]
                owner.event(NAME, "rename", {"id": key, "title": "Edited"})
                # The public rename serves as a barrier: the owner's next SSE
                # frame must skip the member's private write and carry only title.
                assert owner_stream.delta(2) == [
                    {"path": ["view", "shown", 0, "title"], "value": "Edited"},
                ]
                member_stream.delta(3)
                assert member_stream.state["view"]["shown"][0]["seenTitle"] == "Original"
                member.event(NAME, "setDone", mark(member_row, False))
                member_stream.delta(4)
                assert member_stream.state["view"]["shown"][0]["seenTitle"] == "Edited"
                owner.event(NAME, "setDone", mark(owner_row, True))
                owner_stream.delta(3)
                member_stream.assert_fresh()

            records = dict(stored(database))
            assert len(records) == 2
            for actor, completed in [(owner, True), (member, False)]:
                row = records[json.dumps([actor.id, key], separators=(",", ":"))]
                assert row == {"issuer": actor.id, "ownerId": key,
                               "done": completed, "seenTitle": "Edited"}
        with host(binary, database, operator, port):
            assert owner.view(NAME)["shown"][0]["done"] is True
            assert member.view(NAME)["shown"][0]["done"] is False
            assert member.event(NAME, "setDone", initial_args, event_id=event_id) == first
            assert len(stored(database)) == 2
            owner.event(NAME, "remove", {"id": key})
            assert stored(database) == []
            assert member.event(NAME, "setDone", mark(member_row, True), status=403)["error"]["message"] == \
                "Child owner binding refused"
            assert member.view(NAME)["shown"] == []
            subprocess.run(
                ["node", ROOT / "runtime/row-client/test/shared-occurrences.cjs",
                 f"http://127.0.0.1:{port}/?plan={NAME}"],
                check=True,
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
