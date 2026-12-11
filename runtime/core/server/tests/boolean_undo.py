"""Reverse one authored public boolean write through the normal event host."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import SERVER, host, loader

SOURCE = Path(__file__).parent / "fixtures/equipment-inventory.ts"
WORKLOAD = "equipment-inventory"
NEIGHBOR = "neighbor-inventory"


def reverse(actor, workload, original, event_id, status=200):
    return call(actor.port, f"/api/{workload}/undo", actor.cookie, {
        "id": event_id, "originalEventId": original,
    }, status=status)[0]


def check(binary):
    artifact = json.loads(loader.compile_source(
        SOURCE, SOURCE.with_suffix(".lock.json"), "Equipment Inventory",
    ))
    artifact["booleanUndo"] = {
        "verb": "reserve", "relation": "equipment", "field": "available",
        "keyArgument": "key", "valueArgument": "open",
    }
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-inverse-") as folder:
        database, operator = Path(folder) / "db", Path(folder) / "op"
        with host(binary, database, operator, 0) as (_, port):
            wrong_shape = deepcopy(artifact)
            wrong_shape["booleanUndo"]["verb"] = "rename"
            try:
                loader.install(operator, "default", "invalid-inventory", json.dumps(wrong_shape))
                raise AssertionError("A text write was installed as a boolean inverse")
            except ValueError as error:
                assert "boolean assignment" in str(error)
            declaration = Path(folder) / "inverse.json"
            declaration.write_text(json.dumps(artifact["booleanUndo"]))
            installed = json.loads(subprocess.check_output([
                sys.executable, "-B", SERVER / "install-pattern.py", "--operator-dir", operator,
                "--id", WORKLOAD, "--title", "Equipment Inventory", "--boolean-undo", declaration,
                SOURCE.resolve(), SOURCE.with_suffix(".lock.json").resolve(),
            ], text=True))
            assert installed["id"] == WORKLOAD and installed["installed"]
            loader.install(operator, "default", NEIGHBOR, json.dumps(artifact))
            ada, ben = Actor(port), Actor(port)
            original, undo_id = str(uuid4()), str(uuid4())
            originals = {}
            keys = {}
            for workload in (WORKLOAD, NEIGHBOR):
                ada.event(workload, "add", {"label": "Tripod"})
                key = ada.view(workload)["inventory"][0]["$key"]
                keys[workload] = key
                originals[workload] = ada.event(
                    workload, "reserve", {"key": key, "open": False}, event_id=original,
                )

            key = keys[WORKLOAD]
            assert reverse(ben, WORKLOAD, original, str(uuid4()), 422)["error"]["code"] == "undo_unavailable"
            _, observer = call(port, "/api/session?role=reader")
            assert call(port, f"/api/{WORKLOAD}/undo", observer.split(";")[0], {
                "id": str(uuid4()), "originalEventId": original,
            }, status=403)[0]["ok"] is False
            ben.event(WORKLOAD, "rename", {"key": key, "label": "Tripod and case"})
            restored = reverse(ada, WORKLOAD, original, undo_id)
            assert restored["undo"] == "restored"
            assert ben.view(WORKLOAD)["inventory"] == [{
                "$key": key, "label": "Tripod and case", "available": True,
            }]
            assert ben.view(NEIGHBOR)["inventory"][0]["available"] is False
            other = reverse(ada, NEIGHBOR, original, undo_id)
            assert other["undo"] == "restored"

            conflicted = str(uuid4())
            ada.event(WORKLOAD, "reserve", {"key": key, "open": False}, event_id=conflicted)
            ben.event(WORKLOAD, "reserve", {"key": key, "open": True})
            ben.event(WORKLOAD, "reserve", {"key": key, "open": False})
            assert reverse(ada, WORKLOAD, conflicted, str(uuid4()))["undo"] == "skipped"
            assert ben.view(WORKLOAD)["inventory"][0]["available"] is False
            assert reverse(ada, WORKLOAD, conflicted, undo_id, 409)["ok"] is False
        with host(binary, database, operator, port):
            assert reverse(ada, WORKLOAD, original, undo_id) == restored
            assert reverse(ada, NEIGHBOR, original, undo_id) == other
            for workload in (WORKLOAD, NEIGHBOR):
                assert ada.event(
                    workload, "reserve", {"key": keys[workload], "open": False}, event_id=original,
                ) == originals[workload]
            assert ben.view(WORKLOAD)["inventory"][0]["available"] is False
            assert ben.view(NEIGHBOR)["inventory"][0]["available"] is True
            try:
                with sqlite3.connect(database) as db:
                    db.execute("INSERT INTO crr_confidentiality VALUES(?,?,?)",
                               (WORKLOAD, 1, json.dumps([[{"user": ada.id}]]).encode()))
                    db.execute("INSERT INTO crr_integrity VALUES(?,?,?)", (WORKLOAD, 1, b"[]"))
                    db.execute("INSERT INTO crr_declared_policy VALUES(?,?,?,?)", (WORKLOAD, "equipment", 1, 1))
                refused = reverse(ada, WORKLOAD, original, str(uuid4()), 403)
                assert refused["ok"] is False
                assert ben.view(WORKLOAD)["inventory"][0]["available"] is False
            finally:
                with sqlite3.connect(database) as db:
                    db.execute("DELETE FROM crr_declared_policy WHERE space=?", (WORKLOAD,))
                    db.execute("DELETE FROM crr_confidentiality WHERE space=?", (WORKLOAD,))
                    db.execute("DELETE FROM crr_integrity WHERE space=?", (WORKLOAD,))
    print("Boolean inverse preserves independent scope, actor, other columns, ABA conflicts and exact receipts")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
