"""Exercise an authored physical text index and a retained FabriChat layout."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from unittest.mock import patch
from uuid import uuid4

from http_acceptance import Actor, running_server
from installed_pattern import host, loader
from shared_chat import rooms
from typed_reactions import TABLE, marks


def catalog(binary):
    path = subprocess.check_output([binary, "--catalog-path"], text=True).strip()
    return json.loads(Path(path).read_bytes())


def check_gallery(binary, scratch, operator):
    source = Path(__file__).with_name("fixtures") / "gallery-labels.ts"
    artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Gallery labels"))
    assert artifact["display"]["publicTextIndex"] == {"relation": "labels", "referenceField": "exhibit"}
    relation, = artifact["fieldLock"]["relations"]
    table = "r_" + relation["id"]
    database = scratch / "gallery.sqlite"
    with host(binary, scratch / "renamed.sqlite", operator, 0) as (_, port):
        renamed_source = scratch / "renamed-labels.ts"
        renamed_source.write_text(source.read_text().replace("exhibit", "artwork"))
        renamed_lock = scratch / "renamed-labels.lock.json"
        lock = json.loads(source.with_suffix(".lock.json").read_text())
        lock["revision"] += 1
        next(field for field in lock["relations"][0]["fields"] if field["name"] == "exhibit")["name"] = "artwork"
        renamed_lock.write_text(json.dumps(lock))
        compiled = json.loads(loader.compile_source(renamed_source, renamed_lock, "Renamed gallery"))
        assert compiled["display"]["publicTextIndex"]["referenceField"] == "exhibit"
        assert loader.install(operator, "default", "renamed-labels", json.dumps(compiled))["installed"]
        actor = Actor(port)
        actor.event("renamed-labels", "label", {"key": actor.id, "artwork": "moon", "caption": "New"})
        assert actor.view("renamed-labels")["labels"][0]["artwork"] == "moon"
    with host(binary, database, operator, 0) as (_, port):
        invalid = json.loads(json.dumps(artifact))
        invalid["plan"]["tables"]["labels"]["read"] = "issuer"
        invalid["fieldLock"]["relations"][0]["read"] = "issuer"
        try:
            loader.install(operator, "default", "protected-labels", json.dumps(invalid))
        except ValueError as error:
            assert "public issuer text rows" in str(error)
        else:
            raise AssertionError("Installed a protected text index")
        assert loader.install(operator, "default", "field-notes", json.dumps(artifact))["installed"]
        try:
            loader.install(operator, "default", "duplicate-layout", json.dumps(artifact))
        except ValueError as error:
            assert "physical text layout already uses this identity" in str(error)
        else:
            raise AssertionError("Two workloads adopted the same physical table")
        writer, peer = Actor(port), Actor(port)
        item = {"key": "one", "exhibit": "greenhouse", "caption": "Seed tray"}
        event = str(uuid4())
        receipt = writer.event("field-notes", "label", item, event_id=event)
        peer.event("field-notes", "label", {**item, "caption": "Replace another actor"}, status=422)
        expected = [{"$key": "one", "caption": "Seed tray", "exhibit": "greenhouse"}]
        assert peer.view("field-notes")["labels"] == expected
        with closing(sqlite3.connect(database)) as db:
            assert db.execute("SELECT workload,relation FROM crr_locked_text_layout WHERE workload<>'fabrichat'").fetchall() == [
                ("field-notes", "labels")
            ]
            assert db.execute(
                f"SELECT typeof(f_caption),typeof(f_exhibit),typeof(f_issuer),visibility FROM {table}"
            ).fetchall() == [("blob", "blob", "blob", 0)]
            assert db.execute("SELECT count(*) FROM rows WHERE workload='field-notes'").fetchone() == (0,)
            assert db.execute(
                "SELECT count(*) FROM row_values WHERE workload='field-notes' AND relation='labels'"
            ).fetchone() == (1,)
            plan = db.execute(
                f"EXPLAIN QUERY PLAN SELECT row_key FROM {table} "
                "WHERE visibility=0 AND scope='' AND f_exhibit=?",
                (b"greenhouse",),
            ).fetchall()
            assert any("visibility_message" in row[-1] and "SEARCH " in row[-1] for row in plan), plan
    with running_server(binary, database, port):
        assert writer.event("field-notes", "label", item, event_id=event) == receipt
        assert peer.view("field-notes")["labels"] == expected


def sqlite_copy(src, dest):
    with closing(sqlite3.connect(src.resolve().as_uri() + "?mode=ro", uri=True)) as origin, closing(
        sqlite3.connect(dest)
    ) as copied:
        origin.backup(copied)


def physical(database):
    with closing(sqlite3.connect(database.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        return (
            db.execute("SELECT * FROM crr_locked_text_layout ORDER BY workload,relation").fetchall(),
            db.execute(f"SELECT * FROM {TABLE} ORDER BY scope,row_key").fetchall(),
            db.execute("SELECT sql FROM sqlite_schema WHERE name=?", (TABLE,)).fetchone(),
        )


def check_previous_release(binary, before, scratch):
    old_binary = before / "commonfabric-row-server"
    original = scratch / "retained.sqlite"
    copied = scratch / "copy.sqlite"
    instance_id = str(uuid4())
    instance = "shared:" + instance_id
    with patch.dict(os.environ, {"CF_ROW_RELEASE": str(before)}):
        previous = catalog(old_binary)
        with running_server(old_binary, original) as port:
            owner, member, outsider = (Actor(port) for _ in range(3))
            rooms(owner, {"action": "create", "room": instance_id, "title": "Retained layout fixture"})
            rooms(owner, {"action": "grant", "room": instance_id, "member": member.id})
            owner.event("fabrichat", "send", {"text": "Typed reference"}, instance=instance)
            root, = owner.view("fabrichat", instance=instance)["messages"]
            toggle = {"messageId": root["$key"], "emoji": "👍", "present": True}
            event = str(uuid4())
            receipt = member.event("fabrichat", "setReaction", toggle, instance=instance, event_id=event)
    initial = physical(original)
    assert len(initial[1]) == 1, initial[0]
    sqlite_copy(original, copied)
    sqlite_copy(Path(str(original) + ".restore.sqlite"), Path(str(copied) + ".restore.sqlite"))
    next_entry = next(row for row in catalog(binary) if row["id"] == "fabrichat")
    successor = scratch / "successor.json"
    successor.write_text(json.dumps(next_entry["artifact"]))
    old_catalog = scratch / "predecessor.json"
    reviewed = catalog(binary)
    current_entry = next(row for row in reviewed if row["id"] == "fabrichat")
    previous_artifact = next(row["artifact"] for row in previous if row["id"] == "fabrichat")
    # Bind the checked read and attachment declarations to the old executable
    # in the disposable catalog, as the packaged host does on restore.
    current_entry["artifact"] = {
        **previous_artifact,
        "collectionInputs": next_entry["artifact"]["collectionInputs"],
        "attachmentView": next_entry["artifact"]["attachmentView"],
    }
    old_catalog.write_text(json.dumps(reviewed))
    with patch.dict(os.environ, {"CF_ROW_CATALOG": str(old_catalog)}):
        with running_server(binary, copied, port):
            expected = marks(port, owner, instance, root["$key"])
            assert expected == [{"issuer": member.id, "messageId": root["$key"], "emoji": "👍"}]
        result = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", copied, "fabrichat", successor], text=True
        ))
        assert result["from"] == result["to"] and result["rewrittenRows"] == 0
    with running_server(binary, copied, port):
        assert physical(copied) == initial
        assert member.event("fabrichat", "setReaction", toggle, instance=instance, event_id=event) == receipt
        assert marks(port, owner, instance, root["$key"]) == expected
        assert marks(port, outsider, instance, root["$key"], status=404) is None
    assert physical(original) == initial


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--predecessor-release", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve()
    with TemporaryDirectory(prefix="public-text-layout-") as folder, TemporaryDirectory(
        prefix="row-op-", dir="/tmp"
    ) as operator:
        scratch = Path(folder)
        check_gallery(binary, scratch, Path(operator))
        if args.predecessor_release:
            check_previous_release(binary, args.predecessor_release.resolve(), scratch)
    print("Verified declared BLOB columns, lookup index, issuer authority, and exact replay")
