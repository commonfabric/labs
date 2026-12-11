"""Verify a checked native item child query in an independent installed workload."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

NAME = "equipment-register"
SOURCE = ROOT / "row-patterns/samples/equipment-register.tsx"


def query(port, cookie, key="lathe", status=200):
    return call(port, "/api/item?" + urlencode({"workload": NAME, "key": key}), cookie, status=status)[0]


def index_steps(database):
    sql = """SELECT row_key FROM row_public_item_children
             WHERE workload=? AND parent=? ORDER BY clock DESC,row_key LIMIT ?"""
    with closing(sqlite3.connect(database)) as db:
        args = (NAME, "lathe", 3)
        plan = db.execute("EXPLAIN QUERY PLAN " + sql, args).fetchall()
        assert len(plan) == 1 and "row_public_item_child_order" in plan[0][-1], plan
        steps = 0

        def tick():
            nonlocal steps
            steps += 1
            return 0

        db.set_progress_handler(tick, 1)
        rows = db.execute(sql, args).fetchall()
        return steps, rows


def check(binary, browser):
    with TemporaryDirectory(prefix="item-child-") as folder, TemporaryDirectory(
        prefix="item-child-op-", dir="/tmp"
    ) as operator:
        db = Path(folder) / "index.sqlite"
        artifact = loader.compile_source(SOURCE, SOURCE.with_suffix(".lock.json"), "Equipment register")
        with host(binary, db, Path(operator), 0) as (_, port):
            assert loader.install(Path(operator), "default", NAME, artifact)["installed"]
            for case, field, value in [
                ("alias", "output", "title"),
                ("retirement", "retiredAt", "label"),
                ("unprojected", "fields", ["missing"]),
            ]:
                invalid = json.loads(artifact)
                invalid["display"]["publicItemChildWindow"][field] = value
                # Verify the native binding independently of the template's dependents.
                del invalid["display"]["template"]
                try:
                    loader.install(Path(operator), "default", "invalid-" + case, json.dumps(invalid))
                except ValueError as error:
                    assert "child window" in str(error)
                else:
                    raise AssertionError(f"An invalid child window was installed: {case}")
            writer, peer = Actor(port), Actor(port)
            _, cookie = call(port, "/api/session?role=reader")
            reader = cookie.split(";")[0]
            data = {"equipmentKey": "lathe", "label": "Old gear", "receivedAt": 10}
            first = str(uuid4())
            receipt = writer.event(NAME, "receive", data, event_id=first)
            writer.event(NAME, "receive", {**data, "label": "Bearing", "receivedAt": 30})
            writer.event(NAME, "receive", {**data, "label": "Gasket", "receivedAt": 20})
            before = index_steps(db)
            for i in range(64):
                writer.event(NAME, "receive", {
                    "equipmentKey": "press", "label": f"Stock part {i}", "receivedAt": i + 100
                })
            assert index_steps(db) == before
            result = query(port, reader)["item"]["inventory"]
            assert result["more"] and not result["canAdd"]
            assert [row["label"] for row in result["availableParts"]] == ["Bearing", "Gasket"]
            assert all(set(row) == {"id", "label", "receivedAt"} for row in result["availableParts"])
            target = result["availableParts"][0]["id"]
            peer.event(NAME, "withdraw", {"key": target}, status=422)
            writer.event(NAME, "withdraw", {"key": target})
            active = query(port, writer.cookie)["item"]["inventory"]
            assert active["canAdd"] and not active["more"]
            assert [row["label"] for row in active["availableParts"]] == ["Gasket", "Old gear"]
            query(port, reader, "unknown", 404)
            call(port, f"/api/item?workload={NAME}&key=lathe", status=401)
            if browser:
                subprocess.run(
                    ["node", "runtime/row-client/test/equipment-register.cjs"],
                    input=json.dumps({"origin": f"http://127.0.0.1:{port}", "reader": reader}),
                    text=True, timeout=40, cwd=ROOT, check=True,
                )
            # The child window cannot serve label-protected data from this store.
            with closing(sqlite3.connect(db)) as connection, connection:
                connection.execute("INSERT INTO crr_label_position(space) VALUES('fixture')")
            query(port, reader, status=409)
            with closing(sqlite3.connect(db)) as connection, connection:
                connection.execute("DELETE FROM crr_label_position WHERE space='fixture'")

        # Simulate an old writer advancing the durable space without the derived watermark.
        with closing(sqlite3.connect(db)) as connection, connection:
            connection.execute("UPDATE row_public_item_child_bindings SET revision=-1 WHERE workload=?", (NAME,))
            connection.execute("DELETE FROM row_public_item_children WHERE workload=?", (NAME,))
        with host(binary, db, Path(operator), port) as (_, port):
            writer.port = port
            assert writer.event(NAME, "receive", data, event_id=first) == receipt
            assert query(port, writer.cookie)["item"]["inventory"] == active
    print(f"Independent indexed item child window, {before[0]} index steps before and after 64 unrelated rows")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.browser)
