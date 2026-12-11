"""Measure managed reader park/wake on matching typed and ordinary SQLite stores."""

import argparse
from contextlib import ExitStack, closing, contextmanager
import fcntl
from hashlib import file_digest
from http.client import HTTPConnection
import json
from pathlib import Path
import platform
import re
import socket
import sqlite3
from statistics import median
import subprocess
from tempfile import TemporaryDirectory
from time import monotonic, sleep
from uuid import UUID

from http_acceptance import call
from installed_pattern import ROOT, host, loader
from many_spaces import open_databases
from typed_conversion import clone
from typed_installation import physical, window_work
from view_subscription import apply_patch, read_frame

SPACE = "accounting"
PREFIX = f"/spaces/{SPACE}/api"
TABLES = ("indexed", "retained")
LIMIT = 50


def source_artifacts(root):
    source = ROOT / "row-patterns/samples/typed-board.ts"
    authored = source.read_text()
    assert authored.count(".slice(0, 5)") == authored.count("title: task.title,") == 1
    base = authored.replace(".slice(0, 5)", f".slice(0, {LIMIT})")
    artifacts = {}
    for workload in TABLES:
        target = root / f"{workload}.ts"
        lock = source.with_suffix(".lock.json")
        text = base
        if workload == "retained":
            # A filtered output falls outside direct window pushdown. Keep
            # both returned windows bounded while demanding the full relation.
            text = text.replace(
                "interface View {", "interface View {\n  completed: (Task & { $key: string })[];",
            )
            marker = "pattern<State, View>(({ tasks }) => ({"
            assert text.count(marker) == 1
            text = text.replace(marker, marker + """
  completed: tasks.filter((task) => task.done === true).toSorted((left, right) =>
    (right.priority - left.priority) || compareRowKeys(left, right)
  ).slice(0, 1).map((task) => ({
    $key: rowKey(task), title: task.title, priority: task.priority, done: task.done,
  })),""")
            target.write_text(text)
            lock = target.with_suffix(".lock.json")
            lock.write_bytes(subprocess.check_output([
                "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
                "base/pattern-compiler/src/cli.ts", target, "--create-lock",
                "compiled-row-local/storage-accounting",
            ], cwd=ROOT, timeout=30))
        else:
            target.write_text(text)
        artifacts[workload] = loader.compile_source(
            target, lock, f"Public tasks ({workload})"
        )
    return artifacts


def manifest(root):
    root.mkdir()
    (root / "spaces.json").write_text(json.dumps({"spaces": [SPACE], "idle_seconds": 1}))
    return root / f"{SPACE}.sqlite"


def session(port, role):
    reply, cookie = call(port, PREFIX + f"/session?role={role}")
    assert reply["actor"]["role"] == role
    return reply["actor"]["id"], cookie.split(";")[0]


def view(port, token, workload):
    reply, _ = call(port, PREFIX + f"/view?workload={workload}", token)
    return reply


def send(port, token, event, status=200):
    return call(port, PREFIX + "/event", token, event, status=status)[0]


def seed(binary, root, artifacts):
    directory = root / "base"
    database = manifest(directory)
    retained = {}
    with host(binary, directory, root / "seed-op", 0) as (_, port):
        identity, writer = session(port, "writer")
        readers = [session(port, "reader") for _ in range(2)]
        assert len({identity, *(identity for identity, _ in readers)}) == 3
        for index, workload in enumerate(TABLES, start=1):
            assert loader.install(root / "seed-op", SPACE, workload, artifacts[workload])["installed"]
            event = {"id": str(UUID(int=index, version=4)), "workload": workload, "action": "add",
                     "args": {"title": "Original durable task ✨", "priority": 2**45, "done": True}}
            receipt = send(port, writer, event)
            first, = view(port, writer, workload)["view"]["tasks"]
            retained[workload] = (event, receipt, first)
    return database, port, writer, readers, retained


def rows(count):
    for number in range(count - 1):
        yield f"fixture-{number:08}", {
            "title": f"Task {number:08} " + "é" * 255, "priority": number, "done": number % 3 == 0,
        }


