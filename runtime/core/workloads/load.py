"""Runs one isolated Linux deployment per case and emits one JSON line per run."""

import argparse
import json
import os
import resource
import signal
import subprocess
import sys
import tempfile
import threading
import time
from collections import Counter
from pathlib import Path


def snapshot(pid):
    """Reads process counters without walking the database during the timed phase."""
    root = Path(f"/proc/{pid}")
    fields = (root / "stat").read_text().split()
    status = dict(
        line.split(":", 1) for line in (root / "status").read_text().splitlines()
    )
    return {
        "at": time.monotonic(),
        "cpu_s": sum(map(int, fields[13:15])) / os.sysconf("SC_CLK_TCK"),
        "rss_kib": int(status["VmRSS"].split()[0]),
        "peak_kib": int(status["VmHWM"].split()[0]),
        "fds": len(os.listdir(root / "fd")),
        "threads": int(status["Threads"]),
    }


def storage(root):
    totals = {"db": 0, "wal": 0}
    for path in root.rglob("*.sqlite*"):
        if path.name.endswith((".sqlite", ".sqlite-wal")):
            try:
                totals["wal" if path.name.endswith("-wal") else "db"] += (
                    path.stat().st_size
                )
            except FileNotFoundError:
                pass  # A checkpoint can unlink the WAL between enumeration and stat.
    return totals


class DirectoryProfile:
    """Samples the server's directory workers only during write traffic."""

    def __init__(self, pid):
        tasks = Path(f"/proc/{pid}/task")
        self.workers = {}
        for task in tasks.iterdir():
            try:
                if (task / "comm").read_text().strip() == "row-directory":
                    self.workers[task] = self.ticks(task)
            except (FileNotFoundError, ProcessLookupError):
                continue
        self.last = self.workers.copy()
        self.departed = set()
        self.waits = Counter()
        self.done = threading.Event()
        self.thread = threading.Thread(target=self.sample)
        self.thread.start()

    @staticmethod
    def ticks(task):
        return sum(map(int, (task / "stat").read_text().split()[13:15]))

    def read_workers(self, sample):
        for task in self.workers:
            try:
                self.last[task] = self.ticks(task)
                if sample:
                    self.waits[(task / "wchan").read_text().strip()] += 1
            except (FileNotFoundError, ProcessLookupError):
                # A thread can exit before the process. Its last CPU count
                # is a lower bound, and the record flags the incomplete sample.
                self.departed.add(task)

    def sample(self):
        while not self.done.wait(0.05):
            self.read_workers(True)

    def finish(self):
        self.done.set()
        self.thread.join()
        self.read_workers(False)
        hz = os.sysconf("SC_CLK_TCK")
        return {
            "wait_samples": self.waits,
            "departed": len(self.departed),
            "cpu_s": [(self.last[t] - a) / hz for t, a in self.workers.items()],
        }


def stop(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=30)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
            return True
    return False


