"""Exercise authored and recorded random draws through install, replay, and Wasm."""

from contextlib import closing
from http.client import HTTPConnection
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


def check(binary, native, wasm):
    name = "quality-sampling"
    source = ROOT / "row-patterns/samples/quality-sampling.tsx"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Quality sampling")
    with tempfile.TemporaryDirectory(prefix="row-sampling-", dir="/tmp") as scratch:
        folder = Path(scratch)
        inline = folder / "inline-draw.tsx"
        inline.write_text(source.read_text().replace(
            "const first = context.random();",
            "const first = Math.floor(context.random());",
        ))
        denied = subprocess.run([
            "deno", "run", "--frozen", "--allow-read", "--allow-env",
            "base/pattern-compiler/src/cli.ts", inline, "--create-lock", "sample:inline-draw",
        ], cwd=ROOT, capture_output=True, text=True)
        assert denied.returncode and "Capture context.random()" in denied.stderr, denied.stderr
        operator, db = folder / "op", folder / "rows.sqlite"
        compiled = folder / "artifact.json"
        compiled.write_bytes(artifact)
        observed = []
        with host(binary, db, operator, 0) as (_, port):
            assert loader.install(operator, "default", name, artifact)["installed"]
            writer, viewer = Actor(port), Actor(port)
            frame = call(port, "/api/first?workload=" + name, writer.cookie)[0]
            assert "prediction" not in frame
            with closing(HTTPConnection("127.0.0.1", port)) as request:
                request.request("POST", "/api/event", json.dumps({
                    "id": str(uuid4()), "workload": name, "action": "sample",
                    "args": {"extra": False}, "randomSeed": "0000000000000000",
                }), {"Content-Type": "application/json", "Cookie": writer.cookie})
                response = request.getresponse()
                assert response.status == 422 and b"unknown field" in response.read()
            requests = []
            for extra in (False, True):
                event_id = str(uuid4())
                result = writer.event(name, "sample", {"extra": extra}, event_id=event_id)
                requests.append((event_id, extra, result))
                rows = viewer.view(name)["samples"]
                row = next(row for row in rows if row["$key"] == ("extra" if extra else "current"))
                observed.append({"extra": extra, "row": row})

        sidecar = Path(str(db) + ".restore.sqlite")
        with closing(sqlite3.connect(sidecar.as_uri() + "?mode=ro", uri=True)) as c:
            entries = c.execute("SELECT event_key,seed FROM admitted_random_seeds").fetchall()
            assert len(entries) == len(observed)
            seeds = {json.loads(key)[-1]: blob.hex() for key, blob in entries}
        with host(binary, db, operator, port):
            before = viewer.view(name)
            for (event_id, extra, result), sample in zip(requests, observed):
                assert writer.event(name, "sample", {"extra": extra}, event_id=event_id) == result
                writer.event(name, "sample", {"extra": not extra}, event_id=event_id, status=409)
                sample["seed"] = seeds[event_id]
            assert viewer.view(name) == before
        received = folder / "observed.json"
        received.write_text(json.dumps(observed))
        subprocess.run(["node", ROOT / "runtime/core/tests/composition/handler_random.mjs",
                        native, wasm, compiled, received], cwd=ROOT, check=True)


if __name__ == "__main__":
    check(*(Path(path).resolve() for path in sys.argv[1:]))
