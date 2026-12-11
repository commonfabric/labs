"""Preserve original whitespace for new FabriChat sends after a stopped upgrade."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, running_server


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
    print("FabriChat stopped upgrade retained room contents and receipts and preserves exact new send and reply bodies")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