def measure(binaries, root, events, seconds, burst, profile):
    record = {}
    workers = None
    server = subprocess.Popen(
        [binaries / "commonfabric-row-server", root / "server.json"],
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        line = server.stderr.readline()
        if not line.startswith("Common Fabric server listening on 127.0.0.1:"):
            raise RuntimeError(line)

        # Drain diagnostics independently of the benchmark client's phase messages.
        def diagnostics():
            for line in server.stderr:
                print(line, end="", file=sys.stderr)

        threading.Thread(target=diagnostics, daemon=True).start()
        url = f"ws://{line.split()[-1]}/ws"
        before = storage(root)
        client = subprocess.Popen(
            [
                binaries / "load_test",
                "run",
                root / "fixture.json",
                url,
                str(events),
                str(seconds),
                str(burst),
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        phases = {}
        worker_stats = None
        try:
            for line in client.stderr:
                if line.startswith("phase "):
                    phase = line.split()[1]
                    phases[phase] = snapshot(server.pid)
                    ticks = Path(f"/proc/{client.pid}/stat").read_text().split()
                    phases[phase]["client_cpu_s"] = sum(
                        map(int, ticks[13:15])
                    ) / os.sysconf("SC_CLK_TCK")
                    if profile and phase == "active":
                        workers = DirectoryProfile(server.pid)
                    if phase == "finished" and workers:
                        worker_stats = workers.finish()
                        workers = None
                else:
                    print(line, file=sys.stderr, end="")
            output = client.stdout.read()
            if client.wait():
                raise RuntimeError("Load client failed")
            record = json.loads(output)
        finally:
            stop(client)
        for start, end in zip(phases.values(), list(phases.values())[1:]):
            for key in ("cpu", "client_cpu"):
                start[key + "_pct"] = round(
                    100
                    * (end[key + "_s"] - start[key + "_s"])
                    / (end["at"] - start["at"]),
                    1,
                )
        record.update(
            phases=phases,
            before=before,
            after=storage(root),
            nofile=resource.getrlimit(resource.RLIMIT_NOFILE)[0],
        )
        if worker_stats:
            record["directory"] = worker_stats
    finally:
        if workers:
            workers.done.set()
            workers.thread.join()
        record["forced_stop"] = stop(server)
    return record


def lat(traffic, key):
    return "/".join(
        str(traffic.get(key, {}).get(q, "–")) for q in ("p50", "p95", "p99", "max")
    )


def table(records):
    columns = [
        "Pattern",
        "Subscribed/requested",
        "Spaces",
        "Logins/s",
        "Subscribe p95 ms",
        "Ping p95 ms",
        "Sent/goal",
        "Writes/s offered",
        "Commits/s",
        "Frames/s",
        "Commit ms p50/95/99/max",
        "Peer ms p50/95/99/max",
        "Errors/refused/disconnected",
        "Pending",
        "CPU %",
        "RSS/peak KiB",
        "FDs",
        "DB/WAL bytes",
    ]
    print("|" + "|".join(columns) + "|")
    print("|---|" + "---:|" * (len(columns) - 1))
    for r in records:
        t = r.get("traffic", {})
        p = r["phases"]
        steady = p.get("finished", p["ping"])
        cpu = p.get("active", p["subscribe"]).get("cpu_pct", "–")

        print(
            f"|{r['pattern']}|{r['subscribed']}/{r['users']}|{r['spaces']}|"
            f"{r['logins_s']:.1f}|{r['subscribe_ms'].get('p95', '–')}|{r['ping_ms'].get('p95', '–')}|"
            f"{t.get('scheduled_lag_ms', {}).get('n', 0)}/{r['events']}|"
            f"{r['events'] / r['seconds']:.2f}|{t.get('commits_s', 0):.2f}|{t.get('frames_s', 0):.2f}|"
            f"{lat(t, 'commit_ms')}|{lat(t, 'peer_ms')}|{r['setup_errors'] + t.get('errors', 0)}/"
            f"{t.get('refusals', 0)}/{t.get('disconnects', 0)}|{t.get('pending', 0)}|{cpu}|{steady['rss_kib']}/"
            f"{steady['peak_kib']}|{steady['fds']}|{r['after']['db']}/{r['after']['wal']}|"
        )


def cases(args):
    """Replays inputs only. Every run gets new identities and fresh stores."""
    if args.replay:
        fields = ["pattern", "users", "spaces", "events", "seconds", "burst"]
        for line in args.replay.read_text().splitlines():
            run = json.loads(line)
            case = ":".join(str(run[key]) for key in fields)
            yield case, "directory" in run, run.get("storage") == "tmpfs"
    else:
        for case in args.cases:
            yield case, args.sample_workers, False


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--bin",
        type=Path,
        default=Path(os.getenv("CARGO_TARGET_DIR", "target")) / "release",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--table", type=Path, help="Print Markdown from a Linux run")
    mode.add_argument(
        "--replay",
        type=Path,
        help="Repeat the cases and worker sampling in a JSONL file",
    )
    parser.add_argument("--sample-workers", action="store_true")
    parser.add_argument(
        "cases", nargs="*", metavar="PATTERN:USERS:SPACES:EVENTS:SECONDS:BURST"
    )
    args = parser.parse_args()
    if (args.table or args.replay) and (args.cases or args.sample_workers):
        parser.error("File modes use the cases and sampling options in the file")
    if args.table:
        table(map(json.loads, args.table.read_text().splitlines()))
        return
    if not args.cases and not args.replay:
        parser.error("Supply at least one case")
    # The operator environment must not redirect a disposable deployment.
    for key in list(os.environ):
        if key.startswith("CF_"):
            del os.environ[key]

    def interrupted(signum, _frame):
        raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, interrupted)
    signal.signal(signal.SIGHUP, interrupted)
    for case, profile, memory in cases(args):
        pattern, users, spaces, events, seconds, burst = case.split(":")
        print(case, file=sys.stderr, flush=True)
        with tempfile.TemporaryDirectory(
            prefix="row-load-", dir="/dev/shm" if memory else None
        ) as tmp:
            root = Path(tmp) / "data"
            subprocess.run(
                [args.bin / "load_test", "seed", root, pattern, users, spaces],
                check=True,
            )
            record = measure(args.bin, root, events, seconds, burst, profile)
            if memory:
                record["storage"] = "tmpfs"
            print(json.dumps(record, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    main()
