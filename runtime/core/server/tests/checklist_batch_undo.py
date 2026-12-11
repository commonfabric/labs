"""Undo an exact caller write from a competing HTTP Checklist batch after restart."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import sqlite3
import tempfile
from threading import Barrier
from time import monotonic
from uuid import uuid4

from checklist_lifecycle import rows
from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader


def undo(actor, original, event_id, status=200):
    return call(actor.port, "/api/checklist/undo", actor.cookie, {
        "id": event_id, "originalEventId": original,
    }, status=status)[0]


def check(binary):
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="row-undo-batch-") as folder:
        database, operator = Path(folder) / "db", Path(folder) / "op"
        source = ROOT / "row-patterns/samples/checklist.tsx"
        artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Checklist")
        with host(binary, database, operator, 0) as (process, port):
            loader.install(operator, "default", "checklist", artifact)
            author, peer = Actor(port), Actor(port)
            _, reader_cookie = call(port, "/api/session?role=reader")
            count = 64
            for i in range(count):
                author.event("checklist", "add", {"title": f"Item {i}"})
            by_title = rows(author)
            jobs = [
                (author if i % 2 == 0 else peer, str(uuid4()), by_title[f"Item {i}"]["$key"])
                for i in range(count)
            ]
            gate = Barrier(16)
            def mark(job):
                actor, event_id, key = job
                gate.wait(timeout=8)
                return actor.event("checklist", "check", {"id": key, "done": True}, event_id=event_id)

            start = monotonic()
            with ThreadPoolExecutor(max_workers=16) as pool:
                responses = list(pool.map(mark, jobs))
            write_ms = (monotonic() - start) * 1000
            assert all(row["done"] for row in rows(peer).values())
            with sqlite3.connect(database) as db:
                assert db.execute(
                    "SELECT count(*) FROM crr_primitive_layout WHERE workload='checklist' AND relation='items'"
                ).fetchone() == (1,)
                batches = [
                    json.loads(events) for events, in db.execute(
                        "SELECT events FROM event_batches WHERE workload='checklist' ORDER BY sequence"
                    )
                ]
                ingresses = [
                    int.from_bytes(ingress)
                    for ingress, in db.execute("SELECT ingress FROM crr_checklist_event_changes WHERE direct_check=1")
                ]
                assert len(ingresses) == count
                multi = {event for batch in batches if len(batch) > 1 for event in batch}
                chosen = next(
                    (i for i, (_, event_id, _) in enumerate(jobs) if str(int.from_bytes(
                        db.execute(
                            "SELECT ingress FROM receipts WHERE workload='checklist' AND action='check' AND event_id=?",
                            (event_id,),
                        ).fetchone()[0]
                    )) in multi),
                    None,
                )
                assert chosen is not None, batches
            process.kill()
            process.wait(timeout=5)

        owner, event_id, key = jobs[chosen]
        other = author if owner is peer else peer
        undo_id = str(uuid4())
        with host(binary, database, operator, port):
            assert undo(other, event_id, str(uuid4()), 422)["error"]["code"] == "undo_unavailable"
            refused = call(port, "/api/checklist/undo", reader_cookie.split(";")[0], {
                "id": str(uuid4()), "originalEventId": event_id,
            }, status=403)[0]
            assert "undo" not in refused
            start = monotonic()
            outcome = undo(owner, event_id, undo_id)
            undo_ms = (monotonic() - start) * 1000
            assert outcome["undo"] == "restored"
            assert owner.event("checklist", "check", {"id": key, "done": True}, event_id=event_id) == responses[chosen]
            assert all(row["done"] == (row["$key"] != key) for row in rows(other).values())
        with host(binary, database, operator, port):
            assert undo(owner, event_id, undo_id) == outcome
            assert all(row["done"] == (row["$key"] != key) for row in rows(other).values())

        print(json.dumps({
            "competingWrites": count, "largestBatch": max(map(len, batches)),
            "writesMs": round(write_ms, 2), "retainedUndoMs": round(undo_ms, 2),
        }))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
