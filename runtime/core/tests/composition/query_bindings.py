"""Exercise durable, verified query inputs on the ordinary installed host."""

import argparse
from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from view_subscription import read_frame, subscribe

CONSUMER = "departures-reader"
PROVIDERS = ("terminal-feed", "ferry-feed")


def bind(operator, provider, status=200):
    with closing(loader.OperatorConnection(operator)) as connection:
        connection.request("POST", f"/spaces/default/query-binding/{CONSUMER}",
                           json.dumps({"source": provider}), {"Content-Type": "application/json"})
        response = connection.getresponse()
        result = json.loads(response.read())
        assert response.status == status, result
        return result


def source(name):
    path = ROOT / "row-patterns/samples" / f"{name}.tsx"
    return loader.compile_source(path, path.with_suffix(".lock.json"), name, view_inputs=True)


def physical(db, provider):
    text, = db.execute(
        "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='departures'",
        (provider,),
    ).fetchone()
    layout = json.loads(text)
    table = "p_" + sha256(f"{provider}\0{layout['relation_id']}".encode()).hexdigest()
    fields = {field["storage"]: "f_" + field["id"] for field in layout["fields"]}
    return table, fields


def arrange_history(database, size, *, demote):
    """Seed only disposable history. The second source uses the legacy JSON layout."""
    with closing(sqlite3.connect(database)) as db, db:
        typed, legacy = PROVIDERS
        if demote:
            table, _ = physical(db, legacy)
            saved = db.execute(
                "SELECT row_key, body FROM row_values WHERE workload=? AND relation='departures'",
                (legacy,),
            ).fetchall()
            db.execute("DROP VIEW row_values")
            db.execute(f"DROP TABLE {table}")
            db.execute(f"DROP TRIGGER {table}_no_json_insert")
            db.execute(f"DROP TRIGGER {table}_no_json_rekey")
            db.execute("DELETE FROM crr_primitive_layout WHERE workload=?", (legacy,))
            db.execute("INSERT INTO crr_primitive_legacy VALUES(?,?)",
                       (legacy, json.dumps(["departures"])))
            db.executemany("INSERT INTO rows VALUES(?,'','departures',?,?)",
                           ((legacy, key, value) for key, value in saved))
        table, fields = physical(db, typed)
        keys = [f"00-history-{i:06}" for i in range(size)]
        db.executemany(f"""INSERT OR IGNORE INTO {table}
            (scope,row_key,visibility,{fields['route']},{fields['caption']},{fields['operatorNote']})
            VALUES('',?,0,?,?,?)""",
                       ((key, b"Other", b"History", b"Unrequested") for key in keys))
        db.executemany("INSERT OR IGNORE INTO rows VALUES(?,'','departures',?,?)", (
            (legacy, key, json.dumps({"route": "Other", "caption": "History",
                                      "operatorNote": "Unrequested"}))
            for key in keys
        ))


