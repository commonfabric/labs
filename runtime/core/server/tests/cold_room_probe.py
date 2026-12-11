"""Measure navigation to trusted text input over the M0 relay on a parked test space."""

import argparse
import json
import os
from pathlib import Path
import selectors
import subprocess
import tempfile
import time
from uuid import uuid4

from http_acceptance import call, running_process
from installed_pattern import ROOT
from many_spaces import open_databases, session


def measure(release, messages, samples, document):
    with tempfile.TemporaryDirectory(prefix="row-room-probe-") as folder:
        db = Path(folder)
        (db / "spaces.json").write_text(json.dumps({"spaces": ["trial"], "idle_seconds": 1}))
        os.environ["CF_ROW_RELEASE"] = str(release)
        with running_process(release / "commonfabric-row-server", db) as (server, port):
            api, cookie, actor = session(port, "trial")
            for i in range(1, messages + 1):
                receipt, _ = call(port, api + "/event", cookie, {
                    "id": str(uuid4()), "workload": "fabrichat", "action": "send",
                    "args": {"text": f"Message {i}"},
                })
                assert receipt["ok"]
            with subprocess.Popen([
                "deno", "run", "--frozen", "--allow-net=127.0.0.1", "patterns/integration/m0-delay-proxy.cli.ts",
                f"http://127.0.0.1:{port}/", "50",
            ], cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as relay:
                try:
                    with selectors.DefaultSelector() as ready:
                        ready.register(relay.stdout, selectors.EVENT_READ)
                        assert ready.select(timeout=15), "Relay did not start"
                    origin = relay.stdout.readline().strip()
                    assert origin.startswith("http://127.0.0.1:")
                    for sample in range(samples):
                        deadline = time.monotonic() + 10
                        while open_databases(server.pid, db):
                            if time.monotonic() >= deadline:
                                raise RuntimeError("Space did not park before the sample")
                            time.sleep(0.1)
                        request = dict(origin=f"http://127.0.0.1:{port}/", delayed=origin,
                                       cookie=cookie, actor=actor, messages=messages, document=document)
                        observed = subprocess.run(["node", "runtime/row-client/test/cold-room-probe.cjs"],
                                                  input=json.dumps(request), cwd=ROOT, text=True,
                                                  stdout=subprocess.PIPE, check=True, timeout=45)
                        print(json.dumps(dict(sample=sample + 1, **json.loads(observed.stdout))), flush=True)
                finally:
                    relay.stdin.close()
                    relay.wait(timeout=10)


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("release", type=Path)
    args.add_argument("--messages", type=int, choices=[30, 120], default=30)
    args.add_argument("--samples", type=int, default=20)
    args.add_argument("--document", action="store_true", help="Use the scoped one-response document path")
    options = args.parse_args()
    if options.samples < 1:
        args.error("--samples must be positive")
    measure(options.release.resolve(strict=True), options.messages, options.samples, options.document)
