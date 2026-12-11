"""Exercise and measure a normal installed bounded chronological row projection."""

import argparse
from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
from statistics import median
import sys
import tempfile
from time import perf_counter_ns

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

NAME = "thread-window"


def populate(database, history, owner, other):
    with closing(sqlite3.connect(database)) as db, db:
        encoded, = db.execute(
            "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='comments'",
            (NAME,),
        ).fetchone()
        layout = json.loads(encoded)
        table = "p_" + sha256(f"{NAME}\0{layout['relation_id']}".encode()).hexdigest()
        fields = {field["storage"]: "f_" + field["id"] for field in layout["fields"]}
        db.executemany(
            f"INSERT INTO {table}(scope,row_key,visibility,{fields['topic']},"
            f"{fields['body']},{fields['postedAt']},{fields['removed']}) VALUES('',?,0,?,?,?,?)",
            ((f"historical-{i:05}", b"General", b"Other comment", i + 100, 0)
             for i in range(history)),
        )
        db.executemany(
            "INSERT INTO rows VALUES(?,'','drafts',?,?)",
            ((NAME, json.dumps([actor, f"history-{i:05}"], separators=(",", ":")),
              json.dumps(payload(topic, "Older draft", -i - 100) | {"issuer": actor}))
             for i in range(history)
             for actor, topic in [(owner, "General"), (other, "General")]),
        )


def payload(topic, body, posted_at, removed=False):
    return {"topic": topic, "body": body, "postedAt": posted_at, "removed": removed}


def card(key, comment):
    return {"$key": key, "caption": comment["body"], "sentAt": comment["postedAt"]}


def measure(binary, artifact, size):
    with tempfile.TemporaryDirectory(prefix="row-thread-window-", dir="/tmp") as folder:
        root = Path(folder)
        db, op = root / "view.sqlite", root / "op"
        with host(binary, db, op, 0) as (_, port):
            loader.install(op, "default", NAME, artifact)
            ada, bea, other = Actor(port), Actor(port), Actor(port)
            empty = {"visibleComments": [], "visibleDrafts": []}
            assert ada.view(NAME) == bea.view(NAME) == empty
            first = payload("General", "Tie with first key", -5)
            second = payload("General", "Tie with second key", -5)
            third = payload("General", "After the tie", 0)
            latest = payload("General", "Ada's latest draft", 4)
            earlier = payload("General", "Ada's earlier draft", 2)
            private = payload("General", "Bea's draft", 8)
            archive = payload("Archive", "Archive comment", 1)
            for actor, key, data in [
                (ada, "z", second), (bea, "a", first), (ada, "b", third),
                (bea, "b-removed", payload("General", "Removed", -8, True)),
                (bea, "archive", archive),
            ]:
                actor.event(NAME, "recordComment", {"key": key} | data)
            for actor, key, data in [
                (ada, "c", earlier), (ada, "b", latest), (bea, "a", private),
                (ada, "a-removed", payload("General", "Removed draft", 50, True)),
            ]:
                actor.event(NAME, "recordDraft", {"key": key} | data)
            for actor in [ada, bea]:
                actor.event(NAME, "chooseTopic", {"topic": "General"})
        populate(db, size, ada.id, other.id)
        expected = [
            (ada, {"visibleComments": [card("a", first), card("z", second), card("b", third)], "visibleDrafts": [
                latest | {"issuer": ada.id}, earlier | {"issuer": ada.id},
                payload("General", "Older draft", -100) | {"issuer": ada.id},
            ]}),
            (bea, {"visibleComments": [card("a", first), card("z", second), card("b", third)], "visibleDrafts": [
                private | {"issuer": bea.id},
            ]}),
        ]
        times = []
        with host(binary, db, op, port):
            for repeat in range(12):
                for actor, value in expected:
                    started = perf_counter_ns()
                    actual = actor.view(NAME)
                    elapsed = (perf_counter_ns() - started) / 1_000_000
                    assert actual == value, actual
                    if repeat:
                        times.append(elapsed)
            ada.event(NAME, "chooseTopic", {"topic": "Archive"})
            assert ada.view(NAME) == (empty | {"visibleComments": [card("archive", archive)]})
            ada.event(NAME, "chooseTopic", {"topic": "Missing"})
            assert ada.view(NAME) == empty
            assert bea.view(NAME) == expected[1][1]
        return round(median(times), 3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", type=lambda path: Path(path).resolve())
    parser.add_argument("--compare", type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    source = ROOT / f"row-patterns/samples/{NAME}.ts"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Thread window")
    for size in [100, 1000, 10000]:
        result = {"history": size, "indexedMedianMs": measure(args.host, artifact, size)}
        if args.compare:
            result["baselineMedianMs"] = measure(args.compare, artifact, size)
        print(json.dumps(result), flush=True)