def check(binary, native, wasm):
    reader = source("departure-reader")
    provider = source("departure-source")
    with tempfile.TemporaryDirectory(prefix="row-bind-query-", dir="/tmp") as scratch:
        root = Path(scratch)
        # Another independently checked lineage and field IDs. Reordering the
        # published names changes neither the match nor projection.
        fixture = root / "ferry-source.tsx"
        original = ROOT / "row-patterns/samples/departure-source.tsx"
        fixture.write_text(original.read_text().replace('["caption", "route"]', '["route", "caption"]'))
        alternate_lock = fixture.with_suffix(".lock.json")
        alternate_lock.write_bytes(subprocess.check_output([
            "deno", "run", "--frozen", "--allow-read", "--allow-env",
            "base/pattern-compiler/src/cli.ts", fixture, "--create-lock", "ferry-source",
        ], cwd=ROOT))
        alternate = loader.compile_source(fixture, alternate_lock, "Ferry feed", view_inputs=True)
        wrong_shape = json.loads(provider)
        wrong_shape["display"]["queryBinding"]["fields"] = ["route", "operatorNote"]
        database = root / "departures.sqlite"
        operator = root / "operator"
        rows_by_provider = {}
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", CONSUMER, reader)
            loader.install(operator, "default", PROVIDERS[0], provider)
            loader.install(operator, "default", PROVIDERS[1], alternate)
            loader.install(operator, "default", "wrong-source", json.dumps(wrong_shape))
            actor, other = Actor(port), Actor(port)
            denied, _ = call(port, f"/api/view?workload={CONSUMER}", actor.cookie, status=409)
            assert "no binding" in json.dumps(denied), denied
            actor.event(CONSUMER, "choose", {"selectedRoute": "A"})
            other.event(CONSUMER, "choose", {"selectedRoute": "B"})
            bind(operator, "wrong-source", 409)
            for source_name in PROVIDERS:
                for route, caption in [("A", "Central"), ("A", "Harbor"), ("B", "Uptown")]:
                    actor.event(source_name, "addDeparture", {
                        "route": route, "caption": caption, "operatorNote": "Unrequested",
                    })
                receipt = bind(operator, source_name)
                assert len(receipt["fields"]) == 2 and all(
                    field["consumer"] != field["source"] for field in receipt["fields"]
                )
                rows_by_provider[source_name] = actor.view(CONSUMER)["listed"]
                assert sorted(row["caption"] for row in rows_by_provider[source_name]) == [
                    "Central", "Harbor",
                ]
                assert [row["caption"] for row in other.view(CONSUMER)["listed"]] == ["Uptown"]
            bind(operator, "wrong-source", 409)
            assert actor.view(CONSUMER)["listed"] == rows_by_provider[PROVIDERS[-1]]

        for size in (100, 10000):
            arrange_history(database, size, demote=size == 100)
            with host(binary, database, operator, port):
                assert actor.view(CONSUMER)["listed"] == rows_by_provider[PROVIDERS[-1]]
                for source_name in PROVIDERS:
                    bind(operator, source_name)
                    assert actor.view(CONSUMER)["listed"] == rows_by_provider[source_name]
                    assert [row["caption"] for row in other.view(CONSUMER)["listed"]] == ["Uptown"]
                route = f"/api/view?workload={CONSUMER}"
                before, _ = call(actor.port, route, actor.cookie)
                other.event(CONSUMER, "choose", {"selectedRoute": "No match"})
                assert other.view(CONSUMER)["listed"] == []
                after, _ = call(actor.port, route, actor.cookie)
                assert after == before, (before, after)
                other.event(CONSUMER, "choose", {"selectedRoute": "B"})
                if size == 10000:
                    with subscribe(actor, CONSUMER) as stream:
                        actor.event(PROVIDERS[-1], "addDeparture", {
                            "route": "A", "caption": "Live departure", "operatorNote": "Unrequested",
                        })
                        update = read_frame(stream.response)
                        assert update["kind"] == "snapshot", update
                        assert sorted(row["caption"] for row in update["view"]["listed"]) == [
                            "Central", "Harbor", "Live departure",
                        ]
                        bind(operator, PROVIDERS[0])
                        # An obsolete source watch closes. Reconnection reads the new binding.
                        assert stream.response.readline() == b""
                    with subscribe(actor, CONSUMER) as stream:
                        assert stream.state["view"]["listed"] == rows_by_provider[PROVIDERS[0]]

        # Simulate a stale pin in this disposable database after stopping its writer.
        with closing(sqlite3.connect(database)) as db, db:
            assert db.execute(
                "SELECT count(*) FROM row_values WHERE workload=? AND relation='notices'",
                (CONSUMER,),
            ).fetchone() == (0,)
            db.execute(
                "UPDATE crr_query_bindings SET source_digest=? WHERE consumer=?",
                ("0" * 64, CONSUMER),
            )
        with host(binary, database, operator, port):
            refused, _ = call(actor.port, f"/api/view?workload={CONSUMER}", actor.cookie, status=409)
            assert "source is unavailable" in json.dumps(refused), refused

        plan = json.loads(reader)["plan"]
        snapshot = {
            "notices": {
                row["$key"]: {"caption": row["caption"], "route": "A"}
                for row in rows_by_provider[PROVIDERS[-1]]
            },
            "preferences": {actor.id: {"selectedRoute": "A"}},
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
              assert.deepEqual(result.view.listed, {json.dumps(rows_by_provider[PROVIDERS[-1]])});
            }} finally {{
              close();
            }}
        """)
    print("One installed input rebound across distinct locked primitive/JSON providers at 100 and 10,000 rows")


def check_browser(binary):
    with tempfile.TemporaryDirectory(prefix="row-bind-browser-", dir="/tmp") as scratch:
        root = Path(scratch)
        operator = root / "operator"
        with host(binary, root / "browser.sqlite", operator, 0) as (_, port):
            provider = PROVIDERS[0]
            loader.install(operator, "default", provider, source("departure-source"))
            loader.install(operator, "default", CONSUMER, source("departure-reader"))
            bind(operator, provider)
            subprocess.run([
                "node", "runtime/row-client/test/query-bindings.cjs",
                f"http://127.0.0.1:{port}/", provider, CONSUMER,
            ], cwd=ROOT, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("native", nargs="?", type=Path)
    parser.add_argument("wasm", nargs="?", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    if args.browser:
        check_browser(args.binary.resolve())
    elif args.native and args.wasm:
        check(*(path.resolve() for path in (args.binary, args.native, args.wasm)))
    else:
        parser.error("Provide native and Wasm evaluators or use --browser")
