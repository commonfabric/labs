"""Check public nested child placement authority and sparse state through reopen."""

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

NAME = "nested-board"


def addressed(row, **args):
    return {"$child": {"site": "Card", "key": row["$key"],
                       "token": row["$childBindings"]["Card"]}, **args}


def shown(actor, key):
    row, = [row for row in actor.view(NAME)["shown"] if row["$key"] == key]
    return row


def states(database):
    with sqlite3.connect(database) as db:
        return {key: json.loads(body) for key, body in db.execute(
            "SELECT row_key,body FROM row_values WHERE workload=? AND relation='progress'", (NAME,)
        )}


def rejected(operator, artifact, variant, edit):
    candidate = deepcopy(artifact)
    edit(candidate)
    try:
        loader.install(operator, "default", variant, json.dumps(candidate))
    except ValueError as error:
        assert "unsupported or unbounded bindings" in str(error), error
    else:
        raise AssertionError(f"Installed malformed placement: {variant}")


def refused(actor, action, target):
    assert actor.event(NAME, action, target, status=403)["error"]["message"] == "Child owner binding refused"


def check(binary, browser):
    source = Path(__file__).with_name("fixtures") / "nested-task-board.tsx"
    artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Nested task board"))
    with tempfile.TemporaryDirectory(prefix="row-nested-") as scratch, \
            tempfile.TemporaryDirectory(prefix="row-nested-op-", dir="/tmp") as socket:
        database, operator = Path(scratch) / "rows.sqlite", Path(socket)
        with host(binary, database, operator, 0) as (_, port):
            def epoch_from_argument(candidate):
                candidate["plan"]["events"]["moveTask"][-1]["fields"]["placement"] = {
                    "$": "arg", "name": "board"
                }

            def private_parent(candidate):
                candidate["plan"]["tables"]["boards"]["read"] = "issuer"
                relation = next(row for row in candidate["fieldLock"]["relations"] if row["name"] == "boards")
                relation["read"] = "issuer"

            def resurrects_parent(candidate):
                candidate["plan"]["events"]["renameBoard"].pop(0)

            rejected(operator, artifact, "forged-placement", epoch_from_argument)
            rejected(operator, artifact, "reused-parent", resurrects_parent)
            def absent_input(candidate):
                loader.child_node(candidate["display"]["template"], "Card")["inputs"] = {}

            def hidden_parent_input(candidate):
                loader.child_node(candidate["display"]["template"], "Card")["inputs"]["boardTitle"] = {
                    "parent": "issuer"
                }

            rejected(operator, artifact, "absent-input", absent_input)
            rejected(operator, artifact, "hidden-parent-input", hidden_parent_input)
            rejected(operator, artifact, "private-parent", private_parent)
            assert loader.install(operator, "default", NAME, json.dumps(artifact))["installed"]
            sample = Path(scratch) / source.name
            sample.write_text(source.read_text().replace(
                "boardTitle: board.title", 'boardTitle: "Separate application"'
            ))
            child = source.with_name("nested-task-card.child.tsx")
            sample.with_name(child.name).write_bytes(child.read_bytes())
            consumer = loader.compile_source(
                sample, source.with_suffix(".lock.json"), "Linked nested task board"
            )
            linked = loader.link_child(consumer, json.dumps(artifact), NAME, "Card")
            assert loader.install(operator, "default", "linked-nested-board", linked)["installed"]
            owner, member = Actor(port), Actor(port)
            for title in ("Alpha", "Beta"):
                owner.event(NAME, "addBoard", {"title": title})
            alpha, beta = [row["$key"] for row in owner.view(NAME)["sections"]]
            owner.event(NAME, "addTask", {"board": alpha, "title": "Shared task"})
            (row,) = member.view(NAME)["shown"]
            key = row["$key"]
            original = addressed(row)
            assert row["board"] == alpha and row["done"] is False and states(database) == {}
            refused(owner, "complete", original)
            refused(member, "complete", {**original, "id": key})
            observer, cookie = call(port, "/api/session?role=reader")
            assert observer["actor"]["role"] == "reader"
            view = call(port, f"/api/view?workload={NAME}", cookie.split(";")[0])[0]["view"]
            assert "$childBindings" not in view["shown"][0] and view["shown"][0]["done"] is False
            complete_id = str(uuid4())
            receipt = member.event(NAME, "complete", original, event_id=complete_id)
            assert shown(owner, key)["done"] is False and shown(member, key)["done"] is True
            assert len(states(database)) == 1

            owner.event(NAME, "renameBoard", {"id": alpha, "title": "Zulu"})
            assert [row["$key"] for row in member.view(NAME)["sections"]] == [beta, alpha]
            assert addressed(shown(member, key)) == original
            owner.event(NAME, "moveTask", {"id": key, "board": beta})
            moved = addressed(shown(member, key))
            assert moved != original and shown(member, key)["done"] is True
            refused(member, "clear", original)
            refused(member, "clear", {"$child": {**moved["$child"], "key": alpha}})
            owner.event(NAME, "moveTask", {"id": key, "board": alpha})
            returned = addressed(shown(member, key))
            assert returned not in (moved, original)
            refused(member, "clear", original)
            refused(member, "clear", moved)
            assert shown(member, key)["done"] is True

        with host(binary, database, operator, port):
            assert addressed(shown(member, key)) == returned
            assert shown(member, key)["done"] is True
            assert member.event(NAME, "complete", original, event_id=complete_id) == receipt
            member.event(NAME, "clear", returned)
            assert shown(member, key)["done"] is False
            owner.event(NAME, "removeBoard", {"id": alpha})
            assert "$childBindings" not in shown(member, key)
            assert len(states(database)) == 1
            owner.event(NAME, "renameBoard", {"id": alpha, "title": "Reused"}, status=422)
            refused(member, "complete", returned)
            owner.event(NAME, "moveTask", {"id": key, "board": beta})
            next_token = addressed(shown(member, key))
            assert next_token not in (original, moved, returned)
            member.event(NAME, "complete", next_token)
            owner.event(NAME, "removeTask", {"id": key})
            assert states(database) == {} and not member.view(NAME)["shown"]
            refused(member, "complete", next_token)
            if browser:
                subprocess.run([
                    "node", ROOT / "runtime/row-client/test/nested-occurrences.cjs",
                    f"http://127.0.0.1:{port}/?plan={NAME}",
                ], check=True)
                subprocess.run([
                    "node", ROOT / "runtime/row-client/test/nested-occurrences.cjs",
                    f"http://127.0.0.1:{port}/?plan=linked-nested-board",
                    "Separate application",
                ], check=True)
    print("Passed nested public placement, actor and owner binding, sparse lifecycle and reopen")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--no-browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), not args.no_browser)
