"""Verify a Boolean transform on an installed typed relation after reopen."""

import argparse
import json
from pathlib import Path
import sqlite3
from tempfile import TemporaryDirectory
from uuid import uuid4

from http_acceptance import Actor
from installed_pattern import ROOT, host, loader
from online_transform import NAME, operator_transform, typed_table


def check(binary: Path):
    sample = ROOT / "row-patterns/samples/migration-counter.ts"
    with TemporaryDirectory(dir="/tmp", prefix="boolean-transform-") as directory:
        root = Path(directory)
        database, operator = root / "rows.sqlite", root / "op"
        source, lock = root / "switch.ts", root / "switch.lock.json"
        source.write_text(sample.read_text().replace("  Integer,\n", "").replace("Integer", "boolean"))
        declaration = json.loads(sample.with_suffix(".lock.json").read_text())
        field = declaration["relations"][0]["fields"][0]
        field["type"] = "boolean"
        revision = declaration["revision"]
        lock.write_text(json.dumps(declaration))
        initial = loader.compile_source(source, lock, "Migration switch")
        declaration["revision"] += 1
        lock.write_text(json.dumps(declaration))
        candidate = json.loads(loader.compile_source(source, lock, "Migration switch"))
        with host(binary, database, operator, 0) as (_, port):
            digest = loader.install(operator, "default", NAME, initial)["digest"]
            actor = Actor(port)
        with sqlite3.connect(database) as db:
            table, column = typed_table(db)
            db.executemany(
                f"INSERT INTO {table}(scope,row_key,visibility,{column}) VALUES ('',?,0,?)",
                ((f"seed{index:06d}", index % 2) for index in range(512)),
            )
        request = {
            "expectedDigest": digest, "expectedLockRevision": revision,
            "artifact": candidate, "relation": "counters", "fieldId": field["id"],
            "operation": "invertBoolean",
        }
        event_id = str(uuid4())
        args = {"id": "seed000000", "value": True}
        with host(binary, database, operator, port) as (process, _):
            assert actor.view(NAME)["focus"] is False
            operator_transform(operator, {**request, "offset": 1}, status=422)
            operator_transform(operator, {k: v for k, v in request.items() if k != "operation"} | {"offset": 1}, status=409)
            assert operator_transform(operator, request, turns=1)["transferring"]
            receipt = actor.event(NAME, "set", args, event_id=event_id)
            assert actor.view(NAME)["focus"] is True
            process.kill()
            process.wait(timeout=5)
        with host(binary, database, operator, port):
            assert actor.view(NAME)["focus"] is True
            response = operator_transform(operator, request)
            assert response["transformation"]["recheckedRows"] == 1
            assert actor.view(NAME)["focus"] is False
            assert actor.event(NAME, "set", args, event_id=event_id) == receipt
            with sqlite3.connect(database) as db:
                saved = db.execute(f"SELECT {column} FROM {table} ORDER BY row_key").fetchall()
                assert saved == [(0,)] + [(1 - index % 2,) for index in range(1, 512)]
        with host(binary, database, operator, port):
            assert actor.view(NAME)["focus"] is False
    print("Installed Boolean inversion preserved original receipts and transformed every row")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
