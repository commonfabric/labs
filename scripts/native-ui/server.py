"""Disposable loopback server. Keep this process running while exercising the clients."""

import os, json, select, signal, subprocess as sp, sys, tempfile, time
from pathlib import Path

BASE = Path(__file__).resolve().parent.parent
BIN = BASE / "build/debug"
parent = os.getppid()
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
                # This disposable deployment permits short-lived local copies.
                # Each app still requires an explicit per-reader opt-in.
                features=dict(
                    offers=[
                        "base", "acts-for-write-bound", "lock-edits", "d52-compact",
                        "replica", "retain-output-v1:600000",
                    ],
                    requires=["base"],
                ),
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
            inputs = [proc.stderr]
            if "--delay" in sys.argv:
                inputs.append(sys.stdin)
            while os.getppid() == parent and proc.poll() is None and not (BASE / "stop").exists():
                ready = select.select(inputs, [], [], 0.25)[0]
                if proc.stderr in ready:
                    print(proc.stderr.readline().strip(), file=os.sys.stderr, flush=True)
                if sys.stdin in ready and os.read(0, 1) == b"H":
                    # Pause only this disposable child. Always release it,
                    # including when the test exits during a measurement.
                    try:
                        proc.send_signal(signal.SIGSTOP)
                        _, status = os.waitpid(proc.pid, os.WUNTRACED)
                        if not os.WIFSTOPPED(status):
                            raise RuntimeError("Server exited during the vote test")
                        os.write(1, b"H")
                        if not select.select([sys.stdin], [], [], 5)[0] or os.read(0, 1) != b"R":
                            raise RuntimeError("Missing vote test release")
                    finally:
                        proc.send_signal(signal.SIGCONT)
                    os.write(1, b"R")
        finally:
            proc.terminate()
            (BASE / "session.json").unlink(missing_ok=True)
            (BASE / "stop").unlink(missing_ok=True)
