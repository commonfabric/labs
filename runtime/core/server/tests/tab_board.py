"""Qualify a live public frame with independent authored selectors in two tabs."""

from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from tab_draft import resources
from many_spaces import session
from labeled_vote import install as install_labeled


def rejects(operator, artifact, slug, mutate):
    envelope = json.loads(artifact)
    mutate(envelope)
    try:
        loader.install(operator, "default", slug, json.dumps(envelope))
    except ValueError:
        return
    raise AssertionError(f"Installed an unsafe mixed pattern: {slug}")


def capture_local_in_durable_form(artifact):
    form = next(node for node in artifact["display"]["template"][0]["children"]
                if isinstance(node, dict) and node.get("tag") == "form")
    form["action"]["args"]["group"] = {"slot": "group"}


def check(binary, browser):
    source = ROOT / "row-patterns/samples/tab-board.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Tab board")
    envelope = json.loads(artifact)
    assert set(envelope["plan"]["events"]) == {"file"}
    assert set(envelope["sessionPlan"]["events"]) == {"openGroup"}
    assert envelope["sessionInputs"] == ["records"]
    named_spaces(binary, artifact)
    protected_scope(binary, artifact)
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-tab-board-") as folder:
        database, operator = Path(folder) / "rows.sqlite", Path(folder) / "op"
        with host(binary, database, operator, 0) as (_, port):
            assert loader.install(operator, "default", "tab-board", artifact)["installed"]
            rejects(operator, artifact, "private-input", lambda value:
                    value["sessionPlan"]["tables"]["records"].update(read="self"))
            rejects(operator, artifact, "local-host-crossing", lambda value:
                    value["sessionPlan"]["events"].update(openGroup=value["plan"]["events"]["file"]))
            rejects(operator, artifact, "durable-template-capture", capture_local_in_durable_form)
            rejects(operator, artifact, "browser-activation", lambda value:
                    next(node for node in value["display"]["template"][0]["children"]
                         if isinstance(node, dict) and node.get("tag") == "button")["action"].update(
                            activation="browser"))
            rejects(operator, artifact, "external-effect", lambda value:
                    value["plan"]["events"]["file"].append({
                        "op": "schedule", "sink": "loopback", "site": "0" * 64, "payload": "Data"
                    }))
            for slug, mutator in [
                ("opaque-host-input", lambda value: value["plan"]["view"]["records"].update(
                    sort=[{"field": "title"}])),
                ("accidental-truncation", lambda value: value["plan"]["view"]["records"].update(limit=100)),
            ]:
                rejects(operator, artifact, slug, mutator)

            overflow = json.loads(artifact)
            overflow["plan"]["initial"] = {"records": {
                f"seed-{i}": {"title": str(i), "group": "South"} for i in range(101)
            }}
            assert loader.install(operator, "default", "overflow-board", json.dumps(overflow))["installed"]

            byte_overflow = json.loads(artifact)
            byte_overflow["plan"]["initial"] = {"records": {
                f"wide-{i}": {"title": "A" * 4096, "group": "South"} for i in range(17)
            }}
            assert loader.install(operator, "default", "wide-board", json.dumps(byte_overflow))["installed"]
            north = {"title": "Northern seed", "group": "North"}
            south = {"title": "Southern seed", "group": "South"}
            seed = str(uuid4())
            actor = Actor(port)
            original = actor.event("tab-board", "file", north, event_id=seed)
            actor.event("tab-board", "file", south)
            assert len(actor.view("tab-board")["records"]) == 2
            actor.event("tab-board", "openGroup", {"group": "South"}, status=400)
            call(port, "/api/view?workload=overflow-board", actor.cookie, status=409)
            call(port, "/api/view?workload=wide-board", actor.cookie, status=409)
            _, reader_cookie = call(port, "/api/session?role=reader")
            call(port, "/api/event", reader_cookie.split(";")[0], {
                "id": str(uuid4()), "workload": "tab-board", "action": "file", "args": south
            }, status=403)
            descriptor, _ = call(port, "/api/descriptor?workload=tab-board")
            assert descriptor["sessionPlan"] == envelope["sessionPlan"]
            first, _ = call(port, "/api/first?workload=tab-board&existing=true", actor.cookie)
            (north_row,) = (row for row in first["view"]["records"] if row["group"] == "North")
            assert first["sessionDefaults"] == {
                "group": "North", "cards": [{"$key": north_row["$key"], "title": "Northern seed"}],
            }, first["sessionDefaults"]
            assert first["view"]["records"] == actor.view("tab-board")["records"]
            path = "/plans/tab-board.json?digest=" + descriptor["digest"]
            host_plan, _ = call(port, path, actor.cookie)
            client_plan, _ = call(port, path + "&stage=session", actor.cookie)
            assert host_plan == envelope["plan"] and client_plan == envelope["sessionPlan"]
            if browser:
                subprocess.run(
                    ["node", "runtime/row-client/test/tab-board.cjs", f"http://127.0.0.1:{port}/"],
                    cwd=ROOT, check=True,
                )
            print(json.dumps({
                **resources(port),
                "publicInputFrameBytes": len(json.dumps(actor.view("tab-board"), separators=(",", ":")).encode()),
                "sessionPlanBytes": len(json.dumps(descriptor["sessionPlan"], separators=(",", ":")).encode()),
            }))
        expected = 3 if browser else 2
        with closing(sqlite3.connect(database)) as connection:
            assert connection.execute(
                "SELECT relation,count(*) FROM rows WHERE workload='tab-board' GROUP BY relation"
            ).fetchall() == [("records", expected)]
            assert connection.execute(
                "SELECT action,count(*) FROM receipts WHERE workload='tab-board' GROUP BY action"
            ).fetchall() == [("file", expected)]
        with host(binary, database, operator, port):
            assert actor.event("tab-board", "file", north, event_id=seed) == original
            assert len(actor.view("tab-board")["records"]) == expected


