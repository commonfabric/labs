"""Verify live Home entries, selections, and favorites follow authenticated shared-room grants."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from view_subscription import subscribe

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, restore

ROOT = Path(__file__).resolve().parents[4]
HOME_DIGEST = "3a9cb60c3cc56940e100cd7a8777e51a3ef40b664e36dac57f5ba03fd9e62e35"


def room_command(actor, action, room, status=200, **fields):
    return call(actor.port, "/api/chat-rooms", actor.cookie, {
        "action": action, "room": room, **fields,
    }, status=status)[0]


def shared(view):
    return [room for room in view["rooms"] if room.get("sharedRoom")]


def check(binary, browser, prior):
    with tempfile.TemporaryDirectory(prefix="row-home-directory-") as folder:
        directory = Path(folder)
        database = directory / "home.sqlite"
        snapshot = directory / "before-removal.sqlite"
        source = ROOT / "row-patterns/playable/home.tsx"
        history = source.parent / "history"
        v4 = json.loads((history / "home-v4.json").read_bytes())
        catalog = directory / "v4.json"
        catalog.write_text(json.dumps([{
            "id": "home", "private": True, "predict": False, "file": str(source), "artifact": v4,
        }]))
        edit_id, favorite_id, select_id = str(uuid4()), str(uuid4()), str(uuid4())
        profile = {"name": "Member", "bio": "Retained"}
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(catalog)}):
            with running_server(binary, database) as port:
                owner, member, outsider = Actor(port), Actor(port), Actor(port)
                edited = member.event("home", "editProfile", profile, event_id=edit_id)
                member.event("home", "addRoom", {"title": "Library"})
                private, = member.view("home")["privateRooms"]
                member.event("home", "activateRoom", {"roomId": private["$key"]})
        prior = prior or history / "home-v5-private-directory.json"
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "home", prior], text=True,
        ))
        assert report["to"] == HOME_DIGEST
        room = str(uuid4())
        address = "shared:" + room
        option = {"roomId": address}
        save = {"roomId": private["$key"]}
        shared_favorite_id = str(uuid4())
        personal_favorite = {**private, "shared": False}
        general = {"$key": "general", "title": "General", "shared": True}
        shared_favorite = {"$key": address, "title": "Library", "shared": True, "sharedRoom": True}
        with running_server(binary, database, port):
            favorite = member.event("home", "addFavorite", save, event_id=favorite_id)
            room_command(owner, "create", room, title="Library")
            room_command(owner, "grant", room, member=member.id)
            old_lock = json.loads(prior.read_bytes())["fieldLock"]["revision"]
            assert bool(shared(member.view("home"))) == (old_lock == 8)
            old_denial_id = str(uuid4())
            old_denial = member.event("home", "addFavorite", option, status=422, event_id=old_denial_id)

        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "home"], text=True,
        ))
        assert report["from"] == report["to"] == HOME_DIGEST
        assert report["rewrittenRows"] == 0 and report["addedEvents"] == []

        with running_server(binary, database, port):
            assert member.event("home", "editProfile", profile, event_id=edit_id) == edited
            assert member.event("home", "addFavorite", save, event_id=favorite_id) == favorite
            expected = [{"$key": address, "title": "Library", "sharedRoom": True}]
            assert shared(owner.view("home")) == shared(member.view("home")) == expected
            assert shared(outsider.view("home")) == []
            untouched = call(port, "/api/view?workload=home", outsider.cookie)[0]
            assert member.view("home")["activeRoom"] == private["$key"]
            outsider.event("home", "activateRoom", option, status=422)
            outsider.view("fabrichat", instance=address, status=404)
            assert member.event("home", "addFavorite", option, status=422, event_id=old_denial_id) == old_denial
            outsider.event("home", "addFavorite", option, status=422)
            member.event("home", "addFavorite", {"roomId": "general"})
            expected_favorites = sorted([general, personal_favorite], key=lambda row: row["$key"])
            shared_receipt = member.event("home", "addFavorite", option, event_id=shared_favorite_id)
            member.event("home", "addFavorite", option)
            assert member.view("home")["favorites"] == sorted(
                [*expected_favorites, shared_favorite], key=lambda row: row["$key"]
            )
            assert owner.view("home")["favorites"] == []
            receipt = member.event("home", "activateRoom", option, event_id=select_id)
            assert member.view("home")["activeRoom"] == address
            owner.event("fabrichat", "send", {"text": "Members only"}, instance=address)
            backup(database, snapshot, binary=binary)

        with running_server(binary, database, port):
            assert member.event("home", "activateRoom", option, event_id=select_id) == receipt
            assert member.view("home")["activeRoom"] == address
            assert member.event("home", "addFavorite", option, event_id=shared_favorite_id) == shared_receipt
            assert shared_favorite in member.view("home")["favorites"]
            with subscribe(member, "home") as directory_feed, subscribe(
                member, "fabrichat", address
            ) as room_feed:
                assert room_feed.state["view"]["messages"][0]["text"] == "Members only"
                room_command(owner, "revoke", room, member=member.id)
                directory_feed.delta(directory_feed.revision + 1)
                assert shared(directory_feed.state["view"]) == []
                assert directory_feed.state["view"]["activeRoom"] is None
                assert directory_feed.state["view"]["favorites"] == expected_favorites
                assert room_feed.response.readline() == b""
                member.view("fabrichat", instance=address, status=404)
                member.event("home", "activateRoom", option, status=422)
                assert member.event("home", "activateRoom", option, event_id=select_id) == receipt
                assert member.view("home")["activeRoom"] is None
                room_command(owner, "grant", room, member=member.id)
                directory_feed.delta(directory_feed.revision + 1)
                assert shared(directory_feed.state["view"]) == expected
                assert directory_feed.state["view"]["favorites"] == expected_favorites
                assert member.event("home", "addFavorite", option, event_id=shared_favorite_id) == shared_receipt
                assert member.view("home")["favorites"] == expected_favorites
                assert directory_feed.state["view"]["activeRoom"] is None
                room_command(owner, "grant", room, member=member.id)
                assert call(port, "/api/view?workload=home", member.cookie)[0]["revision"] == directory_feed.revision
                assert call(port, "/api/view?workload=home", outsider.cookie)[0] == untouched
            member.event("home", "activateRoom", save)
            member.event("home", "addFavorite", option)
            assert shared_favorite in member.view("home")["favorites"]
            room_command(member, "leave", room)
            assert member.view("home")["activeRoom"] == private["$key"]
            assert shared(member.view("home")) == []
            member.view("fabrichat", instance=address, status=404)
            assert member.view("home")["privateRooms"] == [private]
            assert member.view("home")["favorites"] == expected_favorites
            assert shared(owner.view("home")) == expected
            room_command(owner, "grant", room, member=member.id)
            assert member.view("home")["favorites"] == expected_favorites
            if browser:
                browser_room = str(uuid4())
                room_command(owner, "create", browser_room, title="Workshop")
                subprocess.run(
                    ["node", "runtime/row-client/test/home-shared-directory.cjs", f"http://127.0.0.1:{port}/"],
                    input=json.dumps({
                        "room": browser_room, "memberId": member.id,
                        "ownerCookie": owner.cookie, "memberCookie": member.cookie,
                    }),
                    check=True, text=True, timeout=70, cwd=ROOT,
                )
        restore(snapshot, database, binary=binary)
        with running_server(binary, database, port):
            assert shared(member.view("home")) == []
            assert member.view("home")["activeRoom"] is None
            member.view("fabrichat", instance=address, status=404)
            assert member.event("home", "activateRoom", option, event_id=select_id) == receipt
            assert member.view("home")["favorites"] == expected_favorites
            assert member.event("home", "addFavorite", option, event_id=shared_favorite_id) == shared_receipt
            room_command(owner, "grant", room, member=member.id)
            assert member.view("home")["favorites"] == expected_favorites
            assert shared(member.view("home")) == expected
            assert member.view("home")["activeRoom"] is None
            assert member.view("fabrichat", instance=address)["messages"][0]["text"] == "Members only"
            member.event("home", "addFavorite", option)
            assert shared_favorite in member.view("home")["favorites"]
            member.event("home", "removeFavorite", option)
            assert member.view("home")["favorites"] == expected_favorites
    print("Home shared-room entries, selections, favorites, scope, upgrade and revocation passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--browser", action="store_true")
    parser.add_argument("--previous", type=Path, help="Historical Home V5 artifact with lock revision 7 or 8")
    args = parser.parse_args()
    check(args.server.resolve(), args.browser, args.previous.resolve() if args.previous else None)
