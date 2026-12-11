"""Install a scoped scalar source, refuse hosted writes, and exercise two browser tabs."""

from contextlib import closing
import gzip
import http.client
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader


def resources(port):
    with closing(http.client.HTTPConnection("127.0.0.1", port)) as client:
        client.request("GET", "/core.wasm", headers={"Accept-Encoding": "gzip"})
        response = client.getresponse()
        assert response.status == 200
        wire = response.read()
        payload = gzip.decompress(wire) if response.getheader("Content-Encoding") == "gzip" else wire
    return {
        "wasmBytesServed": len(wire),
        "wasmGzipBytes": len(gzip.compress(payload, mtime=0)),
    }


def check(binary, browser):
    source = ROOT / "row-patterns/samples/tab-draft.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Tab draft", debug=True)
    envelope = json.loads(artifact)
    assert envelope["plan"] == {"tables": {}, "events": {}, "view": {}}
    assert set(envelope["sessionPlan"]["tables"]) == {"draft", "expanded"}
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-tab-") as folder:
        database, operator = Path(folder) / "rows.sqlite", Path(folder) / "op"
        with host(binary, database, operator, 0) as (_, port):
            result = loader.install(operator, "default", "tab-draft", artifact)
            assert result["installed"]
            for slug, edit in [
                ("mixed", lambda invalid: invalid["plan"]["events"].update(saveDraft=[])),
                ("network-link", lambda invalid: invalid["display"]["template"].append({
                    "tag": "a", "attrs": {"href": "https://example.invalid/"}, "children": ["Link"]
                })),
                ("server-seed", lambda invalid: invalid["sessionPlan"]["initial"].update(draft={})),
            ]:
                invalid = json.loads(artifact)
                edit(invalid)
                try:
                    loader.install(operator, "default", slug, json.dumps(invalid))
                except ValueError as error:
                    assert "plain tab-local scalar plan" in str(error), error
                else:
                    raise AssertionError(f"Installed an invalid session plan: {slug}")
            tampered = json.loads(artifact)
            tampered["source"] += "\n// Different source"
            try:
                loader.install(operator, "default", "changed-draft", json.dumps(tampered))
            except ValueError as error:
                assert "Invalid source debug map" in str(error), error
            else:
                raise AssertionError("Accepted a changed tab-local source under its old debug map")
            actor = Actor(port)
            assert "text" not in actor.view("tab-draft")
            actor.event("tab-draft", "saveDraft", {"text": "No server persistence"}, status=400)
            descriptor, _ = call(port, "/api/descriptor?workload=tab-draft")
            assert descriptor["sessionPlan"] == envelope["sessionPlan"]
            initial, _ = call(port, "/api/first?workload=tab-draft", actor.cookie)
            assert initial["sessionDefaults"] == {"text": "", "expanded": False}
            plan_path = "/plans/tab-draft.json?stage=session&digest="
            selected, _ = call(port, plan_path + descriptor["digest"], actor.cookie)
            assert selected == envelope["sessionPlan"]
            call(port, plan_path + "stale", actor.cookie, status=404)
            call(port, "/plans/home.json?stage=session", actor.cookie, status=404)
            if browser:
                subprocess.run(
                    ["node", "runtime/row-client/test/tab-draft.cjs", f"http://127.0.0.1:{port}/"],
                    cwd=ROOT, check=True,
                )
            print(json.dumps({
                **resources(port),
                "sessionPlanBytes": len(json.dumps(descriptor["sessionPlan"], separators=(",", ":")).encode()),
            }))
        with closing(sqlite3.connect(database)) as connection:
            for table in ["rows", "receipts"]:
                assert connection.execute(
                    f"SELECT count(*) FROM {table} WHERE workload='tab-draft'"
                ).fetchone() == (0,)
        with host(binary, database, operator, port):
            assert "text" not in actor.view("tab-draft")
            descriptor, _ = call(port, "/api/descriptor?workload=tab-draft")
            assert descriptor["sessionPlan"] == envelope["sessionPlan"]


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(), "--browser" in sys.argv)
