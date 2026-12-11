"""Issue public event-owned fixed embeddings and query their exact nearest window."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
import math
from pathlib import Path
import sqlite3
import tempfile
import time
import uuid

from effects_loopback import Handler, action, actor, effect_path, host, sink, terminal
from installed_pattern import loader
from space_fairness import percentile

WORKLOAD = "event-embedding"
MODEL_A = {"model": "local-a", "dimension": 2}
MODEL_B = {"model": "local-b", "dimension": 2}


def coordinates(text, model):
    if text.startswith("row-"):
        number = int(text.removeprefix("row-"))
        return [number + 0.25 + (1_000 if model == MODEL_B["model"] else 0), 0.0]
    return [0.0, 0.0] if text == "late-old" else [901.0, 0.0]


class EmbeddingHandler(Handler):
    def handle(self):
        self.request.settimeout(8)
        req = json.loads(self.rfile.readline(65536))
        assert req["response"] == "embedding"
        with self.server.guard:
            first = req["key"] not in self.server.received
            self.server.received.add(req["key"])
        self.server.calls.put(req)
        text = req["text"]
        if text == "hold-restart" and first and not self.server.release.wait(8):
            return
        if text in ("late-old", "delete-pending") and not self.server.release.wait(8):
            return
        if text == "hold-new" and not self.server.resume_chunks.wait(8):
            return
        profile = {"model": req["model"], "dimension": req["dimension"]}
        vector = coordinates(text, req["model"])
        if text == "wrong-model":
            profile["model"] = "wrong"
        elif text == "wrong-dimension":
            profile["dimension"] = 3
        elif text == "wrong-size":
            vector = [0.0]
        elif text == "not-finite":
            vector = [math.inf, 0.0]
        elif text == "binary32-overflow":
            vector = [1e100, 0.0]
        try:
            self.part({"embedding": {"profile": profile, "vector": vector}})
        except (BrokenPipeError, ConnectionResetError):
            pass


def event(port, cookie, verb, args, *, id=None, status=200):
    return action(port, "/api/event", cookie, {
        "id": id or str(uuid.uuid4()), "workload": WORKLOAD, "action": verb, "args": args,
    }, status=status)


def query(port, cookie):
    return action(port, f"/api/view?workload={WORKLOAD}", cookie)["view"]["hits"]


def wait_index(database, count):
    deadline = time.monotonic() + 40
    with closing(sqlite3.connect(database)) as db:
        while True:
            indexed, = db.execute("SELECT count(*) FROM crr_embedding_current WHERE index_id IS NOT NULL").fetchone()
            if indexed == count:
                return
            assert time.monotonic() < deadline, (indexed, count)
            time.sleep(0.03)


def expected(rows, model):
    ranked = sorted((math.hypot(*coordinates(text, model)), key, text) for key, text in rows.items())
    return [
        {"row": {"id": key, "text": text, "$key": key}, "distance": distance}
        for distance, key, text in ranked[:4]
    ]


def check(binary, records):
    fixture = Path(__file__).with_name("fixtures") / "event-embedding.ts"
    artifact = json.loads(loader.compile_source(fixture, fixture.with_suffix(".lock.json"), "Event embedding"))
    artifact["embedding"] = {"relation": "documents", "key": "id", "text": "text",
                             "write": "write", "remove": "remove", "output": "hits",
                             "target": [0.0, 0.0], "limit": 4}
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="embed-fixture-") as directory, sink(EmbeddingHandler) as server:
        root = Path(directory)
        database, operator = root / "rows.sqlite", root / "op"
        with host(binary, database, server, operator=operator) as (port, _):
            loader.install(operator, "default", WORKLOAD, json.dumps(artifact))
            owner, cookie = actor(port)
            event(port, cookie, "write", {"id": "unbound", "text": "no send"}, status=422)
            assert server.calls.empty() and query(port, cookie) == []

        with host(binary, database, server, operator=operator, port=port, embedding=MODEL_A) as (_, process):
            stable_id = str(uuid.uuid4())
            pending = {"id": "restart", "text": "hold-restart"}
            receipt = event(port, cookie, "write", pending, id=stable_id)
            key = receipt["effectId"]
            first = server.calls.get(timeout=8)
            assert first == {"key": key, "model": MODEL_A["model"], "dimension": 2,
                             "response": "embedding", "text": pending["text"]}
            assert query(port, cookie) == []
            process.kill()
            process.wait(timeout=5)
            server.release.set()

        with host(binary, database, server, operator=operator, port=port, embedding=MODEL_A):
            assert server.calls.get(timeout=8) == first
            assert terminal(port, cookie, key)["kind"] == "record"
            assert query(port, cookie) == expected({"restart": pending["text"]}, MODEL_A["model"])
            assert event(port, cookie, "write", pending, id=stable_id) == receipt
            assert server.calls.empty()
            event(port, cookie, "remove", {"id": "restart"})

            server.release.clear()
            old = event(port, cookie, "write", {"id": "edition", "text": "late-old"})["effectId"]
            assert server.calls.get(timeout=8)["key"] == old
            replacement = event(port, cookie, "write", {"id": "edition", "text": "hold-new"})["effectId"]
            assert query(port, cookie) == []
            server.release.set()
            assert server.calls.get(timeout=8)["key"] == replacement
            assert terminal(port, cookie, old)["kind"] == "record" and query(port, cookie) == []
            server.resume_chunks.set()
            assert terminal(port, cookie, replacement)["kind"] == "record"
            assert query(port, cookie) == expected({"edition": "hold-new"}, MODEL_A["model"])
            event(port, cookie, "remove", {"id": "edition"})

            server.release.clear()
            deleted = event(port, cookie, "write", {"id": "gone", "text": "delete-pending"})["effectId"]
            assert server.calls.get(timeout=8)["key"] == deleted
            event(port, cookie, "remove", {"id": "gone"})
            server.release.set()
            assert terminal(port, cookie, deleted)["kind"] == "record" and query(port, cookie) == []

            for wrong in ("wrong-model", "wrong-dimension", "wrong-size", "not-finite", "binary32-overflow"):
                bad = event(port, cookie, "write", {"id": wrong, "text": wrong})["effectId"]
                assert server.calls.get(timeout=8)["key"] == bad
                assert terminal(port, cookie, bad) == {"kind": "error", "text": None}
            assert query(port, cookie) == []

            with closing(sqlite3.connect(database)) as db, db:
                db.execute("INSERT INTO crr_confidentiality VALUES(?,?,?)",
                           (WORKLOAD, 1, json.dumps([[{"user": owner}]]).encode()))
                db.execute("INSERT INTO crr_integrity VALUES(?,?,?)", (WORKLOAD, 1, b"[]"))
                db.execute("INSERT INTO crr_declared_policy VALUES(?,?,?,?)", (WORKLOAD, "documents.text", 1, 1))
            event(port, cookie, "write", {"id": "protected", "text": "not sent"}, status=422)
            assert server.calls.empty() and query(port, cookie) == []
            with closing(sqlite3.connect(database)) as db, db:
                db.execute("DELETE FROM crr_declared_policy WHERE space=?", (WORKLOAD,))
                db.execute("DELETE FROM crr_confidentiality WHERE space=?", (WORKLOAD,))
                db.execute("DELETE FROM crr_integrity WHERE space=?", (WORKLOAD,))

            rows = {f"d-{i:03}": f"row-{i:03}" for i in range(records)}
            started = time.perf_counter_ns()
            with ThreadPoolExecutor(max_workers=4) as pool:
                records_sent = list(pool.map(
                    lambda item: event(port, cookie, "write", {"id": item[0], "text": item[1]})["effectId"],
                    rows.items(),
                ))
            requests = [server.calls.get(timeout=25) for _ in records_sent]
            assert {request["key"] for request in requests} == set(records_sent)
            assert all(request["model"] == MODEL_A["model"] and request["dimension"] == 2 for request in requests)
            wait_index(database, records)
            ingestion_ms = (time.perf_counter_ns() - started) / 1e6
            wanted = expected(rows, MODEL_A["model"])

        with host(binary, database, server, operator=operator, port=port, embedding=MODEL_A):
            started = time.perf_counter_ns()
            assert query(port, cookie) == wanted
            cold_ms = (time.perf_counter_ns() - started) / 1e6
            warm_ms = []
            for _ in range(30):
                started = time.perf_counter_ns()
                assert query(port, cookie) == wanted
                warm_ms.append((time.perf_counter_ns() - started) / 1e6)
            assert server.calls.empty()

        with host(binary, database, server, operator=operator, port=port, embedding=MODEL_B):
            assert query(port, cookie) == [] and server.calls.empty()
            new = event(port, cookie, "write", {"id": "d-000", "text": "row-000"})["effectId"]
            assert server.calls.get(timeout=8) == {
                "key": new, "text": "row-000", "response": "embedding", "model": MODEL_B["model"], "dimension": 2,
            }
            assert terminal(port, cookie, new)["kind"] == "record"
            assert query(port, cookie) == expected({"d-000": "row-000"}, MODEL_B["model"])
        with host(binary, database, server, operator=operator, port=port,
                  embedding={**MODEL_B, "dimension": 3}):
            assert query(port, cookie) == []
            event(port, cookie, "write", {"id": "extra", "text": "wrong dimension"}, status=422)
            assert server.calls.empty()
    print(json.dumps({"records": records, "eventToIndexedMs": ingestion_ms, "coldReadMs": cold_ms,
                      "warmSamples": len(warm_ms), "warmP50Ms": percentile(warm_ms, 0.50),
                      "warmP95Ms": percentile(warm_ms, 0.95)}))
    print("Passed event-owned embedding decode, restart, stale replacement and deletion, exact nearest and model/dimension fencing")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--records", type=int, default=100)
    options = parser.parse_args()
    if not 4 <= options.records <= 1000:
        parser.error("Choose 4 to 1,000 records")
    check(options.binary.resolve(), options.records)
