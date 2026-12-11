"""Measure quiet-space durable votes while one space exhausts handler fuel."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import hashlib
import json
from pathlib import Path
import platform
import random
import sqlite3
from tempfile import TemporaryDirectory
import threading
import time
from uuid import uuid4

from http_acceptance import call
from installed_pattern import ROOT, host, loader
from many_spaces import open_databases, session
from space_fairness import percentile, process_threads

WORKLOAD = "full-fuel"
ROWS = 4096
BUDGET = 131_072
BURST_WRITERS = 6
PROBE_WORKERS = 4


def admit(port, who, workload, verb, args, *, id=None, status=200):
    prefix, cookie, _ = who
    return call(port, prefix + "/event", cookie, {
        "id": id or str(uuid4()), "workload": workload, "action": verb, "args": args,
    }, status=status)[0]


def fill_ledger(path):
    with closing(sqlite3.connect(path)) as db, db:
        descriptor, = db.execute(
            "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation='ledger'",
            (WORKLOAD,),
        ).fetchone()
        descriptor = json.loads(descriptor)
        table = "p_" + hashlib.sha256((WORKLOAD + "\0" + descriptor["relation_id"]).encode()).hexdigest()
        fields = {field["storage"]: "f_" + field["id"] for field in descriptor["fields"]}
        credit, debit = fields["credit"], fields["debit"]
        db.executemany(
            f"INSERT INTO {table}(scope,row_key,visibility,{credit},{debit}) VALUES ('',?,0,1,1)",
            ((f"seed{index:04d}",) for index in range(1, ROWS)),
        )
        assert db.execute(f"SELECT count(*) FROM {table}").fetchone() == (ROWS,)


def phase(port, noise, quiet, rounds, active, randomizer, revisions, latest):
    stop = threading.Event()
    ready = threading.Event()
    progress = []
    samples = [[] for _ in quiet]

    def exhaust():
        start = time.perf_counter_ns()
        result = admit(port, noise, WORKLOAD, "burn", {"set": True}, status=422)
        assert result["error"]["code"] == "fuel_exhausted", result
        return (time.perf_counter_ns() - start) / 1_000_000

    def keep_busy():
        while not stop.is_set():
            progress.append(exhaust())
            ready.set()

    def probe(index):
        # Each neighbor has a unique writer session and commits only one
        # sampled event at a time.
        event_id = str(uuid4())
        started = time.perf_counter_ns()
        reply = admit(port, quiet[index], "lunch_poll", "cast",
                      {"optionId": "noodles", "color": "green"}, id=event_id)
        elapsed = (time.perf_counter_ns() - started) / 1_000_000
        assert reply["ok"] and reply["revision"] == revisions[index] + 1, reply
        revisions[index] = reply["revision"]
        latest[index] = event_id
        samples[index].append(elapsed)

    boundaries = []
    with ThreadPoolExecutor(BURST_WRITERS) as writers, ThreadPoolExecutor(PROBE_WORKERS) as probes:
        jobs = [writers.submit(keep_busy) for _ in range(BURST_WRITERS)] if active else []
        try:
            if active:
                assert ready.wait(10), "the noisy handler did not exhaust its fuel"
            for _ in range(rounds):
                indexes = list(range(len(quiet)))
                randomizer.shuffle(indexes)
                first = len(progress)
                list(probes.map(probe, indexes))
                boundaries.append([first, len(progress)])
        finally:
            stop.set()
            for job in jobs:
                job.result()
    if active:
        assert all(after > before for before, after in boundaries), boundaries
    return samples, progress, boundaries


def check(binary, rounds, max_ratio):
    fixture = Path(__file__).with_name("fixtures") / "full-fuel.ts"
    artifact = loader.compile_source(fixture, fixture.with_suffix(".lock.json"), "Full fuel fairness")
    steps = json.loads(artifact)["plan"]["events"]["burn"]
    assert [step["op"] for step in steps] == ["put", "require", "require"]
    assert all(step["test"]["left"]["left"]["$"] == "numberSum" for step in steps[1:]), steps
    with TemporaryDirectory(prefix="row-full-fuel-", dir="/tmp") as scratch:
        root = Path(scratch)
        spaces, operator = root / "spaces", root / "op"
        spaces.mkdir()
        neighbors = [f"neighbor-{index:02d}" for index in range(92)]
        names = ["busy", *neighbors]
        (spaces / "spaces.json").write_text(json.dumps({"spaces": names, "idle_seconds": 3600}))
        path = spaces / "busy.sqlite"
        with host(binary, spaces, operator, 0) as (_, port):
            loader.install(operator, "busy", WORKLOAD, artifact)
            noise = session(port, "busy")
            seed = admit(port, noise, WORKLOAD, "seed", {"credit": 1, "debit": 1})
            light = admit(port, noise, WORKLOAD, "burn", {"set": False})
            assert light["ok"] and light["revision"] == seed["revision"] + 1
        fill_ledger(path)
        with host(binary, spaces, operator, port) as (process, _):
            light_failure = admit(port, noise, WORKLOAD, "burn", {"set": True}, status=422)
            assert light_failure["error"]["code"] == "fuel_exhausted"
            cold_threads = process_threads(process.pid)
            def warm(name):
                who = session(port, name)
                admit(port, who, "lunch_poll", "join", {"name": "Voter"})
                reply = admit(port, who, "lunch_poll", "cast", {"optionId": "noodles", "color": "green"})
                return who, reply["revision"]

            with ThreadPoolExecutor(PROBE_WORKERS) as probes:
                warm_results = list(probes.map(warm, neighbors))
            quiet, revisions = zip(*warm_results, strict=True)
            revisions = list(revisions)
            latest = [None] * len(quiet)
            opened = {Path(p).stem for p in open_databases(process.pid, spaces)
                      if p.endswith(".sqlite") and not p.endswith(".restore.sqlite")}
            assert opened == set(names), opened
            warm_threads = process_threads(process.pid)
            measured = {False: [[] for _ in quiet], True: [[] for _ in quiet]}
            noise_time, boundaries = [], []
            randomizer = random.Random(10481)
            for active in (False, True, True, False):
                times, calls, rounds_by_progress = phase(port, noise, quiet, rounds, active, randomizer, revisions, latest)
                for output, samples in zip(measured[active], times, strict=True):
                    output.extend(samples)
                noise_time.append(calls)
                boundaries.append(rounds_by_progress if active else [])
            final_threads = process_threads(process.pid)
            assert call(port, noise[0] + "/view?workload=" + WORKLOAD, noise[1])[0]["view"]["marked"] is False
            process.kill()
            process.wait(timeout=5)

        for name, identifier, revision in zip(neighbors, latest, revisions, strict=True):
            with closing(sqlite3.connect(spaces / f"{name}.sqlite")) as db:
                status, body, ingress = db.execute(
                    "SELECT status,response,ingress FROM receipts WHERE workload='lunch_poll' AND action='cast' AND event_id=?",
                    (identifier,),
                ).fetchone()
                assert status == 200 and len(ingress) == 8 and json.loads(body)["revision"] == revision
        with closing(sqlite3.connect(path)) as db:
            assert db.execute(
                "SELECT count(*) FROM receipts WHERE workload=? AND action='burn' AND status=422",
                (WORKLOAD,),
            ).fetchone() == (1 + sum(map(len, noise_time)),)

        results = []
        for name, idle, busy in zip(neighbors, measured[False], measured[True], strict=True):
            assert len(idle) == len(busy) == 2 * rounds
            idle_p95, busy_p95 = percentile(idle, 0.95), percentile(busy, 0.95)
            results.append({"space": name, "idleP95Ms": idle_p95, "busyP95Ms": busy_p95,
                            "ratio": busy_p95 / idle_p95})
        counts = [len(times) for times in noise_time]
        summary = {
            "platform": platform.platform(), "serverProfile": binary.parent.name,
            "spaces": len(names), "samplesPerSpacePerPosture": 2 * rounds,
            "budget": BUDGET, "rowsPerFold": ROWS, "writers": BURST_WRITERS, "probes": PROBE_WORKERS,
            "busyFaultsByPhase": counts, "faultProgressByRound": boundaries,
            "exhaustedEventP95Ms": percentile(sum(noise_time, []), 0.95),
            "idleP95Ms": percentile(sum(measured[False], []), 0.95),
            "busyP95Ms": percentile(sum(measured[True], []), 0.95),
            "maxP95Ratio": max(row["ratio"] for row in results),
            "guardRatio": max_ratio,
            "operatingSystemThreads": [cold_threads, warm_threads, final_threads],
            "neighbors": results,
        }
        print(json.dumps(summary), flush=True)
        assert summary["maxP95Ratio"] <= max_ratio, summary["maxP95Ratio"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--rounds", type=int, default=12)
    parser.add_argument("--max-ratio", type=float, default=10)
    options = parser.parse_args()
    if options.rounds < 10 or options.max_ratio <= 0:
        parser.error("Use at least 20 observations per posture and a positive ratio")
    check(options.binary.resolve(), options.rounds, options.max_ratio)