def named_spaces(binary, artifact):
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-tab-spaces-") as folder:
        root = Path(folder)
        spaces = root / "spaces"
        spaces.mkdir()
        (spaces / "spaces.json").write_text(json.dumps({"spaces": ["brook", "ridge"]}))
        with host(binary, spaces, root / "op", 0) as (_, port):
            actors = {}
            for name in ["brook", "ridge"]:
                assert loader.install(root / "op", name, "tab-board", artifact)["installed"]
                prefix, cookie, _ = actors[name] = session(port, name)
                call(port, prefix + "/event", cookie, {
                    "id": str(uuid4()), "workload": "tab-board", "action": "file",
                    "args": {"group": "North", "title": name},
                })
            for name, other in [("brook", "ridge"), ("ridge", "brook")]:
                prefix, cookie, _ = actors[name]
                _, cross_space_cookie, _ = actors[other]
                route = prefix + "/view?workload=tab-board"
                view, _ = call(port, route, cookie)
                assert [record["title"] for record in view["view"]["records"]] == [name]
                call(port, route, cross_space_cookie, status=401)
                first_route = prefix + "/first?workload=tab-board&existing=true"
                first, _ = call(port, first_route, cookie)
                assert [row["title"] for row in first["sessionDefaults"]["cards"]] == [name]
                call(port, first_route, cross_space_cookie, status=401)



def protected_scope(binary, board):
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-tab-label-") as folder:
        root = Path(folder)
        with host(binary, root / "data.sqlite", root / "op", 0) as (_, port):
            assert loader.install(root / "op", "default", "tab-board", board)["installed"]
            actor = Actor(port)
            source = ROOT / "row-patterns/samples/labeled-vote.ts"
            label = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Vote"))
            label["observation"] = json.loads(source.with_suffix(".observation.json").read_text())
            assert install_labeled(root / "op", actor.id, label)["installed"]
            call(port, "/api/view?workload=tab-board", actor.cookie, status=403)
            call(port, "/api/first?workload=tab-board&existing=true", actor.cookie, status=403)
            actor.event("tab-board", "file", {"group": "North", "title": "Denied"}, status=403)


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(), "--browser" in sys.argv)