def populate(database, layout, count):
    with closing(sqlite3.connect(database)) as db, db:
        if layout == "json":
            previous = db.execute("""
                SELECT workload,scope,relation,row_key,body FROM row_values
                WHERE workload IN ('indexed','retained')
            """).fetchall()
            db.execute("DROP VIEW row_values")
            for workload in TABLES:
                table, _ = physical(db, workload)
                db.execute(f"DROP TRIGGER {table}_no_json_insert")
                db.execute(f"DROP TRIGGER {table}_no_json_rekey")
                db.execute(f"DROP TABLE {table}")
            db.execute("DELETE FROM crr_primitive_layout")
            db.executemany("INSERT INTO rows VALUES(?,?,?,?,?)", previous)
            db.execute("PRAGMA user_version=1")
        for workload in TABLES:
            if layout == "typed":
                table, fields = physical(db, workload)
                db.executemany(f"""
                    INSERT INTO {table}(scope,row_key,visibility,{fields['title']},{fields['priority']},{fields['done']})
                    VALUES('',?,0,?,?,?)
                """, ((key, row["title"].encode(), row["priority"], int(row["done"]))
                      for key, row in rows(count)))
            else:
                db.executemany("INSERT INTO rows VALUES(?,'','tasks',?,?)",
                               ((workload, key, json.dumps(row, ensure_ascii=False))
                                for key, row in rows(count)))


def sampled(pid, heap):
    command = ["ps", "-o", "rss=", "-p", str(pid)]
    values = [int(subprocess.check_output(command, text=True, timeout=3).strip()) for _ in range(3)]
    memory = {"rssKiB": int(median(values)), "rssSamplesKiB": values}
    if heap:
        output = subprocess.check_output(
            ["/usr/bin/heap", "-s", "--noContent", str(pid)], text=True, timeout=15,
        )
        total = re.search(r"(?m)^All zones: (\d+) nodes \((\d+) bytes\)$", output)
        assert total is not None, output[:400]
        memory["liveMallocNodes"], memory["liveMallocBytes"] = map(int, total.groups())
    return memory


def writer_free(database):
    # A cold, newly cloned database acquires its first writer lock on wake.
    try:
        handle = Path(f"{database}.writer.lock").open("rb")
    except FileNotFoundError:
        return True
    with handle as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False
        return True


def parked(pid, directory, database, heap=False):
    deadline = monotonic() + 8
    while True:
        descriptors = open_databases(pid, directory)
        if not descriptors and writer_free(database):
            return sampled(pid, heap)
        assert monotonic() < deadline, descriptors
        sleep(0.1)


@contextmanager
def managed_reader(port, token, workload):
    with closing(HTTPConnection("127.0.0.1", port, timeout=10)) as connection:
        connection.request("GET", PREFIX + f"/subscribe?workload={workload}", headers={"Cookie": token})
        with connection.getresponse() as reply:
            assert reply.status == 200, reply.status
            try:
                yield reply, read_frame(reply)
            finally:
                if connection.sock is not None:
                    connection.sock.shutdown(socket.SHUT_RDWR)


def bounded_read(database, layout, expected, sqlite_cli):
    with closing(sqlite3.connect(database)) as db:
        if layout == "typed":
            table, fields = physical(db, "indexed")
            statement = f"""
                SELECT row_key,{fields['title']},{fields['priority']},{fields['done']}
                FROM {table} WHERE visibility=0 AND scope=''
                ORDER BY {fields['priority']} DESC,row_key LIMIT {LIMIT}
            """

            def decode(row):
                return {"$key": row[0], "title": row[1].decode(),
                        "priority": row[2], "done": bool(row[3])}
        else:
            statement = f"""
                SELECT row_key,body FROM rows WHERE workload='indexed' AND scope='' AND relation='tasks'
                ORDER BY json_extract(body,'$."priority"') DESC,row_key LIMIT {LIMIT}
            """

            def decode(row):
                return {"$key": row[0], **json.loads(row[1])}

        result, steps, query = window_work(db, statement, decode)
        assert result == expected
        assert any("window_" in entry for entry in query) and all("TEMP B-TREE" not in entry for entry in query), query
        measured = {"rows": len(result), "vmSteps": steps, "query": query}
        if sqlite_cli:
            # Keep the first connection to supply WAL sidecars. The shell
            # starts with its own cold pager cache.
            stats = subprocess.check_output(
                [sqlite_cli, "-batch", "-readonly", "-init", "/dev/null", database,
                 "-cmd", ".stats stmt", statement], text=True, timeout=10,
            )
            counters = {
                field: int(value) for field, value in re.findall(
                    r"(?m)^(Page cache hits|Page cache misses|Fullscan Steps|Sort Operations|Virtual Machine Steps):\s+(\d+)",
                    stats,
                )
            }
            assert counters["Fullscan Steps"] == counters["Sort Operations"] == 0
            assert counters["Page cache hits"] + counters["Page cache misses"] > 0
            measured["sqliteCliCold"] = counters
        return measured


