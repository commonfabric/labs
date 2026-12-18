"""Disposable loopback server. Keep this process running while exercising the clients."""

import os, json, select, subprocess as sp, tempfile, time
from pathlib import Path

BASE = Path(__file__).resolve().parent.parent
BIN = BASE / "build/debug"
os.umask(0o077)
with tempfile.TemporaryDirectory(dir=BASE) as tmp:
    root = Path(tmp)
    env = dict(PATH=os.environ["PATH"], HOME=tmp, CF_JOURNAL=tmp + "/journal")

    def key(name):
        return json.loads(
            sp.check_output([BIN / "cf", "keygen", root / name], env=env)
        )["did"]

    actor = key("actor")
    server = key("seed")
    (root / "public").mkdir()
    (root / "spaces").mkdir()
    (root / "spaces/follow.json").write_text("{}")
    (root / "creation.json").write_text(
        json.dumps(
            dict(
                creators={actor: 4},
                sender_role=True,
                invitation_lifetime_ms=120000,
                invitation_by_secret=True,
            )
        )
    )
    (root / "config.json").write_text(
        json.dumps(
            dict(
                listen="127.0.0.1:0",
                static_dir=tmp + "/public",
                data_dir=tmp,
                server=server,
            )
        )
    )
    with sp.Popen(
        [
            BIN / "commonfabric-row-server",
            "--compile-mode",
            "in-process",
            root / "config.json",
        ],
        env=dict(
            env,
            CF_SIGNING_SEED_FILE=tmp + "/seed",
            TOKIO_WORKER_THREADS="2",
            CF_NATIVE=str(BASE / "native"),
        ),
        stderr=sp.PIPE,
        text=True,
    ) as proc:
        try:
            end = time.monotonic() + 35
            while not (BASE / "stop").exists():
                if time.monotonic() >= end:
                    raise TimeoutError("Server did not start")
                if not select.select([proc.stderr], [], [], 0.25)[0]:
                    continue
                line = proc.stderr.readline().strip()
                if "listening on 127.0.0.1:" in line:
                    break
                if proc.poll() is not None:
                    raise RuntimeError(line or "Server exited during startup")
                print(line, file=os.sys.stderr, flush=True)
            else:
                raise RuntimeError("Startup canceled")
            (BASE / "session.json").write_text(
                json.dumps(
                    dict(
                        env,
                        CF_SERVER="ws://" + line.split()[-1],
                        CF_KEY_FILE=tmp + "/actor",
                        CF_DEPLOYMENT=server,
                    )
                )
            )
            print(line, flush=True)
            while proc.poll() is None and not (BASE / "stop").exists():
                if select.select([proc.stderr], [], [], 0.25)[0]:
                    print(proc.stderr.readline().strip(), file=os.sys.stderr, flush=True)
        finally:
            proc.terminate()
            (BASE / "session.json").unlink(missing_ok=True)
            (BASE / "stop").unlink(missing_ok=True)
