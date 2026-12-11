"""Exercise one checked local roster projection in a differently named private directory."""

import argparse
import json
import os
import subprocess
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory

from http_acceptance import Actor
from installed_pattern import ROOT, host, loader
from named_room_admission import WORKLOAD, bind, grant, install, room
from presentation_cutover import artifact_file, catalog
from shared_chat import backup, restore, rooms
from view_subscription import read_frame, subscribe

DIRECTORY = "cabinet-directory"
SOURCE = ROOT / "row-patterns/samples/cabinet-directory.tsx"


def check(binary, browser=False):
    with TemporaryDirectory(dir="/tmp", prefix="row-cabinets-") as temp:
        directory = Path(temp)
        database, operator = directory / "rows.sqlite", directory / "op"
        snapshot = directory / "snapshot.sqlite"
        artifact = json.loads(loader.compile_source(SOURCE, SOURCE.with_suffix(".lock.json"), "Cabinets"))
        artifact["roomDirectory"] = {
            "destination": WORKLOAD, "relation": "admitted", "rooms": "supplied",
            "selection": "focused", "favorites": "saved", "selectionRelation": "pointer",
            "favoriteRelation": "pins", "referenceField": "cabinet", "argument": "cabinet",
            "select": "choose", "favorite": "remember",
        }
        entries = catalog(binary)
        entry = {"id": DIRECTORY, "file": str(SOURCE), "private": True, "predict": False,
                 "artifact": artifact,
                 "personalRoomSource": {
                     "destination": WORKLOAD, "relation": "owned", "idField": "token",
                     "titleField": "caption",
                 }}
        current = artifact_file(directory, "cabinet-catalog", [*entries, entry])

        with host(binary, database, operator, 0, catalog=current) as (_, port):
            install(operator)
            owner, member, outsider = [Actor(port) for _ in range(3)]
            key, instance = room(owner, "Shared collection")
            secret, _ = room(owner, "Owner only")
            bind(owner, secret)
            command = grant(owner, key, member.id)
            blank = {"supplied": [], "focused": None, "saved": [], "personal": []}
            assert member.view(DIRECTORY) == outsider.view(DIRECTORY) == blank
            denied = member.event(DIRECTORY, "choose", {"cabinet": instance}, status=422)
            assert denied is None or not denied["ok"]
            with subscribe(member, DIRECTORY) as subscription:
                bind(owner, key)
                update = subscription.delta(subscription.revision + 1)
                assert update
                assert subscription.state["view"]["supplied"][0]["title"] == "Shared collection"
            card = {"$key": instance, "title": "Shared collection", "sharedRoom": True}
            assert member.view(DIRECTORY)["supplied"] == [card]
            assert len(owner.view(DIRECTORY)["supplied"]) == 2
            assert outsider.view(DIRECTORY) == blank
            member.event(DIRECTORY, "choose", {"cabinet": instance})
            member.event(DIRECTORY, "remember", {"cabinet": instance})
            assert member.view(DIRECTORY) == {**blank, "supplied": [card], "saved": [card], "focused": instance}
            assert owner.view(DIRECTORY)["saved"] == []
            member.event(WORKLOAD, "record", {"label": "Bound room data"}, instance=instance)
            owner.event(DIRECTORY, "establish", {"title": "Personal collection"})
            [own] = owner.view(DIRECTORY)["personal"]
            personal = own["$key"]
            assert personal.startswith("cfrow1:")
            assert member.view(DIRECTORY)["personal"] == outsider.view(DIRECTORY)["personal"] == []
            assert member.view(WORKLOAD, instance=personal, status=404) is None
            owner.event(WORKLOAD, "record", {"label": "Private cabinet data"}, instance=personal)
            assert owner.view(WORKLOAD, instance=personal)["roomTitle"] == "Personal collection"
            assert owner.view("fabrichat", instance=personal, status=404) is None
            if browser:
                root = Path(__file__).resolve().parents[4]
                subprocess.run(
                    ["node", "runtime/row-client/test/room-directory.cjs", f"http://127.0.0.1:{port}/"],
                    input=json.dumps({"owner": owner.cookie, "outsider": outsider.cookie, "id": key, "personal": personal}),
                    text=True, timeout=60, check=True, cwd=root,
                )
            backup(database, snapshot, binary=binary)
            with subscribe(member, DIRECTORY) as subscription:
                rooms(owner, {**command, "action": "revoke"})
                subscription.delta(subscription.revision + 1)
                assert subscription.state["view"] == blank
            assert member.view(WORKLOAD, instance=instance, status=404) is None
            member.event(DIRECTORY, "remember", {"cabinet": instance}, status=422)

        restore(snapshot, database, binary=binary)
        with host(binary, database, operator, port, catalog=current):
            assert member.view(DIRECTORY) == blank
            rooms(owner, command)
            assert member.view(DIRECTORY) == {**blank, "supplied": [card]}
            assert member.view(WORKLOAD, instance=instance)["entries"][0]["label"] == "Bound room data"
            assert owner.view(WORKLOAD, instance=personal)["entries"][0]["label"] == "Private cabinet data"
            assert member.view(WORKLOAD, instance=personal, status=404) is None
            with subscribe(owner, WORKLOAD, personal) as live:
                owner.event(DIRECTORY, "relabel", {"cabinet": personal, "title": "Renamed cabinet"})
                label = read_frame(live.response)
                assert label["kind"] == "snapshot" and label["revision"] == live.revision, label
                assert label["actor"]["id"] == owner.id and label["view"]["roomTitle"] == "Renamed cabinet"
                owner.event(DIRECTORY, "retire", {"cabinet": personal})
                assert all(line.startswith(b":") for line in live.response.read().splitlines() if line.strip())
            owner.view(WORKLOAD, instance=personal, status=404)
        duplicate = {**entry, "id": "another-directory"}
        conflicting = artifact_file(directory, "duplicate-personal-source", [*entries, entry, duplicate])
        result = subprocess.run(
            [binary, database, "0"], env={**os.environ, "CF_ROW_CATALOG": str(conflicting)},
            capture_output=True, text=True, timeout=10,
        )
        assert result.returncode and "The personal room destination already has a checked source" in result.stderr
        with host(binary, database, operator, 0, catalog=current) as (_, port):
            assert Actor(port).view(DIRECTORY) == blank
        rebased = deepcopy(entry)
        rebased["personalRoomSource"]["destination"] = "ordinary-notebook"
        changed = artifact_file(directory, "changed-personal-source", [*entries, rebased])
        result = subprocess.run(
            [binary, database, "0"], env={**os.environ, "CF_ROW_CATALOG": str(changed)},
            capture_output=True, text=True, timeout=10,
        )
        assert result.returncode and "The stored personal room source has a different binding" in result.stderr, result.stderr
        # A public/predictable consumer may never receive actor roster data.
        bad = deepcopy(entry)
        bad["private"] = False
        incorrect = artifact_file(directory, "public-directory", [*entries, bad])
        result = subprocess.run([binary, directory / "public.sqlite", "0"],
                     env={**os.environ, "CF_ROW_CATALOG": str(incorrect)},
                     capture_output=True, text=True, timeout=10)
        assert result.returncode and "Invalid checked room directory" in result.stderr
    print("Independent private directory and room workload verified bound routing, revoke, and restore")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.browser)
