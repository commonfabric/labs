"""Resolve a natural key once and follow the retained row identity."""

import argparse
from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

PROVIDER = "order-register"
CONSUMER = "order-reference"


def source(name):
    path = ROOT / "row-patterns/samples" / f"{name}.ts"
    return loader.compile_source(path, path.with_suffix(".lock.json"), name, view_inputs=True)


def bind(operator, key, status=200):
    with closing(loader.OperatorConnection(operator)) as connection:
        connection.request("POST", f"/spaces/default/query-binding/{CONSUMER}",
                           json.dumps({"source": PROVIDER, "key": key}),
                           {"Content-Type": "application/json"})
        response = connection.getresponse()
        result = json.loads(response.read())
        assert response.status == status, result
        return result


def compiled_view(plan, selected, actor, native, wasm):
    snapshot = {"order": {}}
    for row in selected:
        snapshot["order"][row["$key"]] = {
            "number": row["number"], "title": row["title"],
        }
    request = {"op": "read", "plan": plan, "snapshot": snapshot,
               "actor": {"id": actor.id, "role": "writer"}}
    subprocess.run(["node", "--input-type=module", "-", native, wasm], cwd=ROOT,
                   text=True, check=True, input=f"""
        import assert from "node:assert/strict";
        import {{ parity }} from "./runtime/core/tests/composition/parity.mjs";
        const {{ exact, close }} = await parity(...process.argv.slice(2));
        try {{
          const {{ result }} = await exact({json.dumps(request)});
          assert.equal(result.ok, true);
          assert.deepEqual(result.view.order, {json.dumps(selected)});
        }} finally {{
          close();
        }}
    """)


def indexed_history(database, start, stop, *, duplicate=False):
    with closing(sqlite3.connect(database)) as db, db:
        encoded, = db.execute(
            "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='orders'",
            (PROVIDER,),
        ).fetchone()
        layout = json.loads(encoded)
        table = "p_" + sha256(f"{PROVIDER}\0{layout['relation_id']}".encode()).hexdigest()
        columns = {column["storage"]: "f_" + column["id"] for column in layout["fields"]}
        db.executemany(
            f"""INSERT INTO {table}(scope,row_key,visibility,{columns['number']},{columns['title']})
                VALUES('',?,0,?,?)""",
            ((f"history-{index:05}", 10_000 + index, b"History") for index in range(start, stop)),
        )
        if duplicate:
            # Simulate ambiguous historical data outside ordinary admission.
            db.execute(
                f"""INSERT INTO {table}(scope,row_key,visibility,{columns['number']},{columns['title']})
                    VALUES('',?,0,701,?)""",
                ("historical-duplicate", b"Duplicate"),
            )
        query = f"""SELECT row_key FROM {table}
                    WHERE visibility=0 AND scope='' AND {columns['number']}=?
                    ORDER BY row_key LIMIT 2"""
        plan = db.execute(f"EXPLAIN QUERY PLAN {query}", (701,)).fetchall()
        assert any("SEARCH" in item[3] and "equality_" in item[3] for item in plan), plan
        return {key for key, in db.execute(query, (701,))}


def check(binary, native, wasm):
    provider = source("order-source")
    reader = source("order-reader")
    with tempfile.TemporaryDirectory(prefix="row-ref-", dir="/tmp") as scratch:
        root = Path(scratch)
        operator = root / "operator"
        database = root / "reference.sqlite"
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", PROVIDER, provider)
            loader.install(operator, "default", CONSUMER, reader)
            unsafe = json.loads(provider)
            unsafe["plan"]["events"]["renumber"].pop(-2)
            try:
                loader.install(operator, "default", "unsafe-register", json.dumps(unsafe))
                raise AssertionError("A provider capable of reusing an old key installed")
            except ValueError as error:
                assert "fresh native allocation identities" in str(error), error

            writer, viewer = Actor(port), Actor(port)
            refused, _ = call(port, f"/api/view?workload={CONSUMER}", viewer.cookie, status=409)
            assert "no binding" in refused["error"]["message"]
            bind(operator, "701", 400)
            bind(operator, 701, 409)
            initial = {"number": 701, "title": "Original order"}
            original_event = str(uuid4())
            original_receipt = writer.event(PROVIDER, "file", initial, event_id=original_event)
            [filed] = writer.view(PROVIDER)["orders"]
            key = filed["$key"]
            bind(operator, 701)
            assert viewer.view(CONSUMER)["order"] == [filed]
            writer.event(PROVIDER, "file", initial, status=422)

            writer.event(PROVIDER, "renumber", {"id": key, "number": 702, "title": "Renumbered"})
            writer.event(PROVIDER, "file", {"number": 701, "title": "Replacement"})
            retained = [{"$key": key, "number": 702, "title": "Renumbered"}]
            assert viewer.view(CONSUMER)["order"] == retained
            bind(operator, 700, 409)
            assert viewer.view(CONSUMER)["order"] == retained

        with host(binary, database, operator, port):
            assert viewer.view(CONSUMER)["order"] == retained
            removed = str(uuid4())
            receipt = writer.event(PROVIDER, "remove", {"id": key}, event_id=removed)
            assert writer.event(PROVIDER, "remove", {"id": key}, event_id=removed) == receipt
            assert writer.event(PROVIDER, "file", initial, event_id=original_event) == original_receipt
            writer.event(PROVIDER, "renumber", {
                "id": key, "number": 703, "title": "Attempted recreation",
            }, status=422)
            assert viewer.view(CONSUMER)["order"] == []
            compiled_view(json.loads(reader)["plan"], [], viewer, native, wasm)
            bind(operator, 701)
            selected = viewer.view(CONSUMER)["order"]
            assert len(selected) == 1 and selected[0]["$key"] != key
            assert selected[0]["title"] == "Replacement"
            compiled_view(json.loads(reader)["plan"], selected, viewer, native, wasm)

        previous = 0
        for history in (100, 10_000):
            assert indexed_history(database, previous, history) == {selected[0]["$key"]}
            previous = history
            with host(binary, database, operator, port):
                bind(operator, 701)
                assert viewer.view(CONSUMER)["order"] == selected

        assert indexed_history(database, previous, previous, duplicate=True) == {
            selected[0]["$key"], "historical-duplicate",
        }
        with host(binary, database, operator, port):
            refused = bind(operator, 701, 409)
            assert "exactly one source row" in refused["error"]["message"]
            assert viewer.view(CONSUMER)["order"] == selected

        with closing(sqlite3.connect(database)) as db:
            assert db.execute("SELECT row_key FROM crr_reference_targets WHERE consumer=?",
                              (CONSUMER,)).fetchone() == (selected[0]["$key"],)
    print("Indexed Integer key lookup, stable identity through renumbering, absence after removal")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("native", type=Path)
    parser.add_argument("wasm", type=Path)
    args = parser.parse_args()
    check(*(path.resolve() for path in (args.binary, args.native, args.wasm)))
