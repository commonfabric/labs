"""Test the existing roster with an independently installed room workload."""

import argparse
import json
import sqlite3
from pathlib import Path
import subprocess
import sys
import tempfile
from uuid import uuid4

from attachment_view import SOURCE
from http_acceptance import Actor, call
from installed_pattern import ROOT, SERVER, host, loader
from shared_chat import backup, restore, rooms
from view_subscription import route, subscribe

WORKLOAD = "room-notebook"
UNDECLARED = "ordinary-notebook"


def room(owner, title):
    key = str(uuid4())
    rooms(owner, {"action": "create", "room": key, "title": title})
    return key, "shared:" + key


def grant(owner, key, member):
    command = {"action": "grant", "room": key, "member": member}
    rooms(owner, command)
    return command


def bind(owner, key, workload=WORKLOAD, status=200):
    return rooms(owner, {"action": "bindWorkload", "room": key, "workload": workload}, status=status)


def install(operator):
    lock = SOURCE.with_suffix(".lock.json")
    artifact = loader.compile_source(SOURCE, lock, "Ordinary Notebook")
    loader.install(operator, "default", UNDECLARED, artifact)
    installed = json.loads(subprocess.check_output([
        sys.executable, "-B", SERVER / "install-pattern.py", "--operator-dir", operator,
        "--id", WORKLOAD, "--title", "Room Notebook", "--room-admission", "ownerSelectedRoster",
        SOURCE.resolve(), lock.resolve(),
    ], text=True))
    assert installed["installed"]


def scoped_rooms(actor, workload=WORKLOAD, command=None, status=200):
    return call(actor.port, f"/api/chat-rooms?workload={workload}", actor.cookie, command, status=status)[0]


