"""Install a fifth authored workload over the operator socket while clients are connected."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
import importlib.util
import http.client
import json
import os
from pathlib import Path
import subprocess
import tempfile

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
            copied = json.loads(artifact)
            copied["display"]["template"] = call(
                port, "/api/descriptor?workload=fabrichat"
            )[0]["template"]
            assert copied["display"]["template"][0]["presentation"] == "fabrichat"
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

            if browser:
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
