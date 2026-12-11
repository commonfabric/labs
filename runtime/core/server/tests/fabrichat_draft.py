"""Validate a populated FabriChat cutover and ordinary room composer drafts."""

import argparse
from contextlib import closing, contextmanager
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
from unittest.mock import patch
from uuid import uuid4

from chat_files import compose
from http_acceptance import Actor, running_server
from installed_pattern import ROOT
from named_room_admission import grant, room
from shared_chat import rooms


CHAT = "fabrichat"
PRIOR = "945b8645da7940fcb67f628adac37cc7217316186d80cbeeecf675486ad6c47d"


def keep(actor, instance, text):
    actor.event(CHAT, "keepComposer", {"text": text}, instance=instance)
    draft = actor.view(CHAT, instance=instance)
    assert draft["composerText"] == text
    return {"text": text, "revision": draft["composerRevision"]}


@contextmanager
def previous_server(binary, predecessor, database):
    if predecessor:
        with patch.dict(os.environ, {"CF_ROW_RELEASE": str(predecessor.parent)}), running_server(predecessor, database) as port:
            yield port
        return
    path = subprocess.check_output([binary, "--catalog-path"], text=True).strip()
    entries = json.loads(Path(path).read_text())
    chat = next(entry for entry in entries if entry["id"] == CHAT)
    prior = next(version for version in chat["predecessors"] if version["digest"] == PRIOR)
    for field in ("artifact", "attachmentView", "collectionInputs", "roomAdmission"):
        chat[field] = prior[field]
    chat.pop("predecessors")
    catalog = database.parent / "retained-catalog.json"
    catalog.write_text(json.dumps(entries))
    with patch.dict(os.environ, {"CF_ROW_CATALOG": str(catalog)}):
        os.environ.pop("CF_ROW_RELEASE", None)
        with running_server(binary, database) as port:
            yield port


def check(binary, predecessor, browser):
    with tempfile.TemporaryDirectory(prefix="row-fab-draft-") as folder:
        database = Path(folder) / "room.sqlite"
        with previous_server(binary, predecessor, database) as port:
            owner, member, outsider = [Actor(port) for _ in range(3)]
            key, instance = room(owner, "Draft rehearsal")
            grant(owner, key, member.id)
            old_id = str(uuid4())
            old = {"text": "Before composer upgrade"}
            old_receipt = owner.event(CHAT, "send", old, instance=instance, event_id=old_id)
            old_file = str(uuid4())
            compose(owner, instance, "send", {"text": ""}, [(old_file, "old.txt", b"old attachment")])
            old_view = member.view(CHAT, instance=instance)
            assert "composerText" not in old_view

        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, CHAT], text=True,
        ))
        assert report["from"] == PRIOR and report["rewrittenRows"] == 0
        assert set(report["addedEvents"]) == {"keepComposer", "sendComposer", "sendComposerAttached"}

        with running_server(binary, database, port):
            current = member.view(CHAT, instance=instance)
            assert current["messages"] == old_view["messages"]
            assert current["files"] == old_view["files"]
            assert current["composerText"] is None
            assert owner.event(CHAT, "send", old, instance=instance, event_id=old_id) == old_receipt
            assert outsider.view(CHAT, instance=instance, status=404) is None
            outsider.event(CHAT, "keepComposer", {"text": "denied"}, instance=instance, status=404)
            if browser:
                subprocess.run([
                    "node", "runtime/row-client/test/fabrichat-draft.cjs",
                    f"http://127.0.0.1:{port}/", instance, member.cookie, owner.cookie,
                ], cwd=ROOT, check=True)

            stale = keep(member, instance, "Repeated draft")
            newest = keep(member, instance, stale["text"])
            assert newest["revision"] != stale["revision"]
            assert owner.view(CHAT, instance=instance)["composerText"] is None
            assert member.view(CHAT)["composerText"] is None
            member.event(CHAT, "sendComposer", stale, instance=instance)
            assert member.view(CHAT, instance=instance)["composerRevision"] == newest["revision"]
            file = [(str(uuid4()), "new.txt", b"new attachment")]
            exact = str(uuid4())
            member.event(CHAT, "sendComposerAttached", newest, instance=instance, status=422)
            before_abort = member.view(CHAT, instance=instance)
            with closing(sqlite3.connect(database)) as db:
                db.execute("""CREATE TRIGGER reject_bundle BEFORE INSERT ON row_attachment_files
                    WHEN NEW.name='new.txt' BEGIN SELECT RAISE(ABORT, 'fixture rollback'); END""")
            compose(member, instance, "sendComposer", newest, file, status=500)
            assert member.view(CHAT, instance=instance) == before_abort
            with closing(sqlite3.connect(database)) as db:
                db.execute("DROP TRIGGER reject_bundle")
            receipt = compose(member, instance, "sendComposer", newest, file, event_id=exact)
            assert member.view(CHAT, instance=instance)["composerText"] == ""
            keep(member, instance, "Survives restart")
            with closing(sqlite3.connect(database)) as db:
                assert db.execute("SELECT count(*) FROM row_attachment_files").fetchone()[0] >= 2

        with running_server(binary, database, port):
            assert compose(member, instance, "sendComposer", newest, file, event_id=exact) == receipt
            assert member.view(CHAT, instance=instance)["composerText"] == "Survives restart"
            rooms(owner, {"action": "revoke", "room": key, "member": member.id})
            member.event(CHAT, "sendComposer", newest, instance=instance, status=404)
            assert member.view(CHAT, instance=instance, status=404) is None
    print("Confirmed FabriChat composer cutover, admitted drafts, and attachment replay")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("predecessor", nargs="?", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.predecessor.resolve() if args.predecessor else None, args.browser)
