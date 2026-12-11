"""Compare durable votes in 92 neighboring spaces while the 93rd migrates."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import tempfile
import time
from uuid import uuid4

from http_acceptance import call
from installed_pattern import host, loader
from many_spaces import open_databases, session
from online_transform import fixture, NAME, OFFSET, operator_transform, setup
from space_fairness import percentile, process_threads


def measure(binary, row_count, control_rounds):
    with tempfile.TemporaryDirectory(prefix="row-fair-migrate-", dir="/tmp") as scratch:
        root = Path(scratch)
        spaces = root / "spaces"
        spaces.mkdir()
        op = root / "op"
        op.mkdir(mode=0o700)
        neighbors = [f"voter-{n:02d}" for n in range(92)]
        names = ["transform", *neighbors]
        (spaces / "spaces.json").write_text(json.dumps({"spaces": names, "idle_seconds": 3600}))
        source, artifact, field, revision = fixture(root)
        with host(binary, spaces, op, 0) as (_, port):
            digest = loader.install(op, "transform", NAME, source)["digest"]
        database = spaces / "transform.sqlite"
        setup(database, count=row_count)
        payload = {"expectedDigest": digest, "expectedLockRevision": revision, "artifact": artifact,
                   "relation": "counters", "fieldId": field, "offset": OFFSET}

        with host(binary, spaces, op, port) as (proc, _), ThreadPoolExecutor(4) as probes, \
             ThreadPoolExecutor(1) as migration, closing(sqlite3.connect(database)) as monitor:
            cold_threads = process_threads(proc.pid)
            voters = list(probes.map(lambda name: session(port, name), neighbors))
            session(port, "transform")
            expected = [None] * len(voters)

            def send(index, action, args):
                prefix, cookie, _ = voters[index]
                event = {"id": str(uuid4()), "workload": "lunch_poll", "action": action, "args": args}
                start = time.perf_counter_ns()
                reply, _ = call(port, prefix + "/event", cookie, event)
                elapsed = (time.perf_counter_ns() - start) / 1_000_000
                assert reply["ok"] and (expected[index] is None or reply["revision"] == expected[index] + 1)
                expected[index] = reply["revision"]
                return elapsed

            def round_of_votes():
                return list(probes.map(lambda n: send(n, "cast", {"optionId": "noodles", "color": "green"}),
                                       range(len(voters))))

            list(probes.map(lambda n: send(n, "join", {"name": "Voter"}), range(len(voters))))
            opened = {Path(p).stem for p in open_databases(proc.pid, spaces)
                      if p.endswith(".sqlite") and not p.endswith(".restore.sqlite")}
            assert opened == set(names)
            warm_threads = process_threads(proc.pid)
            round_of_votes()
            before = [round_of_votes() for _ in range(control_rounds)]

            def progress():
                return monitor.execute("SELECT copied FROM crr_transform_jobs WHERE workload=?", (NAME,)).fetchone()

            job = migration.submit(operator_transform, op, payload, space="transform")
            while not job.done() and not progress():
                time.sleep(0.005)
            during = []
            boundaries = []
            for sample in range(2 * control_rounds):
                threshold = row_count * sample // (2 * control_rounds)
                first = progress()
                while first and first[0] < threshold:
                    time.sleep(0.05)
                    first = progress()
                if not first:
                    break
                elapsed = round_of_votes()
                last = progress()
                if not last:
                    break
                during.append(elapsed)
                boundaries.append([first[0], last[0]])
            result = job.result()["transformation"]
            assert result["copiedRows"] == row_count and result["recheckedRows"] == 0, result
            assert len(during) == 2 * control_rounds, "Increase the row count for complete overlapping rounds"
            after = [round_of_votes() for _ in range(control_rounds)]
            per_space = []
            for i, name in enumerate(neighbors):
                idle = [row[i] for row in before + after]
                busy = [row[i] for row in during]
                idle_p95, busy_p95 = percentile(idle, 0.95), percentile(busy, 0.95)
                per_space.append({"space": name, "idleP95Ms": idle_p95, "migrationP95Ms": busy_p95,
                                  "ratio": busy_p95 / idle_p95})
            print(json.dumps({"spaces": len(names), "controlRoundsPerSide": control_rounds,
                              "migrationRounds": len(during), "copiedByMeasuredRound": boundaries,
                              "operatingSystemThreads": [cold_threads, warm_threads, process_threads(proc.pid)],
                              "transformation": result, "maxP95Ratio": max(r["ratio"] for r in per_space),
                              "neighbors": per_space}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--rows", type=int, default=500_000)
    parser.add_argument("--control-rounds", type=int, default=12)
    options = parser.parse_args()
    if options.rows < 1 or options.control_rounds < 1:
        parser.error("rows and control rounds must be positive")
    measure(options.binary.resolve(), options.rows, options.control_rounds)
