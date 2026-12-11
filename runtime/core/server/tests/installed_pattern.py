"""Install a fifth authored workload over the operator socket while clients are connected."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
import importlib.util
import http.client
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
from uuid import uuid4

from http_acceptance import Actor, call

SERVER = Path(__file__).resolve().parents[1]
ROOT = SERVER.parents[2]
spec = importlib.util.spec_from_file_location("pattern_install", SERVER / "install-pattern.py")
loader = importlib.util.module_from_spec(spec)
spec.loader.exec_module(loader)


@contextmanager
def host(binary, database, operator, port, *, catalog=None):
    with subprocess.Popen([binary, database, str(port), "--operator-dir", operator],
                          stdout=subprocess.PIPE, text=True,
                          env={**os.environ, **({"CF_ROW_CATALOG": str(catalog)} if catalog else {})}) as proc:
        try:
            line = proc.stdout.readline()
            assert line.startswith("Compiled row server listening on "), line
            yield proc, int(line.strip().rstrip("/").rsplit(":", 1)[1])
        finally:
            proc.terminate()


def check(binary, browser):
    with tempfile.TemporaryDirectory(prefix="row-install-") as temp, tempfile.TemporaryDirectory(dir="/tmp",prefix="row-op-") as short:
        root = Path(temp)
        operator = Path(short)
        source = ROOT / "row-patterns/samples/checklist.tsx"
        lock = source.with_suffix(".lock.json")
        artifact = loader.compile_source(source, lock, "Shared checklist")
        with host(binary, root / "rows.sqlite", operator, 0) as (process, port):
            actor = Actor(port)
            before = call(port,"/api/catalog")[0]["patterns"]
            assert len(before) == 4
            with ThreadPoolExecutor(max_workers=3) as pool:
                results = list(pool.map(lambda _: loader.install(operator,"default","checklist",artifact), range(3)))
            assert [r["installed"] for r in results].count(True) == 1
            digest = results[0]["digest"]
            assert all(r["digest"] == digest for r in results)
            assert process.poll() is None
            assert call(port,"/api/catalog")[0]["patterns"] == sorted(before + [{"id":"checklist","title":"Shared checklist"}],key=lambda p:p["id"])
            signature = call(port,"/api/descriptor?workload=checklist")[0]
            assert any(v["name"] == "check" and {"name":"done","type":"boolean","required":True} in v["args"] for v in signature["verbs"])
            with source.open("rb") as file:
                assert file.read().decode() == json.loads(artifact)["source"]
            invalid = json.loads(artifact)
            invalid["plan"]["events"]["bad"] = [{"op":"unimplemented"}]
            for slug,payload in [("bogus",invalid),("home",json.loads(artifact))]:
                try:
                    loader.install(operator,"default",slug,json.dumps(payload))
                    raise AssertionError("Invalid installation succeeded")
                except ValueError:
                    pass
            retained = ROOT / "row-patterns/playable/history/fabrichat-v7.json"
            wrapper = json.loads(retained.read_text())["display"]["template"][0]
            assert wrapper["presentation"] == "fabrichat"
            copied = json.loads(artifact)
            # Keep the checklist bindings valid so only the retained wrapper changes.
            copied["display"]["template"] = [{**wrapper, "children": copied["display"]["template"]}]
            try:
                loader.install(operator, "default", "untrusted-adapter", json.dumps(copied))
                raise AssertionError("A generic installed pattern acquired a built-in presentation")
            except ValueError as error:
                assert "unsupported or unbounded bindings" in str(error)
            with closing(http.client.HTTPConnection("127.0.0.1",port)) as public:
                public.request("POST","/spaces/default/install/checklist",body=artifact,
                               headers={"Content-Type":"application/json"})
                with public.getresponse() as refused:
                    assert refused.status in (404,405)

            writer_state, _ = call(port, "/api/view?workload=checklist", actor.cookie)
            assert writer_state["prediction"]["held"] == {
                "output": "items", "relation": "items",
                "actions": {"check": "id"}, "digest": digest,
            }
            assert "snapshot" not in writer_state["prediction"]
            observer, reader_cookie = call(port, "/api/session?role=reader")
            reader_state, _ = call(port, "/api/view?workload=checklist", reader_cookie.split(";")[0])
            assert "prediction" not in reader_state and observer["actor"]["role"] == "reader"
            call(port, "/plans/checklist.json?digest=" + digest)
            call(port, "/plans/checklist.json?digest=" + "0" * 64, status=404)
            assert actor.view("checklist", instance=str(uuid4()), status=404) is None

            windowed = json.loads(artifact)
            windowed["display"]["title"] = "Windowed checklist"

            windowed["plan"]["view"]["items"]["limit"] = 1
            assert loader.install(operator, "default", "windowed-checklist", json.dumps(windowed))["installed"]
            event_ids = [str(uuid4()), str(uuid4())]
            for event_id in event_ids:
                actor.event("windowed-checklist", "add", {"title": event_id}, event_id=event_id)
            windowed_state, _ = call(port, "/api/view?workload=windowed-checklist", actor.cookie)
            assert len(windowed_state["view"]["items"]) == 1
            assert "prediction" not in windowed_state
            visible_key = windowed_state["view"]["items"][0]["$key"]
            with sqlite3.connect(root / "rows.sqlite") as db:
                hidden, = db.execute(
                    "SELECT row_key FROM row_values WHERE workload='windowed-checklist' "
                    "AND relation='items' AND row_key<>?", (visible_key,),
                ).fetchone()
            actor.event("windowed-checklist", "check", {"id": hidden, "done": True})
            refreshed, _ = call(port, "/api/view?workload=windowed-checklist", actor.cookie)
            assert refreshed["view"] == windowed_state["view"] and "prediction" not in refreshed

            if browser:
                alias_source = root / "activation-checklist.tsx"
                alias_source.write_text(source.read_text().replace(
                    "onClick={() => verbs.check({ id: item.$key, done: true })}",
                    'data-browser-activation=""\n              onClick={() => verbs.check({ id: item.$key, done: true })}',
                ))
                guarded = json.loads(loader.compile_source(alias_source, lock, "Guarded checklist"))
                assert guarded["plan"] == json.loads(artifact)["plan"]
                assert loader.install(operator, "default", "activation-checklist", json.dumps(guarded))["installed"]
                actor.event("activation-checklist", "add", {"title": "Exercise both buttons"})
                ordinary = json.loads(artifact)
                ordinary["display"]["title"] = "Ordinary checklist"
                assert loader.install(operator, "default", "ordinary-checklist", json.dumps(ordinary))["installed"]
                actor.event("ordinary-checklist", "add", {"title": "Exercise both buttons"})
                subprocess.run(
                    ["node", "runtime/row-client/test/browser-activation.cjs", f"http://127.0.0.1:{port}/"],
                    cwd=ROOT, check=True, timeout=30,
                )
                subprocess.run(["node","runtime/row-client/test/installed.cjs", f"http://127.0.0.1:{port}/","Shared checklist"],cwd=ROOT,check=True)
            actor.event("checklist","add",{"title":"Keep after restart"})
            with closing(loader.OperatorConnection(operator)) as connection:
                connection.request("GET", "/spaces/default/metrics")
                with connection.getresponse() as response:
                    metrics = json.loads(response.read())
                    assert response.status == 200
                    assert metrics["space"] == "default" and metrics["queuedEvents"] == 0
                    assert metrics["store"]["receipts"] >= 1 and metrics["store"]["lastBatch"] >= 1
                    assert metrics["store"]["pendingEffects"] == 0
            with closing(http.client.HTTPConnection("127.0.0.1", port)) as public:
                public.request("GET", "/spaces/default/metrics")
                with public.getresponse() as response:
                    assert response.status == 404
            first = actor.view("checklist")
            assert any(row["title"] == "Keep after restart" for row in first["items"])
        with host(binary,root/"rows.sqlite",operator,port):
            assert actor.view("checklist") == first
            assert call(port,"/api/descriptor?workload=checklist")[0]["digest"] == digest
    print("Passed concurrent first installation, isolation from HTTP, verified plan, new verbs and durable reopen")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary",type=Path)
    parser.add_argument("--browser",action="store_true")
    args=parser.parse_args()
    check(args.binary.resolve(), args.browser)
