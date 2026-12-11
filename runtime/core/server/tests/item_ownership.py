"""Check issuer affordances without changing selected-record authorization."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader


NAME = "repair-cards"
ITEM = "/api/item?workload=repair-cards&key=lift"


def check(binary, browser):
    source = ROOT / "row-patterns/samples/repair-cards.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Repair cards")
    with TemporaryDirectory(dir="/tmp", prefix="row-item-owner-") as folder:
        directory = Path(folder)
        database = directory / "repair.sqlite"
        with host(binary, database, directory / "op", 0) as (_, port):
            assert loader.install(directory / "op", "default", NAME, artifact)["installed"]
            forged = json.loads(artifact)
            forged["display"]["publicRecordLookup"]["activity"] = "capture"
            forged["display"]["template"] = json.loads(
                json.dumps(forged["display"]["template"]).replace('"history"', '"capture"'),
            )
            try:
                loader.install(directory / "op", "default", "overlap-repair", json.dumps(forged))
            except ValueError as error:
                assert "collides" in str(error), error
            else:
                raise AssertionError("An activity output could overwrite the archive")
            owner, peer = Actor(port), Actor(port)
            _, header = call(port, "/api/session?role=reader")
            reader = header.split(";", 1)[0]
            owner.event(NAME, "rename", {"key": "lift", "label": "Hydraulic lift"})
            assert call(port, ITEM, owner.cookie)[0]["item"]["history"]["createdAt"] > 0
            history = call(port, ITEM, owner.cookie)[0]["item"]["history"]
            assert history["lastActivityAt"] == history["createdAt"]
            expected = {"key": "lift", "label": "Hydraulic lift", "history": history}
            for cookie, own, can_edit in ((owner.cookie, "you", True),
                                          (peer.cookie, "a local member", False),
                                          (reader, "a local member", False)):
                selected = call(port, ITEM, cookie)[0]["item"]
                assert selected == {**expected, "authorship": own, "canEdit": can_edit}
                assert owner.id not in json.dumps(selected)
            peer.event(NAME, "rename", {"key": "lift", "label": "Foreign write"}, status=422)
            if browser:
                subprocess.run(
                    ["node", "runtime/row-client/test/repair-cards.cjs"], cwd=ROOT, text=True,
                    input=json.dumps({"origin": f"http://127.0.0.1:{port}", "cookie": owner.cookie}),
                    check=True, timeout=60,
                )
                expected["label"] = "Verified lift"
                history_after = call(port, ITEM, owner.cookie)[0]["item"]["history"]
                assert history_after["createdAt"] == history["createdAt"]
                assert history_after["lastActivityAt"] >= history["lastActivityAt"]
                expected["history"] = history_after
            with closing(sqlite3.connect(database)) as db, db:
                db.execute("INSERT INTO crr_label_position(space) VALUES('ownership-fixture')")
            call(port, ITEM, owner.cookie, status=409)
            with closing(sqlite3.connect(database)) as db, db:
                db.execute("DELETE FROM crr_label_position WHERE space='ownership-fixture'")
                db.execute("INSERT INTO row_item_archive VALUES(?,?,NULL,?)",
                           (NAME, "lift", '{"remark":"Captured card"}'))
            assert call(port, ITEM, owner.cookie)[0]["item"] == {
                **expected, "capture": {"remark": "Captured card"},
            }
    print("Verified public issuer affordances, ordinary event authority, capture omission and unlabeled policy")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.browser)
