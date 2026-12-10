"""Run the offline matched storage fixture and write its paired comparison."""

import argparse
from collections import defaultdict
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import tempfile


def command(*args):
    return subprocess.check_output(args, text=True).strip()


def summarize(raw_path, expected_count):
    groups = defaultdict(dict)
    for line in raw_path.read_text().splitlines():
        row = json.loads(line)
        group = (row["workload"], row["size"], row["phase"], row["format"])
        assert row["sample"] not in groups[group], row
        groups[group][row["sample"]] = row
    yield "| Workload | Seed rows | Endpoint | Samples per arm | Indexed median / p95 ms | Document median / p95 ms | Indexed / document SQLite fullscan steps (median) |"
    yield "| --- | ---: | --- | ---: | ---: | ---: | ---: |"
    for workload, size, phase in sorted({key[:3] for key in groups}):
        paired = [groups[workload, size, phase, arm] for arm in ("indexed", "document")]
        count = 1 if phase == "firstReadAfterSeedVerification" else expected_count
        assert all(set(arm) == set(range(count)) for arm in paired)
        if phase == "eventCommit":
            assert all(row["stats"]["commitHooks"] == 1 for arm in paired for row in arm.values())
        formatted = []
        scan_steps = []
        for arm in paired:
            stats = [row["stats"] for row in arm.values()]
            rank = sorted(sample["ms"] for sample in stats)
            median = f"{statistics.median(rank):.3f}" if count >= 30 else "—"
            p95 = f"{rank[math.ceil(count * 0.95)-1]:.3f}" if count >= 300 else "—"
            formatted.append(f"{median} / {p95}")
            scan_steps.append(str(statistics.median(sample["sqliteFullscanSteps"] for sample in stats)))
        yield f"| {workload} | {size} | {phase} | {count} | {formatted[0]} | {formatted[1]} | {' / '.join(scan_steps)} |"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path, help="Built row server, used only to print the installed plans")
    parser.add_argument("runner", type=Path, help="The built matched-storage Rust example")
    parser.add_argument("output", type=Path)
    parser.add_argument("--samples", type=int, default=300)
    parser.add_argument("--topics-pressure-size", type=int)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[3]
    output = args.output.resolve()
    if output.is_relative_to(root):
        parser.error("Pass an output directory outside the checkout.")
    output.mkdir()
    with tempfile.TemporaryDirectory(prefix="row-storage-pair-") as directory:
        scratch = Path(directory)
        server = Path(shutil.copy2(args.server, scratch / "server"))
        runner = Path(shutil.copy2(args.runner, scratch / "runner"))
        raw = output / "raw.jsonl"
        meta = {
            "head": command("git", "-C", str(root), "rev-parse", "HEAD"),
            "trackedDiffSha256": hashlib.sha256(
                subprocess.check_output(["git", "-C", str(root), "diff", "--binary", "HEAD"])
            ).hexdigest(),
            "runnerBinarySha256": hashlib.sha256(runner.read_bytes()).hexdigest(),
            "runnerSourceSha256": hashlib.sha256(Path(__file__).with_name("matched-storage.rs").read_bytes()).hexdigest(),
            "serverBinarySha256": hashlib.sha256(server.read_bytes()).hexdigest(),
            "host": f"{platform.system()} {platform.release()} {platform.machine()}",
            "logicalCpus": os.cpu_count(),
            "loadBefore": os.getloadavg(),
            "warmupPerCase": 5,
            "samplesPerCase": args.samples,
            "topicsPressureSize": args.topics_pressure_size,
            "seedTransactions": "one batch per arm" if args.topics_pressure_size else "one commit per event",
            "order": "ABBA across pairs",
            "storage": "SQLite WAL FULL, fullfsync ON, WAL auto-checkpoint off",
            "stableMedia": "unverified; one commit hook per accepted event, xSync calls not traced",
            "legacyControl": "out of scope; synthetic document arrangement uses the same compiled evaluator",
        }
        if platform.system() == "Darwin":
            meta["hardwareModel"] = command("sysctl", "-n", "hw.model")
        options = [str(args.topics_pressure_size)] if args.topics_pressure_size else []
        with raw.open("w", encoding="utf-8") as stdout:
            subprocess.run([runner, server, scratch / "db", str(args.samples), *options], stdout=stdout, check=True)
        meta["loadAfter"] = os.getloadavg()
        (output / "metadata.json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")
        lines = [
            "# Matched offline storage comparison",
            "",
            f"Host {meta.get('hardwareModel', meta['host'])} ({meta['host']}), {meta['logicalCpus']} logical CPUs.",
            "Both arms used the same installed compiled plan, exact events, actor roles and projected result.",
            "SQLite WAL FULL and fullfsync ON were verified. Commit hooks were counted, and physical stable media and xSync were unverified.",
            "",
            *summarize(raw, args.samples),
            "",
            "Timings are local diagnostics. Product target values are outside this run because it does not include the host admission and journal, complete CFC, maintenance, parking, a browser gesture or wire-delivered view, or qualified sync tracing.",
            "",
        ]
        (output / "summary.md").write_text("\n".join(lines), encoding="utf-8")


if __name__ == "__main__":
    main()
