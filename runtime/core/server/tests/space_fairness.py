"""Measure local HTTP acknowledgements with 93 open spaces and one nonstop writer."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import math
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import uuid

from http_acceptance import call, running_process
from many_spaces import open_databases, session


def process_threads(pid):
    tasks = Path(f"/proc/{pid}/task")
    if tasks.is_dir():
        return len(list(tasks.iterdir()))
    return len(subprocess.check_output(["ps", "-M", "-p", str(pid)], text=True).splitlines()) - 1


def percentile(samples, p):
    return sorted(samples)[math.ceil(len(samples) * p) - 1]


def run_phase(port, quiet, noisy, samples, active, mixed):
    stop = threading.Event()
    busy_started = threading.Event()
    previous = [None] * len(quiet)
    elapsed = [[] for _ in quiet]

    def file(target, title, body, *, chat=False):
        prefix, cookie, _ = target
        record = {"workload": "topics", "action": "file", "id": str(uuid.uuid4()),
                  "args": {"title": title, "body": body}}
        if chat:
            record.update(workload="fabrichat", action="send", args={"text":body + title})
        start = time.perf_counter_ns()
        reply, _ = call(port, prefix + "/event", cookie, record)
        assert reply["ok"], reply
        return reply["revision"], (time.perf_counter_ns() - start) / 1e6

    def keep_busy(worker):
        count = 0
        while not stop.is_set():
            file(noisy, f"Producer {worker}, record {count}", "Synthetic busy space " * 32,
                 chat=mixed and (worker + count) % 2 == 0)
            count += 1
            busy_started.set()
        return count

    def quiet_event(index):
        revision, millis = file(quiet[index], "Quiet probe " + ("noisy" if active else "idle"), "Synthetic quiet neighbor")
        if previous[index] is not None:
            assert revision == previous[index] + 1, (index, revision, previous[index])
        previous[index] = revision
        elapsed[index].append(millis)

    with ThreadPoolExecutor(max_workers=6) as writers:
        busy = [writers.submit(keep_busy, index) for index in range(6)] if active else []
        try:
            if active:
                assert busy_started.wait(timeout=10), "noisy writer never became active"
            with ThreadPoolExecutor(max_workers=4) as probes:
                for _ in range(samples):
                    list(probes.map(quiet_event, range(len(quiet))))
        finally:
            stop.set()
        count = sum(writer.result() for writer in busy)
        assert not active or count >= 6
    return elapsed, count


def check(binary, samples, mixed):
    with tempfile.TemporaryDirectory(prefix="row-fairness-") as temp:
        directory = Path(temp)
        names = [f"fair-{n:02}" for n in range(93)]
        (directory / "spaces.json").write_text(json.dumps({"spaces": names, "idle_seconds": 3600}))
        with running_process(binary, directory) as (process, port):
            idle_threads = process_threads(process.pid)
            with ThreadPoolExecutor(max_workers=4) as probes:
                actors = list(probes.map(lambda name: session(port, name), names))
            distinct = {Path(path).name.removesuffix(".sqlite") for path
                        in open_databases(process.pid, directory) if path.endswith(".sqlite")
                        and not path.endswith(".restore.sqlite")}
            assert distinct == set(names), distinct
            warm_threads = process_threads(process.pid)
            grouped = {False: [[] for _ in actors[1:]], True: [[] for _ in actors[1:]]}
            busy_counts = []
            for active in (False, True, True, False):
                elapsed, count = run_phase(port, actors[1:], actors[0], samples, active, mixed)
                for group, values in zip(grouped[active], elapsed, strict=True):
                    group.extend(values)
                busy_counts.append(count)
            per_space = [{
                "space": name,
                "quietP95Millis": percentile(quiet, 0.95),
                "noisyP95Millis": percentile(noisy, 0.95),
                "ratio": percentile(noisy, 0.95) / percentile(quiet, 0.95),
            } for name, quiet, noisy in zip(names[1:], grouped[False], grouped[True], strict=True)]
            print(json.dumps({
                "spaces": len(names),
                "mixedWorkloads": mixed,
                "eachPostPerPosture": 2 * samples,
                "busyReceiptsByPhase": busy_counts,
                "quietP95Millis": percentile(sum(grouped[False], []), 0.95),
                "noisyP95Millis": percentile(sum(grouped[True], []), 0.95),
                "maxPerSpaceP95Ratio": max(space["ratio"] for space in per_space),
                "operatingSystemThreads": [idle_threads, warm_threads, process_threads(process.pid)],
                "neighbors": per_space,
            }))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--samples-per-phase", type=int, default=8)
    parser.add_argument("--mixed", action="store_true", help="Also send FabriChat events in the noisy space")
    options = parser.parse_args()
    if options.samples_per_phase < 1:
        parser.error("sample count must be positive")
    check(options.binary.resolve(), options.samples_per_phase, options.mixed)