def check(binary, browser):
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-room-admit-") as folder:
        folder = Path(folder)
        db, operator = folder / "rows.sqlite", folder / "op"
        snapshot = folder / "roof.sqlite"
        with host(binary, db, operator, 0) as (_, port):
            install(operator)
            owner, member, outsider = [Actor(port) for _ in range(3)]
            reader, reader_cookie = call(port, "/api/session?role=reader")
            reader_cookie = reader_cookie.split(";")[0]
            reader_id = reader["actor"]["id"]
            key, instance = room(owner, "Study")
            quiet_key, quiet = room(owner, "Quiet")
            owner.event(WORKLOAD, "record", {"label": "Public partition"})
            assert owner.view(WORKLOAD, instance=instance, status=404) is None
            bind(outsider, key, status=404)
            bind(owner, key, UNDECLARED, status=404)
            assert scoped_rooms(owner)["rooms"] == []
            assert any(room["id"] == key for room in scoped_rooms(owner)["bindable"])
            scoped_rooms(owner, UNDECLARED, status=404)
            scoped_rooms(owner, command={"action": "bindWorkload", "room": key, "workload": "fabrichat"}, status=404)
            scoped_rooms(owner, command={"action": "grant", "room": key, "member": member.id}, status=404)
            grant_command = grant(owner, key, member.id)
            assert scoped_rooms(member)["bindable"] == scoped_rooms(member)["rooms"] == []

            grant(owner, key, reader_id)
            grant(owner, quiet_key, member.id)
            bind(member, key, status=404)
            call(port, "/api/chat-rooms", reader_cookie, {
                "action": "bindWorkload", "room": key, "workload": WORKLOAD,
            }, status=403)
            assert member.view(WORKLOAD, instance=instance, status=404) is None
            assert bind(owner, key) == bind(owner, key)
            bind(owner, quiet_key)
            assert {room["id"] for room in scoped_rooms(member)["rooms"]} == {key, quiet_key}
            assert scoped_rooms(outsider)["rooms"] == []
            assert scoped_rooms(owner)["bindable"] == []
            assert call(port, f"/api/first?workload={WORKLOAD}", member.cookie)[0]["roomDirectory"]
            assert "roomDirectory" not in call(port, f"/api/first?workload={UNDECLARED}", member.cookie)[0]

            assert owner.view(WORKLOAD, instance=instance)["entries"] == []
            assert owner.view(WORKLOAD)["entries"][0]["label"] == "Public partition"
            assert outsider.view(WORKLOAD, instance=instance, status=404) is None
            assert owner.view(UNDECLARED, instance=instance, status=404) is None
            with subscribe(outsider, WORKLOAD, instance, status=404):
                pass

            owner.event("home", "addRoom", {"title": "Owner only"})
            private = owner.view("home")["privateRooms"][0]["$key"]
            for workload, actor in ((WORKLOAD, owner), (WORKLOAD, member), ("fabrichat", member)):
                assert actor.view(workload, instance=private, status=404) is None
            owner.event("fabrichat", "send", {"text": "Private old route"}, instance=private)
            assert owner.view("fabrichat", instance=private)["messages"][0]["text"] == "Private old route"

            event = str(uuid4())
            note, second = {"label": "Study specimen"}, {"label": "Quiet specimen"}
            with (
                subscribe(member, "fabrichat", instance) as legacy,
                subscribe(member, WORKLOAD, instance) as study,
                subscribe(member, WORKLOAD, quiet) as neighbor,
            ):
                receipt = member.event(WORKLOAD, "record", note, instance=instance, event_id=event)
                study.delta(receipt["revision"])
                other_receipt = member.event(WORKLOAD, "record", second, instance=quiet, event_id=event)
                neighbor.delta(other_receipt["revision"])
                admitted, _ = call(port, route("view", WORKLOAD, instance), reader_cookie)
                assert admitted["view"]["entries"][0]["label"] == note["label"]
                call(port, "/api/event", reader_cookie, {
                    "id": str(uuid4()), "workload": WORKLOAD, "instance": instance,
                    "action": "record", "args": note,
                }, status=403)
                backup(db, snapshot, binary=binary)
                rooms(owner, {**grant_command, "action": "revoke"})
                assert legacy.response.readline() == b""
                assert study.response.readline() == b""
                member.event(WORKLOAD, "record", note, instance=instance, event_id=event, status=404)
                update = owner.event(WORKLOAD, "record", {"label": "Quiet still admitted"}, instance=quiet)
                neighbor.delta(update["revision"])
                assert len(neighbor.state["view"]["entries"]) == 2
            assert member.view(WORKLOAD, instance=instance, status=404) is None

        restore(snapshot, db, binary=binary)
        with host(binary, db, operator, port):
            assert member.view(WORKLOAD, instance=instance, status=404) is None
            assert member.view(WORKLOAD, instance=quiet, status=404) is None
            assert owner.view(WORKLOAD, instance=instance)["entries"][0]["label"] == note["label"]
            rooms(owner, grant_command)
            grant(owner, quiet_key, member.id)
            assert member.event(WORKLOAD, "record", note, instance=instance, event_id=event) == receipt
            assert member.event(WORKLOAD, "record", second, instance=quiet, event_id=event) == other_receipt
            assert len(member.view(WORKLOAD, instance=instance)["entries"]) == 1
            assert len(member.view(WORKLOAD, instance=quiet)["entries"]) == 1
        with sqlite3.connect(db) as store:
            store.execute("INSERT INTO crr_label_position VALUES('protected-fixture',1,0)")
        with host(binary, db, operator, port):
            scoped_rooms(owner, status=404)
            scoped_rooms(owner, command={"action": "revoke", "room": key, "member": member.id}, status=404)
            assert "roomDirectory" not in call(port, f"/api/first?workload={WORKLOAD}", owner.cookie)[0]
            assert scoped_rooms(member, "fabrichat")["rooms"]
            assert rooms(member)["rooms"]
        if browser:
            with host(binary, folder / "browser.sqlite", operator, 0) as (_, port):
                install(operator)
                subprocess.run(
                    ["node", "runtime/row-client/test/shared-room-workloads.cjs", f"http://127.0.0.1:{port}/"],
                    cwd=ROOT, check=True, timeout=60,
                )
    print("Room owner binding, two scoped receipts, two revoke notices and restoration fence passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), args.browser)
