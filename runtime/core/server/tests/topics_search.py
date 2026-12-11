"""Exercise public FTS5 through the HTTP host and legacy-store backfill."""

import json
import os
import pathlib
import selectors
import sqlite3
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import uuid
from contextlib import contextmanager


@contextmanager
def server(binary, path, catalog):
    environment = os.environ.copy()
    if catalog is not None:
        environment.pop("CF_ROW_RELEASE", None)
        environment["CF_ROW_CATALOG"] = str(catalog)
    process = subprocess.Popen([binary, path, "0"], stdout=subprocess.PIPE, text=True, env=environment)
    try:
        with selectors.DefaultSelector() as ready:
            ready.register(process.stdout, selectors.EVENT_READ)
            assert ready.select(10), "row server did not announce its port"
        line = process.stdout.readline().strip()
        assert line.startswith("Compiled row server listening on http://127.0.0.1:"), line
        yield line.rsplit(" ", 1)[1].rstrip("/")
    finally:
        if process.poll() is None:
            process.terminate()
        process.wait(timeout=10)


def exchange(origin, route, cookie=None, event=None):
    headers = {"Origin": origin}
    if cookie:
        headers["Cookie"] = cookie
    data = None
    if event is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(event).encode()
    req = urllib.request.Request(origin + route, data, headers)
    try:
        response = urllib.request.urlopen(req, timeout=5)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        return response.status, response.headers, json.loads(response.read())


def session(origin, reader=False):
    status, headers, payload = exchange(origin, "/api/session" + ("?role=reader" if reader else ""))
    assert status == 200
    if reader:
        assert payload["actor"]["role"] == "reader"
    return headers["Set-Cookie"].split(";", maxsplit=1)[0]


def search(origin, text, cookie=None, prefix=False):
    qs = urllib.parse.urlencode({"query": text, "prefix": str(prefix).lower()})
    return exchange(origin, "/api/search?" + qs, cookie)


def file(origin, cookie, title, body):
    return exchange(origin, "/api/event", cookie, {
        "id": str(uuid.uuid4()), "workload": "topics", "action": "file",
        "args": {"title": title, "body": body},
    })


def copy_legacy_source(source, target):
    # A legacy fixture keeps only the original row/session tables.
    with sqlite3.connect(source) as old, sqlite3.connect(target) as current:
        for table in ("sessions", "spaces", "rows", "receipts"):
            schema, = old.execute("SELECT sql FROM sqlite_schema WHERE name=?", (table,)).fetchone()
            current.execute(schema)
            rows = old.execute(f"SELECT * FROM {table}").fetchall()
            if rows:
                slots = ",".join("?" for _ in rows[0])
                current.executemany(f"INSERT INTO {table} VALUES ({slots})", rows)


def check(binary, catalog=None):
    with tempfile.TemporaryDirectory(prefix="row-topics-search-") as tmp:
        db = pathlib.Path(tmp) / "current.sqlite"
        legacy = pathlib.Path(tmp) / "legacy.sqlite"
        with server(binary, db, catalog) as origin:
            assert search(origin, "cafe")[0] == 401
            host = session(origin)
            status, headers, initial = exchange(origin, "/api/first?workload=topics&role=reader")
            assert status == 200 and initial["actor"]["role"] == "reader"
            assert initial["view"]["topics"] == []
            visitor = headers["Set-Cookie"].split(";", maxsplit=1)[0]
            again = exchange(origin, "/api/first?workload=topics&role=writer", visitor)
            assert again[2]["actor"] == initial["actor"] and "Set-Cookie" not in again[1]
            assert file(origin, host, "🧪 Café", "Meeting agenda")[0] == 200
            assert file(origin, host, "Other topic", "Unrelated record")[0] == 200
            status, _, reply = search(origin, "cafe agen", visitor, prefix=True)
            assert status == 200, reply
            assert reply["revision"] == 2
            hit, = reply["hits"]
            assert hit["title"] == "🧪 Café"
            assert hit["key"] == "[1]"
            assert hit["spans"] == [
                {"field": 0, "start": 3, "end": 7},
                {"field": 1, "start": 8, "end": 14},
            ]
            assert search(origin, 'title:"cafe" OR *', visitor)[2]["hits"] == []
            assert search(origin, "A" * 2049, visitor)[0] == 400
            assert search(origin, "unrelated", visitor)[2]["hits"][0]["key"] == "[2]"
            assert file(origin, visitor, "Reader write", "Must be refused")[0] == 403
            assert search(origin, "refused", visitor)[2]["hits"] == []
        copy_legacy_source(db, legacy)
        for path in (db, legacy):
            with server(binary, path, catalog) as origin:
                visitor = session(origin, reader=True)
                result = search(origin, "cafe agen", visitor, prefix=True)[2]
                if path == legacy and catalog is not None:
                    # Revision 29 kept filing time only in the omitted activity index.
                    assert result["hits"][0]["activity"] == {"commentCount": 0, "commentRevision": 0}
                    assert result["revision"] == reply["revision"]
                    assert {k: v for k, v in result["hits"][0].items() if k != "activity"} == {
                        k: v for k, v in reply["hits"][0].items() if k != "activity"
                    }
                else:
                    # The current plan also stores the clock in an authored row.
                    assert result == reply
                writer = session(origin)
                assert file(origin, writer, "Later topic", "Side observation")[0] == 200
                assert search(origin, "observation", visitor)[2]["hits"][0]["key"] == "[3]"


def main(binary):
    check(binary)
    source = pathlib.Path(__file__).resolve().parents[4] / "row-patterns/playable/topics.tsx"
    artifact = json.loads((source.parent / "history/topics-v6.json").read_bytes())
    with tempfile.TemporaryDirectory(prefix="row-search-v6-") as directory:
        catalog = pathlib.Path(directory) / "catalog.json"
        catalog.write_text(json.dumps([{
            "id": "topics", "private": False, "predict": False,
            "file": str(source), "artifact": artifact,
        }]))
        check(binary, catalog)
    print("Topic search, Unicode spans, reader scope, restart and both activity backfills passed")


if __name__ == "__main__":
    main(sys.argv[1])
