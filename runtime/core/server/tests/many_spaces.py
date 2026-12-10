"""Wake 100 configured durable spaces through one HTTP listener and verify parking."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import fcntl
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
import uuid

from http_acceptance import call, running_process


def open_databases(pid, directory):
    fds = Path(f"/proc/{pid}/fd")
    if fds.is_dir():
        paths = []
        for fd in fds.iterdir():
            try:
                paths.append(os.readlink(fd))
            except FileNotFoundError:
                pass
    else:
        paths = subprocess.check_output(
            ["lsof", "-nP", "-p", str(pid), "-Fn"], text=True
        ).splitlines()
        paths = [line[1:] for line in paths if line.startswith("n")]
    return [p for p in paths if p.startswith(str(directory.resolve()) + "/") and ".sqlite" in p]


def session(port, name):
    prefix = f"/spaces/{name}/api"
    identity, header = call(port, prefix + "/session")
    assert f"Path=/spaces/{name}/" in header
    return prefix, header.split(";")[0], identity["actor"]["id"]


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-directory-") as temp:
        directory = Path(temp)
        names = [f"test-{n}" for n in range(100)]
        (directory / "spaces.json").write_text(json.dumps({"spaces": names, "idle_seconds": 1}))
        with running_process(binary, directory) as (process, port):
            assert list(directory.glob("*.sqlite")) == []
            with ThreadPoolExecutor(max_workers=12) as pool:
                sessions = list(pool.map(lambda name: session(port, name), names))
            assert len({i for _, _, i in sessions}) == len(names)
            first, cookie, _ = sessions[0]
            last, last_cookie, _ = sessions[-1]
            event = {"workload": "topics", "action": "file", "id": str(uuid.uuid4()), "args": {"title": "First space only", "body": ""}}
            receipt, _ = call(port, first + "/event", cookie, event)
            assert receipt == {"ok": True, "revision": 1}
            def topics(prefix, token):
                view, _ = call(port, prefix + "/view?workload=topics", token)
                return view["view"]["topics"]
            assert topics(first, cookie)[0]["title"] == "First space only"
            assert topics(last, last_cookie) == []
            call(port, last + "/view?workload=topics", cookie, status=401)
            # Hold the first writer in SQLite while another worker durably commits
            # all the other spaces. The first transaction is rolled back locally.
            with sqlite3.connect(directory / f"{names[0]}.sqlite") as blocker, ThreadPoolExecutor(max_workers=12) as pool:
                blocker.execute("BEGIN IMMEDIATE")
                queued = pool.submit(call, port, first + "/event", cookie, {**event, "id":str(uuid.uuid4())})
                def independent(t):
                    path, token, _ = t
                    outcome, _ = call(port, path + "/event", token, {**event, "id":str(uuid.uuid4()),"args":{"title":"Independent","body":""}})
                    assert outcome["ok"]
                try:
                    list(pool.map(independent,sessions[1:]))
                    assert not queued.done(), "busy writer did not overlap the other spaces"
                finally:
                    blocker.rollback()
                assert queued.result()[0]["ok"]
            limit = time.monotonic() + 10
            while open_databases(process.pid, directory) and time.monotonic() < limit:
                time.sleep(0.1)
            assert not open_databases(process.pid, directory), "idle space still has an open file"
            # The host retains its directory lock, but each parked database's
            # writer lock and file must have been released.
            for name in names:
                with (directory / f"{name}.sqlite.writer.lock").open("rb") as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            journal = directory / f"{names[0]}.sqlite.restore.sqlite"
            parked_journal = directory / "held-journal"
            journal.rename(parked_journal)
            call(port, first + "/view?workload=topics", cookie, status=500)
            assert not open_databases(process.pid, directory)
            parked_journal.rename(journal)
            assert topics(first, cookie)[0]["title"] == "First space only"
            replay, _ = call(port, first + "/event", cookie, event)
            assert replay == receipt
        with running_process(binary, directory, port):
            assert topics(first, cookie)[0]["title"] == "First space only"
            assert topics(last, last_cookie)[0]["title"] == "Independent"
    print("Passed 100-space concurrent wake, isolation, descriptor release, failed wake, replay and restart")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