def check(binary, root, seed_inputs, layout, count, heap, sqlite_cli):
    source, port, writer, readers, durable = seed_inputs
    directory = root / f"{layout}-{count}"
    database = manifest(directory)
    clone(source, database)
    populate(database, layout, count)
    expected = {
        name: [entry[2], *[
            {"$key": key, **row} for key, row in reversed(list(rows(count))[-(LIMIT - 1):])
        ]]
        for name, entry in durable.items()
    }
    operator = root / f"op-{layout}-{count}"
    measures = {}
    with host(binary, directory, operator, port) as (child, _):
        # Operator startup briefly opens each stored space to discover pending transforms.
        measures["cold"] = parked(child.pid, directory, database, heap)
        for workload in TABLES:
            with ExitStack() as cleanup:
                watchers = [
                    cleanup.enter_context(managed_reader(port, cookie, workload))
                    for _, cookie in readers
                ]
                for (actor, _), (_, first) in zip(readers, watchers, strict=True):
                    assert first["kind"] == "snapshot" and first["revision"] == 1
                    assert first["actor"] == {"id": actor, "role": "reader"}
                    assert first["view"]["tasks"] == expected[workload]
                    if workload == "retained":
                        assert first["view"]["completed"] == expected[workload][:1]
                assert open_databases(child.pid, directory) and not writer_free(database)
                measures[f"{workload}ActiveTwo"] = sampled(child.pid, heap)
                if workload == "retained":
                    revised = {**expected[workload][0], "title": "Edited with both readers present"}
                    update = {
                        "id": str(UUID(int=3, version=4)), "workload": workload, "action": "revise",
                        "args": {"id": revised["$key"], **{
                            field: revised[field] for field in ("title", "priority", "done")
                        }},
                    }
                    updated = send(port, writer, update)
                    assert updated["revision"] == 2
                    expected[workload][0] = revised
                    for reply, first in watchers:
                        delta = read_frame(reply)
                        assert (delta["kind"], delta["base"], delta["revision"]) == ("delta", 1, 2)
                        state = {"view": first["view"]}
                        for change in delta["changes"]:
                            state = apply_patch(state, change)
                        assert state["view"]["tasks"] == expected[workload]
                        assert state["view"]["completed"] == expected[workload][:1]
                    measures["retainedAfterEditActiveTwo"] = sampled(child.pid, heap)
            measures[f"{workload}AfterPark"] = parked(child.pid, directory, database, heap)
            assert view(port, readers[0][1], workload)["view"]["tasks"] == expected[workload]
            parked(child.pid, directory, database)
        event, receipt, _ = durable["indexed"]
        assert send(port, writer, event) == receipt
        send(port, writer, {**event, "args": {**event["args"], "priority": 0}}, status=409)
        parked(child.pid, directory, database)
    with host(binary, directory, operator, port):
        assert send(port, writer, event) == receipt
        assert send(port, writer, update) == updated
        for workload in TABLES:
            assert view(port, readers[-1][1], workload)["view"]["tasks"] == expected[workload]
    with closing(sqlite3.connect(database)) as db:
        assert db.execute("SELECT count(*) FROM receipts WHERE workload IN ('indexed','retained')").fetchone() == (3,)
        assert db.execute("SELECT count(*) FROM row_values WHERE relation='tasks'").fetchone() == (count * 2,)
        assert db.execute("SELECT count(*) FROM rows WHERE relation='tasks'").fetchone() == (
            count * 2 if layout == "json" else 0,
        )
    index = bounded_read(database, layout, expected["indexed"], sqlite_cli)
    print(json.dumps({"layout": layout, "populationPerRelation": count, "memory": measures,
                      "sqliteIndex": index}, sort_keys=True), flush=True)
    return index["vmSteps"]


def run(binary, populations, heap, sqlite_cli):
    with TemporaryDirectory(dir="/tmp", prefix="row-account-") as scratch:
        root = Path(scratch)
        with binary.open("rb") as executable:
            identity = file_digest(executable, "sha256").hexdigest()
        print(json.dumps({"binarySha256": identity, "platform": platform.platform(),
                          "referenceSqlite": sqlite3.sqlite_version}, sort_keys=True))
        inputs = seed(binary, root, source_artifacts(root))
        for layout in ("json", "typed"):
            steps = [check(binary, root, inputs, layout, count, heap, sqlite_cli) for count in populations]
            assert len(set(steps)) == 1, (layout, steps)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--population", type=int, nargs="+", default=[100, 1000, 10000])
    parser.add_argument("--darwin-heap", action="store_true", help="Read live malloc sizes via macOS heap")
    parser.add_argument("--sqlite-cli", type=Path, help="Measure cold SQLite pager calls in an independent CLI")
    args = parser.parse_args()
    if min(args.population) < LIMIT or len(set(args.population)) != len(args.population):
        parser.error("Use distinct populations of at least 50 rows")
    if args.darwin_heap and platform.system() != "Darwin":
        parser.error("--darwin-heap requires macOS")
    run(args.binary.resolve(), args.population, args.darwin_heap, args.sqlite_cli)
