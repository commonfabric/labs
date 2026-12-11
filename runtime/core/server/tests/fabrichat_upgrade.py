"""Preserve original whitespace for new FabriChat sends after a stopped upgrade."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4
from urllib.parse import urlencode

from chat_files import PNG, request, upload
from http_acceptance import Actor, call, running_server


def check(binary):
    root = Path(__file__).resolve().parents[4]
    source = root / "row-patterns/playable/fabrichat.tsx"
    with tempfile.TemporaryDirectory(prefix="row-fabrichat-body-") as folder:
        directory = Path(folder)
        database = directory / "chat.sqlite"
        predecessor = directory / "predecessor.json"
        legacy = json.loads((source.parent / "history/fabrichat-v2.json").read_bytes())
        # Keep the room directory available for named scopes in the old catalog.
        catalog = Path(subprocess.check_output([binary, "--catalog-path"], text=True).strip())
        shipped = json.loads(catalog.read_bytes())
        entries = [
            {
                "id": "fabrichat", "private": False, "predict": False,
                "file": str(source), "artifact": legacy,
            },
        ]
        entries.append(next(row for row in shipped if row["id"] == "home"))
        predecessor.write_text(json.dumps(entries))
        old = {"text": "  Prior text  "}
        event_id = str(uuid4())
        with patch.dict(os.environ, {"CF_ROW_CATALOG": str(predecessor)}):
            with running_server(binary, database) as port:
                writer, peer = Actor(port), Actor(port)
                receipt = writer.event("fabrichat", "send", old, event_id=event_id)
                writer.event("home", "addRoom", {"title": "Personal"})
                room, = writer.view("home")["privateRooms"]
                instance = room["$key"]
                writer.event("fabrichat", "send", old, instance=instance)
                public_before = writer.view("fabrichat")
                private_before = writer.view("fabrichat", instance=instance)
                assert [row["text"] for row in public_before["messages"]] == ["Prior text"]
                assert [row["text"] for row in private_before["messages"]] == ["Prior text"]

        with running_server(binary, database, port):
            assert writer.view("fabrichat") == public_before
            assert writer.view("fabrichat", instance=instance) == private_before
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "fabrichat"], text=True,
        ))
        assert report["rewrittenRows"] == 0 and report["from"] != report["to"]
        text = "  A line\n" + "α" * 2300 + "  "
        with running_server(binary, database, port):
            assert writer.view("fabrichat") == public_before
            assert writer.view("fabrichat", instance=instance) == private_before
            assert writer.event("fabrichat", "send", old, event_id=event_id) == receipt
            root_id = public_before["messages"][0]["$key"]
            writer.event("fabrichat", "send", {"text": " \t\n "}, status=422)
            peer.event("fabrichat", "reply", {"rootId": root_id, "text": "  "}, status=422)
            writer.event("fabrichat", "send", {"text": text}, instance=instance)
            peer.event("fabrichat", "reply", {"rootId": root_id, "text": text})
            assert peer.view("fabrichat", instance=instance, status=404) is None
        with running_server(binary, database, port):
            row = writer.view("fabrichat", instance=instance)["messages"][-1]
            assert row["issuer"] == writer.id and row["text"] == text
            reply = writer.view("fabrichat")["messages"][-1]
            assert reply["issuer"] == peer.id and reply["replyTo"] == root_id
            assert reply["text"] == text
            old_public = writer.view("fabrichat")["messages"]
            old_private = writer.view("fabrichat", instance=instance)["messages"]
            reaction = {"messageId": root_id, "emoji": "👍", "present": True}
            writer.event("fabrichat", "setReaction", reaction, status=422)

        def durable():
            with sqlite3.connect(database) as db:
                return [
                    db.execute(f"SELECT * FROM {table} ORDER BY 1,2,3").fetchall()
                    for table in ("rows", "receipts", "row_attachment_files")
                ]

        stored = durable()
        next_report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "fabrichat"], text=True,
        ))
        assert next_report["from"] == report["to"]
        assert next_report["rewrittenRows"] == 0 and next_report["addedEvents"] == ["setReaction"]
        assert durable() == stored

        with running_server(binary, database, port):
            view = writer.view("fabrichat")
            assert view["messages"] == old_public and view["reactions"] == []
            assert writer.view("fabrichat", instance=instance)["messages"] == old_private
            writer.event("fabrichat", "setReaction", {**reaction, "emoji": "text"}, status=422)
            writer.event("fabrichat", "setReaction", reaction, instance=instance, status=422)
            private = {**reaction, "messageId": old_private[0]["$key"]}
            peer.event("fabrichat", "setReaction", private, instance=instance, status=404)
            writer.event("fabrichat", "setReaction", private, instance=instance)
            exact = str(uuid4())
            original = writer.event("fabrichat", "setReaction", reaction, event_id=exact)
            assert writer.event("fabrichat", "setReaction", reaction, event_id=exact) == original
            assert writer.event("fabrichat", "setReaction", reaction) == original
            peer.event("fabrichat", "setReaction", {**reaction, "present": False})
            assert len(peer.view("fabrichat")["reactions"]) == 1
            peer.event("fabrichat", "setReaction", reaction)
            reply_mark = {**reaction, "messageId": reply["$key"], "emoji": "🎉"}
            peer.event("fabrichat", "setReaction", reply_mark)
            writer.event("fabrichat", "send", {"text": "Unrelated root"})
            other_root = writer.view("fabrichat")["messages"][-1]["$key"]
            writer.event("fabrichat", "setReaction", {**reaction, "messageId": other_root})
            thread = "/api/collection-thread?" + urlencode({
                "workload": "fabrichat", "relation": "messages", "root": root_id,
            })
            selected, _ = call(port, thread, peer.cookie)
            assert {row["messageId"] for row in selected["view"]["reactions"]} == {root_id, reply["$key"]}

        with running_server(binary, database, port):
            current = writer.view("fabrichat")["reactions"]
            assert {row["issuer"] for row in current if row["messageId"] == root_id} == {writer.id, peer.id}
            peer.event("fabrichat", "setReaction", {**reaction, "present": False})
            remaining = writer.view("fabrichat")["reactions"]
            assert [row["issuer"] for row in remaining if row["messageId"] == root_id] == [writer.id]
            assert writer.view("fabrichat", instance=instance)["reactions"] == [
                {"issuer": writer.id, "messageId": old_private[0]["$key"], "emoji": "👍"},
            ]
            before_edit = writer.view("fabrichat")
            edit = {"messageId": root_id, "text": "  First edit\n  "}
            writer.event("fabrichat", "editMessage", edit, status=422)

        stored = durable()
        edit_report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "fabrichat"], text=True,
        ))
        assert edit_report["from"] == next_report["to"]
        assert edit_report["rewrittenRows"] == 0 and edit_report["addedEvents"] == ["editMessage"]
        assert durable() == stored

        with running_server(binary, database, port):
            assert writer.view("fabrichat") == {**before_edit, "messageEdits": [], "files": []}
            peer.event("fabrichat", "editMessage", edit, status=422)
            writer.event("fabrichat", "editMessage", {**edit, "text": "  "}, status=422)
            writer.event("fabrichat", "editMessage", edit, instance=instance, status=422)
            peer.event("fabrichat", "editMessage", {
                **edit, "messageId": old_private[0]["$key"],
            }, instance=instance, status=404)
            _, read_cookie = call(port, "/api/session?role=reader")
            call(port, "/api/event", read_cookie.split(";")[0], {
                "id": str(uuid4()), "workload": "fabrichat", "action": "editMessage",
                "args": edit,
            }, status=403)
            assert writer.view("fabrichat") == {**before_edit, "messageEdits": [], "files": []}
            edit_id = str(uuid4())
            first_edit = writer.event("fabrichat", "editMessage", edit, event_id=edit_id)
            assert writer.event("fabrichat", "editMessage", edit, event_id=edit_id) == first_edit
            peer.event("fabrichat", "editMessage", {
                "messageId": reply["$key"], "text": "  Revised reply  ",
            })
            after_edit = writer.view("fabrichat")
            assert after_edit["messages"][0] == {**before_edit["messages"][0], "text": edit["text"]}
            assert after_edit["messages"][1] == {**before_edit["messages"][1], "text": "  Revised reply  "}
            assert after_edit["messages"][2:] == before_edit["messages"][2:]
            assert after_edit["reactions"] == before_edit["reactions"]
            assert {row["messageId"] for row in after_edit["messageEdits"]} == {root_id, reply["$key"]}
            assert all(row["editedAt"] > 0 for row in after_edit["messageEdits"])

        with running_server(binary, database, port):
            assert peer.view("fabrichat") == after_edit
            selected, _ = call(port, thread, peer.cookie)
            assert selected["view"]["messageEdits"] == after_edit["messageEdits"]
            assert selected["view"]["messages"] == after_edit["messages"][:2]
            file_id = upload(writer, old_private[0]["$key"], instance, PNG)

        stored = durable()
        compose_report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "fabrichat"], text=True,
        ))
        assert compose_report["from"] == edit_report["to"]
        assert compose_report["rewrittenRows"] == 0
        assert compose_report["addedEvents"] == ["replyAttached", "sendAttached"]
        assert durable() == stored
        with running_server(binary, database, port):
            assert writer.view("fabrichat") == {**after_edit, "composeFiles": True}
            assert writer.event("fabrichat", "send", old, event_id=event_id) == receipt
            assert writer.event("fabrichat", "editMessage", edit, event_id=edit_id) == first_edit
            route = f"/api/chat-files/{file_id}?" + urlencode({"instance": instance})
            assert request(port, "GET", route, writer.cookie)[1] == PNG
        stored = durable()
        placement_report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "fabrichat"], text=True,
        ))
        assert placement_report["from"] == compose_report["to"]
        assert placement_report["rewrittenRows"] == 0
        assert sorted(placement_report["addedEvents"]) == ["postReply", "postReplyAttached", "setReplyPlacement"]
        assert durable() == stored
        with running_server(binary, database, port):
            assert peer.view("fabrichat") == {**after_edit, "composeFiles": True, "mainReplies": [], "replyPlacement": []}
            assert writer.event("fabrichat", "send", old, event_id=event_id) == receipt
            writer.event("fabrichat", "setReplyPlacement", {"alsoToMain": True})
            assert writer.view("fabrichat")["replyPlacement"] == [{"alsoToMain": True}]
            assert peer.view("fabrichat")["replyPlacement"] == []
            args = {"rootId": root_id, "text": "Both views", "alsoToMain": True}
            post_id = str(uuid4())
            post = writer.event("fabrichat", "postReply", args, event_id=post_id)
            posted = peer.view("fabrichat")
            row, = [row for row in posted["messages"] if row["text"] == "Both views"]
            assert posted["mainReplies"] == [{"$key": row["$key"]}]
            assert call(port, thread, peer.cookie)[0]["view"]["mainReplies"] == posted["mainReplies"]
        with running_server(binary, database, port):
            assert writer.event("fabrichat", "postReply", args, event_id=post_id) == post
            assert writer.view("fabrichat")["replyPlacement"] == [{"alsoToMain": True}]
            assert peer.view("fabrichat") == posted
    print("FabriChat stopped upgrades preserve messages and reactions; prior authors can edit exact bodies without moving the root or reply")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
