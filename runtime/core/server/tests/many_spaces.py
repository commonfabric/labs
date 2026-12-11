"""Wake 100 configured durable spaces through one HTTP listener and verify parking."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import fcntl
import http.client
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
import uuid
from unittest.mock import patch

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
    with (
        tempfile.TemporaryDirectory(prefix="row-directory-") as temp,
        tempfile.TemporaryDirectory(prefix="row-hold-", dir="/tmp") as control,
        socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener,
    ):
        directory = Path(temp)
        socket_path = str(Path(control) / "hold.sock")
        held_id = str(uuid.uuid4())
        listener.bind(socket_path)
        listener.listen()
        listener.settimeout(5)
        names = [f"test-{n}" for n in range(100)]
        (directory / "spaces.json").write_text(json.dumps({"spaces": names, "idle_seconds": 1}))
        environment = {"CF_ROW_TEST_WRITER_HOLD": f"{held_id} {socket_path}"}
        with patch.dict(os.environ, environment), running_process(binary, directory) as (process, port):
            assert list(directory.glob("*.sqlite")) == []
            start = time.monotonic()
            with ThreadPoolExecutor(max_workers=12) as pool:
                sessions = list(pool.map(lambda name: session(port, name), names))
            print(f"100 cold sessions: {time.monotonic() - start:.3f}s", flush=True)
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

            independent_ids = [str(uuid.uuid4()) for _ in sessions[1:]]

            def independent(pair):
                (path, token, _), event_id = pair
                outcome, _ = call(port, path + "/event", token, {
                    **event, "id": event_id, "args": {"title": "Independent", "body": ""},
                })
                assert outcome == {"ok": True, "revision": 1}

            # The test server has taken a writer worker and begun a SQLite
            # transaction before any neighboring write is issued.
            # The held HTTP client reads only after releasing the controller.
            held = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            try:
                held.request("POST", first + "/event", json.dumps({**event, "id": held_id}), {
                    "Cookie": cookie, "Content-Type": "application/json",
                })
                controller, _ = listener.accept()
                with controller, closing(sqlite3.connect(
                    directory / f"{names[0]}.sqlite", timeout=0
                )) as probe:
                    try:
                        probe.execute("BEGIN IMMEDIATE")
                    except sqlite3.OperationalError as error:
                        assert error.sqlite_errorcode == sqlite3.SQLITE_BUSY, error
                    else:
                        raise AssertionError("the admitted writer did not hold a SQLite transaction")
                    start = time.monotonic()
                    with ThreadPoolExecutor(max_workers=12) as pool:
                        list(pool.map(independent, zip(sessions[1:], independent_ids, strict=True)))
                    print(f"99 commits with one admitted writer held: {time.monotonic() - start:.3f}s", flush=True)
                    controller.sendall(b"\0")
                response = held.getresponse()
                assert response.status == 200
                assert json.loads(response.read()) == {"ok": True, "revision": 2}
            finally:
                held.close()

            # Separately exercise a real SQLite lock. That wait keeps the
            # production five-second timeout while a warm neighbor commits.
            assert topics(first, cookie)
            assert topics(last, last_cookie)
            with sqlite3.connect(directory / f"{names[0]}.sqlite") as blocker, ThreadPoolExecutor(max_workers=2) as pool:
                blocker.execute("BEGIN IMMEDIATE")
                queued = pool.submit(call, port, first + "/event", cookie, {**event, "id": str(uuid.uuid4())})
                try:
                    result, _ = call(port, last + "/event", last_cookie, {
                        **event, "id": str(uuid.uuid4()), "args": {"title": "SQLite lock neighbor", "body": ""},
                    })
                    assert result == {"ok": True, "revision": 2}
                    assert not queued.done(), "the SQLite writer completed before releasing the lock"
                finally:
                    blocker.rollback()
                assert queued.result()[0] == {"ok": True, "revision": 3}
            limit = time.monotonic() + 10
            while open_databases(process.pid, directory) and time.monotonic() < limit:
                time.sleep(0.1)
            assert not open_databases(process.pid, directory), "idle space still has an open file"
            # The host retains its directory lock, but each parked database's
            # writer lock and file must have been released.
            for name in names:
                with (directory / f"{name}.sqlite.writer.lock").open("rb") as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            for name, event_id in zip(names[1:], independent_ids, strict=True):
                database = (directory / f"{name}.sqlite").resolve().as_uri()
                with closing(sqlite3.connect(database + "?mode=ro", uri=True)) as db:
                    row = db.execute(
                        "SELECT response FROM receipts WHERE workload='topics' AND event_id=?",
                        (event_id,),
                    ).fetchone()
                    assert row and json.loads(row[0]) == {"ok": True, "revision": 1}, name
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
            assert {row["title"] for row in topics(last, last_cookie)} == {"Independent", "SQLite lock neighbor"}
    print("Passed 100-space concurrent wake, isolation, descriptor release, failed wake, replay and restart")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
