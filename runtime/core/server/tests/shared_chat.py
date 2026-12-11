"""Verify two local FabriChat members and an outsider against the normal host APIs."""

import argparse
from pathlib import Path
import sys
import tempfile
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from view_subscription import subscribe

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, restore


def rooms(actor, command=None, status=200):
    return call(actor.port, "/api/chat-rooms", actor.cookie, command, status=status)[0]


def check(binary, browser=False):
    with tempfile.TemporaryDirectory(prefix="row-shared-chat-") as folder:
        directory = Path(folder)
        database = directory / "chat.sqlite"
        snapshot = directory / "before-revoke.sqlite"
        room = str(uuid4())
        instance = "shared:" + room
        create = {"action": "create", "room": room, "title": "Study group"}
        with running_server(binary, database) as port:
            call(port, "/api/chat-rooms", status=401)
            owner, peer, outsider = [Actor(port) for _ in range(3)]
            owner.event("fabrichat", "send", {"text": "In General"})
            assert all(not rooms(actor)["rooms"] for actor in (owner, peer, outsider))
            before = rooms(owner, create)
            assert rooms(owner, create) == before
            rooms(peer, create, status=409)
            grant = {"action": "grant", "room": room, "member": peer.id}
            rooms(peer, {**grant, "member": outsider.id}, status=404)
            rooms(owner, {**grant, "member": str(uuid4())}, status=422)
            assert peer.view("fabrichat", instance=instance, status=404) is None
            outsider.event("fabrichat", "send", {"text": "Never granted"}, instance=instance, status=404)
            with subscribe(outsider, "fabrichat", instance, status=404):
                pass

            rooms(owner, grant)
            assert rooms(peer)["rooms"] == [{"id": room, "title": "Study group", "owner": False}]
            assert rooms(outsider)["rooms"] == []
            assert peer.view("fabrichat", instance=instance)["messages"] == []
            observer, cookie = call(port, "/api/session?role=reader")
            rooms(owner, {**grant, "member": observer["actor"]["id"]})
            token = cookie.split(";")[0]
            call(port, "/api/event", token, {
                "id": str(uuid4()), "workload": "fabrichat", "instance": instance,
                "action": "send", "args": {"text": "Refused"},
            }, status=403)
            backup(database, snapshot, binary=binary)
            with subscribe(peer, "fabrichat", instance) as feed:
                owner.event("fabrichat", "send", {"text": "Shared history"}, instance=instance)
                feed.delta(1)
                root, = feed.state["view"]["messages"]
                admitted, _ = call(
                    port, "/api/view?" + urlencode({"workload": "fabrichat", "instance": instance}),
                    token,
                )
                assert admitted["view"]["messages"] == [root]
                peer.event("fabrichat", "reply", {"text": "Joined", "rootId": root["$key"]}, instance=instance)
                feed.delta(2)
                reply = feed.state["view"]["messages"][1]
                owner.event("fabrichat", "editMessage", {
                    "messageId": reply["$key"], "text": "The room owner cannot edit a member",
                }, instance=instance, status=422)
                mark = {"messageId": root["$key"], "emoji": "👍", "present": True}
                owner.event("fabrichat", "setReaction", mark, instance=instance)
                feed.delta(3)
                visible, _ = call(
                    port, "/api/view?" + urlencode({"workload": "fabrichat", "instance": instance}),
                    token,
                )
                assert visible["view"]["reactions"] == [{
                    "issuer": owner.id, "messageId": root["$key"], "emoji": "👍",
                }]
                call(port, "/api/event", token, {
                    "id": str(uuid4()), "workload": "fabrichat", "instance": instance,
                    "action": "setReaction", "args": mark,
                }, status=403)
                thread = "/api/collection-thread?" + urlencode({
                    "workload": "fabrichat", "relation": "messages",
                    "root": root["$key"], "instance": instance,
                })
                call(port, thread, outsider.cookie, status=404)
                thread_reply = call(port, thread, peer.cookie)[0]
                assert [row["text"] for row in thread_reply["view"]["messages"]] == [
                    "Shared history", "Joined",
                ]
                rooms(owner, {**grant, "action": "revoke"})
                assert feed.response.readline() == b"", "Revoked live stream remained open"
            owner.event("fabrichat", "send", {"text": "After revocation"}, instance=instance)
            call(port, thread, peer.cookie, status=404)
            peer.event("fabrichat", "send", {"text": "Denied"}, instance=instance, status=404)
            with subscribe(peer, "fabrichat", instance, status=404):
                pass
            assert peer.view("fabrichat")["messages"][0]["text"] == "In General"

        with running_server(binary, database, port):
            assert rooms(peer)["rooms"] == []
            assert [row["text"] for row in owner.view("fabrichat", instance=instance)["messages"]] == [
                "Shared history", "Joined", "After revocation",
            ]
        restore(snapshot, database, binary=binary)
        with running_server(binary, database, port):
            assert rooms(owner)["rooms"][0]["id"] == room
            assert rooms(peer)["rooms"] == []
            peer.view("fabrichat", instance=instance, status=404)
            rooms(owner, grant)
            assert peer.view("fabrichat", instance=instance)["roomTitle"] == "Study group"
    print("Verified addressed shared FabriChat membership, live closure on revoke, and fail-closed restore")
    if browser:
        import subprocess
        with tempfile.TemporaryDirectory(prefix="row-shared-chat-browser-") as folder:
            with running_server(binary, Path(folder) / "chat.sqlite") as port:
                root = Path(__file__).resolve().parents[4]
                subprocess.run(
                    ["node", "runtime/row-client/test/shared-chat.cjs", f"http://127.0.0.1:{port}/"],
                    cwd=root, check=True, timeout=40,
                )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), args.browser)
