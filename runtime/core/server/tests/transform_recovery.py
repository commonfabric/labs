"""Recover an interrupted migration and reclaim a retired layout behind both fences."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import http.client
import json
from pathlib import Path
import socket
import sqlite3
from tempfile import TemporaryDirectory
import time

from http_acceptance import Actor
from installed_pattern import host, loader
from online_transform import NAME, OFFSET, fixture, operator_transform, setup, typed_table
from view_subscription import read_frame


def observe(database, statement, args=()):
    with sqlite3.connect(database) as db:
        return db.execute(statement, args).fetchone()


def wait_until(probe, seconds=15):
    end = time.monotonic() + seconds
    while not (result := probe()):
        assert time.monotonic() < end, "The recovery did not reach the required position"
        time.sleep(0.01)
    return result


def reclaim(operator, revision):
    with closing(loader.OperatorConnection(operator)) as conn:
        conn.request(
            "POST", f"/spaces/default/reclaim-layout/{NAME}", json.dumps({"lockRevision": revision}),
            {"Content-Type": "application/json"},
        )
        with conn.getresponse() as response:
            return response.status, json.load(response)


def retained_floor_fixture(database, retired_boundary):
    # Production retention advancement is an open policy decision. This
    # stopped disposable fixture removes only history older than the floor.
    with sqlite3.connect(database) as db:
        db.execute("PRAGMA foreign_keys=ON")
        ids = db.execute(
            """SELECT event.value FROM event_batches batch
               JOIN json_each(batch.events) AS event WHERE batch.sequence<=?""", (retired_boundary,),
        ).fetchall()
        db.executemany("DELETE FROM receipts WHERE ingress=?", (
            (int(ingress).to_bytes(8, "big"),) for ingress, in ids
        ))
        db.execute("DELETE FROM event_batches WHERE sequence<=?", (retired_boundary,))
        floor, = db.execute("SELECT min(sequence) FROM event_batches").fetchone()
        assert floor > retired_boundary
        db.execute("INSERT INTO crr_history_floor(singleton,floor) VALUES (1,?) ON CONFLICT(singleton) DO UPDATE SET floor=excluded.floor", (floor,))
    return floor


def check(binary):
    count = 8192
    with TemporaryDirectory(dir="/tmp", prefix="transform-recovery-") as name:
        root = Path(name)
        database, operator = root / "rows.sqlite", root / "op"
        source, candidate, field, revision = fixture(root)
        with host(binary, database, operator, 0) as (_, port):
            digest = loader.install(operator, "default", NAME, source)["digest"]
            actor = Actor(port)
        setup(database, count=count)

        request = {
            "expectedDigest": digest, "expectedLockRevision": revision,
            "artifact": candidate, "relation": "counters", "fieldId": field, "offset": OFFSET,
        }
        with host(binary, database, operator, port) as (process, _), ThreadPoolExecutor(max_workers=1) as pool:
            future = pool.submit(operator_transform, operator, request)
            watermark, = wait_until(lambda: observe(
                database, "SELECT copied FROM crr_transform_jobs WHERE auto_resume=1 AND copied>=64",
            ))
            assert watermark < count
            assert actor.view(NAME)["focus"] == 0
            actor.event(NAME, "set", {"id": "seed000000", "value": 222})
            assert actor.view(NAME)["focus"] == 222
            watermark, durable_turns = observe(
                database, "SELECT copied,turns FROM crr_transform_jobs WHERE auto_resume=1"
            )
            assert not future.done() and 0 < watermark < count and durable_turns > 0
            process.kill()
            process.wait(timeout=5)
            try:
                future.result(timeout=5)
                raise AssertionError("The interrupted migration succeeded before the kill")
            except (OSError, http.client.HTTPException):
                pass

        with host(binary, database, operator, port) as (_, _):
            writes = 0
            while observe(database, "SELECT count(*) FROM crr_transform_jobs") != (0,):
                actor.event(NAME, "set", {"id": "seed000001", "value": 1000 + writes})
                writes += 1
                assert writes < count
            assert writes > 0, "Startup returned after the migration had already completed"
            assert actor.view(NAME)["focus"] == 222 + OFFSET
            assert observe(database, "SELECT count(*) FROM crr_transform_batches")[0] > durable_turns
            status, refusal = reclaim(operator, revision + 1)
            assert status == 409 and "batch history" in refusal["error"]["message"]
            actor.event(NAME, "set", {"id": "seed000001", "value": 77})
            with sqlite3.connect(database) as db:
                table, _ = typed_table(db)
                retired, boundary = db.execute(
                    "SELECT table_name,through_batch FROM crr_transform_retired",
                ).fetchone()
                assert retired == f"{table}_retired_{revision + 1}"
                assert db.execute(f"SELECT count(*) FROM {retired}").fetchone() == (count,)

        with sqlite3.connect(database) as db:
            db.execute("INSERT INTO crr_history_floor(singleton,floor) VALUES (1,?)", (boundary + 1,))
        with host(binary, database, operator, port):
            status, refusal = reclaim(operator, revision + 1)
            assert status == 409 and "batch history" in refusal["error"]["message"]
            assert observe(database, f"SELECT count(*) FROM {retired}") == (count,)

        floor = retained_floor_fixture(database, boundary)
        with host(binary, database, operator, port) as (process, _):
            with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as stream:
                stream.request("GET", f"/api/subscribe?workload={NAME}", headers={"Cookie": actor.cookie})
                with stream.getresponse() as response:
                    assert read_frame(response)["view"]["focus"] == 222 + OFFSET
                    status, refusal = reclaim(operator, revision + 1)
                    assert status == 409 and "subscription lease" in refusal["error"]["message"]
                    stream.sock.shutdown(socket.SHUT_RDWR)
            def first_turn():
                status, report = reclaim(operator, revision + 1)
                if status == 409:
                    assert "subscription lease" in report["error"]["message"]
                    return None
                assert status == 200, report
                return report
            assert wait_until(first_turn) == {"reclaimed":False,"removedRows":64}
            assert observe(database, f"SELECT count(*) FROM {retired}") == (count - 64,)
            process.kill()
            process.wait(timeout=5)

        writes_while_reclaiming = 0
        reclaim_turns = 0
        with host(binary, database, operator, port):
            while True:
                if reclaim_turns % 8 == 0:
                    actor.event(NAME, "set", {"id": "seed000001", "value": 2000 + writes_while_reclaiming})
                    writes_while_reclaiming += 1
                    assert actor.view(NAME)["focus"] == 222 + OFFSET
                status, report = reclaim(operator, revision + 1)
                assert status == 200 and report["removedRows"] <= 64, report
                reclaim_turns += 1
                if report["reclaimed"]:
                    break
            assert observe(database, "SELECT count(*) FROM sqlite_schema WHERE name=?", (retired,)) == (0,)
            assert observe(database, "SELECT sum(removed),min(floor) FROM crr_transform_reclaims") == (count, floor)
            assert actor.view(NAME)["focus"] == 222 + OFFSET
            assert writes_while_reclaiming > 1
            actor.event(NAME, "set", {"id": "seed000000", "value": 99})
            assert actor.view(NAME)["focus"] == 99
    print(json.dumps({
        "copiedBeforeKill": watermark, "durableTurnsBeforeKill": durable_turns,
        "writesDuringStartupRecovery": writes, "reclaimTurnsAfterRestart": reclaim_turns,
        "readsAndWritesDuringReclamation": writes_while_reclaiming,
        "retiredRowsReclaimed": count, "retainedBatchFloor": floor,
    }), flush=True)
    print("Startup resumed a killed migration and reclaimed retired batches after both fences cleared")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
