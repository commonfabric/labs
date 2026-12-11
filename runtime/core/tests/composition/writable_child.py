"""Exercise authored child field writes through verified owner bindings."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

NAME = "writable-board"


def target(row, site):
    return {"$child": {
        "site": site,
        "key": row["$key"],
        "token": row["$childBindings"][site],
    }}


def rejects_binding(operator, artifact, name, edit):
    altered = deepcopy(artifact)
    edit(altered)
    try:
        loader.install(operator, "default", name, json.dumps(altered))
    except ValueError as error:
        assert "unsupported or unbounded bindings" in str(error), error
    else:
        raise AssertionError(f"Installed malformed field reference: {name}")


def check(binary, browser):
    source = Path(__file__).with_name("fixtures") / "writable-board.tsx"
    artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Writable board"))
    with tempfile.TemporaryDirectory(prefix="row-fields-", dir="/tmp") as scratch:
        root = Path(scratch)
        database, operator = root / "rows.sqlite", root / "op"
        with host(binary, database, operator, 0) as (_, port):
            def different_field(candidate):
                candidate["plan"]["events"]["toggle"][0]["fields"]["done"]["left"]["field"] = "title"

            def different_key(candidate):
                candidate["plan"]["events"]["toggle"][0]["fields"]["done"]["left"]["key"] = "forged"

            def remove_reference(candidate):
                node = loader.child_node(candidate["display"]["template"], "ItemToggle")
                del node["child"]["referenceVerbs"]

            def undeclared_argument(candidate):
                candidate["plan"]["events"]["reset"][0]["fields"]["done"] = {
                    "$": "arg", "name": "unknown"
                }

            rejects_binding(operator, artifact, "bad-field", different_field)
            rejects_binding(operator, artifact, "bad-argument", undeclared_argument)
            rejects_binding(operator, artifact, "bad-key", different_key)
            rejects_binding(operator, artifact, "lost-reference", remove_reference)
            assert loader.install(operator, "default", NAME, json.dumps(artifact))["installed"]
            owner, other = Actor(port), Actor(port)
            owner.event(NAME, "add", {"title": "Owner's task"})
            other.event(NAME, "add", {"title": "Other task"})
            row, = owner.view(NAME)["items"]
            other_row, = other.view(NAME)["items"]
            assert row["$key"] != other_row["$key"]
            toggle = target(row, "ItemToggle")
            reset = target(row, "ItemReset")
            assert toggle["$child"]["token"] != reset["$child"]["token"]

            owner.event(NAME, "toggle", {"id": row["$key"]}, status=403)
            owner.event(NAME, "toggle", {**toggle, "id": row["$key"]}, status=403)
            owner.event(NAME, "toggle", reset, status=403)
            other.event(NAME, "toggle", toggle, status=403)
            spoof = deepcopy(toggle)
            spoof["$child"]["key"] = other_row["$key"]
            owner.event(NAME, "toggle", spoof, status=403)
            reader, cookie = call(port, "/api/session?role=reader")
            assert reader["actor"]["role"] == "reader"
            call(port, "/api/event", cookie.split(";")[0], {
                "id": str(uuid4()), "workload": NAME, "action": "toggle", "args": toggle,
            }, status=403)

            first_id = str(uuid4())
            receipt = owner.event(NAME, "toggle", toggle, event_id=first_id)
            assert owner.view(NAME)["items"] == [{**row, "done": True}]
            owner.event(NAME, "reset", reset)
            assert owner.view(NAME)["items"] == [row]
            assert owner.event(NAME, "toggle", toggle, event_id=first_id) == receipt
            assert owner.view(NAME)["items"] == [row]
            assert other.view(NAME)["items"] == [other_row]
            owner.event(NAME, "toggle", toggle)
        with host(binary, database, operator, port):
            assert owner.event(NAME, "toggle", toggle, event_id=first_id) == receipt
            assert owner.view(NAME)["items"] == [{**row, "done": True}]
            assert other.view(NAME)["items"] == [other_row]
            owner.event(NAME, "reset", reset)
            assert owner.view(NAME)["items"] == [row]
            owner.event(NAME, "remove", {"id": row["$key"]})
            owner.event(NAME, "toggle", toggle, status=403)
            assert owner.view(NAME)["items"] == []
            if browser:
                subprocess.run([
                    "node", ROOT / "runtime/row-client/test/writable-child.cjs",
                    f"http://127.0.0.1:{port}/?plan={NAME}",
                ], check=True)
            # Mark the disposable store as having CFC metadata without assigning a policy.
            with sqlite3.connect(database) as db:
                db.execute("INSERT INTO crr_label_position(space) VALUES ('probe')")
            denied = other.event(NAME, "toggle", target(other_row, "ItemToggle"), status=403)
            assert denied["error"]["message"] == "Child owner binding refused"
            assert other.view(NAME)["items"] == [other_row]
    print("Two authored children shared one existing field across commits and reopen")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), args.browser)
