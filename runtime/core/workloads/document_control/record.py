"""Run the native comparison or verify the archived tables from their JSONL."""

import argparse
import concurrent.futures
from datetime import date
import hashlib
import json
import math
import platform
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
CORE = HERE.parents[1]
ROOT = CORE.parents[1]
RECORD = ROOT / "docs/history/compiled-row-gate-a-record.md"
sys.dont_write_bytecode = True
sys.path.insert(0, str(CORE))
import results

GROUPS = {
    "fabrichat": ["fabrichat"],
    "home": ["home"],
    "mixed": ["mixed"],
    "document_control": ["document_control", "server", "many", "changes"],
}
ARMS = ("rows", "documents")
COUNTS = ("rows_read", "pages_read", "plans_loaded", "plan_evaluations", "syncs")
TIMES = ("median_ms", "p95_ms")
FLOORS = "F1 F2 F3 F4 F5 F6 F7 F8 F9 F11 F12 F13 F14".split()
BINARY = CORE / "target/release/examples/gate-a"


def check(condition, message):
    if not condition:
        raise ValueError(message)


def command(*args):
    return subprocess.check_output(args, cwd=CORE, text=True).strip()


def lines(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def save(path, data):
    path.write_text("".join(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n"
                            for r in data))


def run(dest):
    check(not command("git", "status", "--porcelain"), "Run from a clean checkout")
    dest.mkdir(parents=True, exist_ok=False)
    (dest / "date").write_text(date.today().isoformat())
    command("cargo", "build", "--locked", "--release", "-p",
            "commonfabric-core-workloads", "--example", "gate-a")
    (dest / "tree").write_text(command("git", "rev-parse", "HEAD^{tree}"))
    (dest / "binary").write_text(hashlib.sha256(BINARY.read_bytes()).hexdigest())
    start = command("uptime")
    with (dest / "floors.jsonl").open("w") as out:
        subprocess.run(["cargo", "run", "--locked", "--release", "-p",
                        "commonfabric-core-floors", "--", *FLOORS], cwd=CORE,
                       stdout=out, check=True)

    (dest / "m0.time").write_text(f"{start}\n{command('uptime')}\n")

    def measure(name):
        start = command("uptime")
        with (dest / f"{name}.jsonl").open("w") as out:
            runner = ([BINARY, name] if name != "changes" else
                      ["cargo", "test", "--release", "--locked", "-p",
                       "commonfabric-core-workloads", "--test", "gate-a-parked", "--", "--measure"])
            subprocess.run(runner, cwd=CORE, stdout=out, check=True)
        (dest / f"{name}.time").write_text(f"{start}\n0\n{command('uptime')}\n")

    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        list(pool.map(measure, sum(GROUPS.values(), [])))


def source_tree(src):
    # A separately built test target can be added without changing gate-a.
    # Require the rebuilt primary executable to match the one timed.
    tree = (src / "tree").read_text().strip()
    if (src / "source").exists():
        check((src / "binary").read_text() == (src / "rebuilt").read_text(),
              "The primary executable changed")
        tree = (src / "source").read_text().strip()
    return tree


def collect(src, revision, dest):
    tree = source_tree(src)
    resolved = command("git", "rev-parse", revision + "^{tree}")
    check(tree == resolved, "Wrong measured source")
    sha = (src / "binary").read_text().split()[0]
    check(sha == hashlib.sha256(BINARY.read_bytes()).hexdigest(), "Wrong executable")
    hw = platform.machine()
    if sys.platform == "darwin":
        gib = int(command("sysctl", "-n", "hw.memsize")) // (1024 ** 3)
        hw = f"{command('sysctl', '-n', 'machdep.cpu.brand_string')}, {gib} GiB"
    primary = (src / "tree").read_text().strip()
    common = dict(kind="metadata", revision=revision, tree=tree, mode="release",
                  primary_tree=primary,
                  hardware=hw, machine=platform.platform(),
                  sha256=sha, date=(src / "date").read_text().strip(),
                  command="python3 workloads/document_control/record.py --run OUTPUT",
                  samples_per_arm=300, warmup="one priming read for many.warm only",
                  storage="SQLite file via Store, full_syncs from the VFS probe",
                  cold="park and reopen in process, uncontrolled OS cache")
    datasets = {}
    for group, names in GROUPS.items():
        metadata = dict(common, selectors=names, loads={})
        figures = []
        for name in names:
            start, code, end = (src / f"{name}.time").read_text().splitlines()
            check(code == "0", f"Failed run of {name}")
            metadata["loads"][name] = [start.strip(), end.strip()]
            figures.extend(lines(src / f"{name}.jsonl"))
        datasets[group] = [metadata, *sorted(figures, key=key)]
    datasets["document_control"][0]["loads"]["M0"] = [
        line.strip() for line in (src / "m0.time").read_text().splitlines()]
    floors = lines(src / "floors.jsonl")
    report = render(datasets, floors)
    for group, data in datasets.items():
        (dest / group).mkdir(parents=True, exist_ok=True)
        save(dest / group / "figures.release.jsonl", data)
    save(dest / "document_control/floors.release.jsonl", floors)
    return report


def key(row):
    return tuple(row[f] for f in ("workload", "operation", "size", "plans"))


def expected():
    cases = set()

    def add(workload, sizes, ops, mixed=False):
        for size in sizes:
            for plans in ([1, 10, 100, size] if mixed else [1]):
                for op in ops.split():
                    cases.add((workload, op, size, plans))

    add("fabrichat", [30, 120, 10000], "cold_open send expand_quote open_thread show_earlier")
    add("home", [5], "create")
    add("home", [5, 20, 100], "cold_open tab_switch add_favorite remove_favorite toggle_summaries")
    for workload in ("board", "list"):
        add(workload, [1000, 10000], "window wake edit add", True)
    cases.add(("mixed", "verify_unseen", 10000, 10000))
    add("lunch_poll", [10], "cast recast")
    add("topics", [100, 1000, 10000], "create window summary wake catch_up")
    add("many", [100, 1000, 10000], "follow")
    add("many", [2], "rule")
    add("many", [5, 20, 100], "parked warm")
    add("server", [1000], "cfc current")
    add("server", [100], "batch handler")
    add("server", [20, 200, 2000], "join")
    add("server", [100, 1000, 10000], "cold_view")
    return cases


def validate(datasets):
    pairs = {}
    versions = set()
    check(set(datasets) == set(GROUPS), "Missing workload file")
    for group, (meta, *rows) in datasets.items():
        check(meta["kind"] == "metadata" and meta["selectors"] == GROUPS[group]
              and meta["mode"] == "release", group)
        versions.add(tuple(meta[f] for f in ("revision", "tree", "sha256", "hardware", "machine")))
        for row in rows:
            case = key(row)
            expected_group = {"list": "mixed", "board": "mixed", "mixed": "mixed",
                              "home": "home", "fabrichat": "fabrichat"}.get(case[0], "document_control")
            check(group == expected_group, (case, group))
            arm = row["arm"]
            pair = pairs.setdefault(case, {})
            check(arm in ARMS and arm not in pair and row["kind"] == "figure", case)
            check(row["samples"] == 300 and all(math.isfinite(row[f]) for f in TIMES)
                  and 0 <= row["median_ms"] <= row["p95_ms"], case)
            fields = COUNTS + ("full_syncs", "events_checked", "authorization_decisions",
                               "rows_decoded", "bytes_read")
            check(all(type(row[f]) is int and row[f] >= 0 for f in fields), case)
            if "macOS" in meta["machine"] or "Darwin" in meta["machine"]:
                check(row["syncs"] == row["full_syncs"], (case, "fullfsync"))
            expected_syncs = {"edit", "add", "send", "expand_quote", "create", "cast", "recast",
                              "add_favorite", "remove_favorite", "toggle_summaries", "batch"}
            if case[1] in expected_syncs:
                check(row["syncs"] == 1, (case, "durable commit"))
            if case[1] == "rule":
                check(row["syncs"] >= 2, (case, "handoff"))
            pair[arm] = row
    check(len(versions) == 1, "Mixed builds or machines")
    check(set(pairs) == expected(), expected() ^ set(pairs))
    for case, pair in pairs.items():
        check(set(pair) == set(ARMS), case)
        for f in ("syncs", "full_syncs", "events_checked", "authorization_decisions"):
            check(pair["rows"][f] == pair["documents"][f], (case, f))
        a = pair["rows"]
        if case[0] in ("board", "list"):
            work = (a["plans_loaded"], a["plan_evaluations"])
            check(work == {"add": (0, 1), "edit": (1, 1)}.get(case[1], (0, 0)), (case, work))
    for op in ("cold_open", "send"):
        check(len({pairs["fabrichat", op, n, 1]["rows"]["rows_read"]
                   for n in (120, 10000)}) == 1, op)
    create = pairs["home", "create", 5, 1]["rows"]
    check(create["syncs"] == create["events_checked"] == 1, "Home creation")
    return pairs


def times(row):
    return " / ".join(f"{row[f]:.6g}" for f in TIMES)


def ratios(pair):
    def ratio(f):
        d = pair["rows"][f]
        return f"{pair['documents'][f] / d:.3f}×" if d else "—"
    return " / ".join(map(ratio, TIMES))


def work(row):
    return "/".join(str(row[f]) for f in COUNTS)


def misses(row, t):
    gaps = [row[f] - results.budget_ms(goal) for f, goal in zip(TIMES, [t.median, t.p95])]
    return " / ".join(f"+{gap:.5g}" if gap > 0 else "within" for gap in gaps)


# Positions refer to the Module 01 scenario tables read by core/results.py.
# Check the anchors so an inserted or reordered row cannot silently remap data.
PROBES = {
    6: ("One event: its handler", "server", "handler", 100, "Handler only"),
    7: ("The same, through", "topics", "create", 10000, "Direct write"),
    8: ("A burst", "server", "batch", 100, "Serial handlers"),
    9: ("A two-hop", "server", "join", 2000, "Loaded relations"),
    10: ("The CFC", "server", "cfc", 1000, "Kernel calls"),
    11: ("Read a 50-row", "topics", "window", 10000, "After filing"),
    12: ("Read a board", "topics", "summary", 10000, "200 activity rows"),
    13: ("Read a parked", "server", "current", 1000, "Position comparison"),
    14: ("Bring a parked", "topics", "catch_up", 10000, "Fixed checkpoint"),
    15: ("Read a cold", "server", "cold_view", 1000, "Loaded relation"),
    16: ("Wake a space", "topics", "wake", 10000, "Reopen in process"),
    17: ("A join across", "many", "follow", 10000, "One bound export"),
    18: ("A rule in", "many", "rule", 2, "Direct handoff"),
    19: ("Read a summary", "many", "warm", 100, "Repeated read"),
    20: ("The same when all", "many", "parked", 100, "Reopen in process"),
    33: ("Read a 50-row", "board", "window", 10000, "After edit"),
    34: ("Wake that board", "board", "wake", 10000, "Reopen in process"),
    35: ("One event that changes", "board", "edit", 10000, "Direct write"),
    36: ("Adding a topic", "board", "add", 10000, "Hot code"),
}


def ledger(pairs, floors):
    targets = results.targets()
    check(len(targets) == 38, "Review target mapping")
    for i, (label, t) in enumerate(targets.items()):
        if 21 <= i <= 25:
            continue
        budget = f"{t.median} / {t.p95}"
        terms = results.equation(t.floor)
        floor = terms
        if all(k in floors for k, _ in t.floor):
            floor += " = " + results.floor_times(t.floor, floors)
        else:
            floor += " (incomplete)"
        if i not in PROBES:
            reason = "Browser" if i < 6 or i >= 31 else "Search" if i >= 26 else "Change replay"
            yield [label, budget, "—", "—", "—", floor, "Unmeasured", reason]
            continue
        anchor, group, op, size, note = PROBES[i]
        check(label.startswith(anchor), label)
        pair = pairs[group, op, size, size if group == "board" else 1]
        yield [label, budget, *(times(pair[a]) for a in ARMS), ratios(pair), floor,
               misses(pair["rows"], t), f"{group}.{op} {size} · {note}"]


def details(pairs, groups):
    mixed = "list" in groups
    headers = ["Workload", "Request", "Size", "Plans"]
    if mixed:
        headers += ["1-plan rows", "1-plan docs"]
    headers += ["Rows", "Docs", "Speedup", "Row work", "Doc work"]
    rows = []
    for case, pair in sorted(pairs.items()):
        name, op, size, plans = case
        if name not in groups:
            continue
        fields = list(case)
        if mixed:
            base = pairs[name, op, size, 1]
            fields += [times(base[a]) for a in ARMS]
        rows.append([*fields, *(times(pair[a]) for a in ARMS),
                     ratios(pair), *(work(pair[a]) for a in ARMS)])
    return results.table(headers, rows)


def render(data, floor_records, *, title="Runtime, Gate A"):
    pairs = validate(data)
    meta = data["home"][0]
    floors = results.index(floor_records, "floor")
    results.validate_floors(floors, results.targets(), complete=False)
    sources = {row["revision"] for row in floors.values()}
    check(sources == {meta["revision"]} and all(not r["dirty"] for r in floors.values()),
          "Floors must be taken on the same clean revision")
    check(all(k in floors for i, t in enumerate(results.targets().values()) if i in PROBES
              for k, _ in t.floor), "Missing native reference cost")
    loads = {k: v for group in data.values() for k, v in group[0]["loads"].items()}
    rows = list(ledger(pairs, floors))
    exceeded = sum("+" in fields[6] for fields in rows)
    targets = results.table(
        ["Target", "Budget", "Rows", "Docs", "Speedup", "M0", "Excess (ms)", "Probe"],
        rows)
    room = [pairs["fabrichat", "cold_open", size, 1]["rows"] for size in (120, 10000)]
    send = pairs["fabrichat", "send", 120, 1]["rows"]
    growth = []
    for group, op, sizes in [
        ("fabrichat", "cold_open", [30, 120, 10000]),
        ("fabrichat", "send", [30, 120, 10000]),
        ("topics", "window", [100, 1000, 10000]),
        ("topics", "wake", [100, 1000, 10000]),
        ("topics", "catch_up", [100, 1000, 10000]),
        ("many", "follow", [100, 1000, 10000]),
    ]:
        reads = [pairs[group, op, n, 1]["rows"] for n in sizes]
        growth.append([f"{group}.{op}", " / ".join(map(str, sizes)),
                       *(" / ".join(str(r[f]) for r in reads)
                         for f in ("rows_read", "pages_read", "plans_loaded", "syncs"))])
    provenance = ""
    if meta["primary_tree"] != meta["tree"]:
        provenance = (f'The main run began with staged tree `{meta["primary_tree"]}`. '
                      "Adding the change-history test and rebuilding the primary "
                      "executable produced the same SHA-256.")
    check(len(loads["M0"]) == 2, "Missing floor run load")
    content = f"""---
status: historical
created: {meta["date"]}
archived: {meta["date"]}
reason: "Local release measurements of hand-written plans and their document controls at Gate A."
---

# {title}

**Gate A remains open.** This run covers {len(pairs)} pairs of native operations.
The table compares {len(PROBES)} server probes to the corresponding budgets.
{exceeded} probes exceeded at least one budget. The remaining
{len(rows) - len(PROBES)} targets lack paired measurements.
Some probes measure only part of the target. A time within budget on that part cannot
establish that the full operation passed. The decision remains with the owner.

The F6 single-sync median was {floors["F6"]["medianMs"]:.6g} ms. The
F9 parallel wake median was {floors["F9-parallel"]["medianMs"]:.6g} ms.
Compare these with the 1.5 ms durable event and 40 ms parked fan-out
budgets. Disk costs on this machine limit what the local timings can
establish about the engine. The budgets remain unchanged.

## Reading the numbers

- Each pair is median / p95 in milliseconds, or the corresponding two
  speedups (document time divided by indexed time, calculated before rounding).
  A ratio below 1 means the document arm was faster. A dash means missing data
  or a zero denominator at timer resolution. Excess gives the amount over
  the [target](../specs/compiled-row-runtime/01-targets-and-measurement.md)
  in each percentile, with no tolerance.
- The M0 column adds the measured component percentiles using the floor
  formulas in the plan. The sums serve as reference costs only. Five cross-server
  targets belong to the later gate.
- The workload tables below give the sizes and counts for each probe.
  **Work** is rows read / pages read / member plans loaded / member plan
  evaluations / syncs, the upper median of each counter. Size means messages,
  linked spaces, members, topics, voters, directory rows or participating
  spaces as applicable. A fixed-size probe has no additional scale samples.
  Plans counts distinct member plans for mixed requests. Elsewhere it is
  one workload configuration.

## Target ledger

{targets}

## Fixed windows at three sizes

{results.table(["Request", "Sizes", "Rows", "Pages", "Plans loaded", "Syncs"], growth)}

The indexed counts above show where the work changes. Only catch-up varies
unrelated commits while holding the number of entities fixed. The other
probes vary the number of source rows. The 30-message room has one
thread-only reply and returns 29 main messages. The board and Home
matrices below vary plan count and linked directories respectively.

## Measurement conditions

- Native release executable from source revision `{meta["revision"]}`,
  tree `{meta["tree"]}`. {provenance}
  Executable SHA-256 `{meta["sha256"]}`. M0 source
  `{next(iter(sources))}`. Hardware was {meta["hardware"]},
  {meta["machine"]}. This is a local machine with other work running.
  Six selectors ran concurrently, including four mixed workers. The change
  probe ran separately with some overlap. The
  package tests overlapped part of the run. Contention affects these timings,
  especially file opens and syncs. The arms alternate first position in
  every successive pair. Each arm has 300 samples, p95 at rank 285.
  Only the warm parallel request has a separate priming read.
- Each committing arm uses the same file-backed SQLite binding with macOS
  fullfsync. The binding observed the full sync calls for stable media.
  The runner checks both sync counters on every pair. No power-loss
  test was performed. WAL resets, fixture writes and cleanup are outside
  the timer. A parked request uses SpaceLifecycle to reopen in the same
  process. The OS file cache was uncontrolled. This is weaker than a fresh
  process with empty client caches.
- Both arms use hand-written verified plans and deterministic local input.
  The control stores one JSON-encoded payload per entity in a bytes field,
  drops secondary indexes on the entity tables and checks the catalog.
  It scans, decodes, filters and sorts for non-key lookups. Engine metadata,
  grants, per-occurrence state, references, logs and plan catalogs use the
  common storage paths. These ratios include codec and access-path costs.
  They do not isolate the cost of an index instruction.
- The harness compares returned values, recorded host events and authorization
  outcomes and binding syncs for every pair. Some paths check policy inside
  the executor, some use public fixtures and host checks, and some have no
  recorded host decisions. The traces do not prove identical internal checks.
  There is no claim of a complete T-TGT-13 result, production compilation,
  full ACL or label coverage, or equivalence across native and Wasm builds.
  No present-runtime control was run. The document comparison is separate.
- No browser, wire, injected delay, fresh viewer or interactive screen was
  measured. The browser targets include the two first-screen alternatives,
  shared edits and mixed client delivery. Search at specification scale
  has no matched result here. TGT-1's full
  viewer/read matrix, three sizes for fixed probes, all unrelated-history
  variants and independent recomputation of every timed result are incomplete.

{results.table(["Selector", "Load at start", "Load at finish"], sorted((k, *v) for k, v in loads.items()))}

## FabriChat

The verified send handler seeds messages. The most recent five include two
replies, a quote and a pattern reference. The main window excludes the
thread-only reply. Opening a thread reads its root, title, replies and
composer state. The host selects the thread and keeps the per-session count.
Earlier requests increase it from 30 to 60 even where the UI would hide
the button. Quote expansion updates private occurrence state. Both writes
end with a screen model read. The installed rich plan runs in the measurements.
Fallback and a second user's private state are tested separately.

At 120 and 10,000 messages the indexed open read {room[0]["rows_read"]} rows
in each case and send read {send["rows_read"]} in each. Open read
{room[0]["pages_read"]} and {room[1]["pages_read"]} pages respectively.
Equal logical counts do not fix page traffic, reopen time or scheduling.
This run cannot attribute the remaining timing difference to a single cause.

{details(pairs, {"fabrichat"})}

## Home

Creation admits one owner event, writes the profile, two default favorites,
managed and shared links, and instantiates HomeOverview and HomeItemShelf in
one durable batch. The shelf receives a writable boolean reference. Installation,
ingress reservation and post-commit inspection are untimed. This exercises
EventAdmission, excluding the full sequencer and onboarding UI.

Cold open returns one in-process response with the most recent favorites,
counts, all managed rooms and up to five joined rooms. The 5, 20 and 100 link
cases contact 5, 15 and 55 already-open directories. Offered links are
excluded. The indexed export decodes one matching row from eleven via
`exec::across`. That API requires an ordered index, so documents check
the corresponding grant and public class directly before returning the
same fields. This path differs beyond storage. Tab switch reads the
favorites shelf. Writes measure owner operations. Tests cover refusal.

{details(pairs, {"home"})}

## Mixed List and Mixed Board

Generated verified executables have distinct lineages and hashes and a
common field layout. Setup bulk-loads code into the catalog and constructs
instances and stored projections. It checks member counts, code loads and
evaluations. The list orders by sequence and the board by title, each with
a status filter. Windows follow alternating edits of the first title.
Wake reads a parked database with the interface definition retained. Editing
loads one plan using the server loader and commits the projection. Its
internal code reader does not expose page and row work to this harness.
Add checks a process-hot verified plan absent from the space, commits an
instance and projection and resets them between samples. It excludes saving
the new executable. Verification of unseen code is timed separately.

The comparison omits computed, bound and overridden title variants, nested
label diversity, client plan transfer and search. The control evaluates the
same member for writes and scans entity documents for reads. Each row
includes the one-plan reference at that size for both arms.

{details(pairs, {"board", "list"})}

{details(pairs, {"mixed"})}

## Lunch Poll and Topics

The ten-voter, ten-option Lunch Poll fixture runs the cast handler and tally,
including labels, on a fresh full snapshot, commits one vote and recasts it.
Topics runs the filing handler with a supplied counter, stores the created row,
then reads 50 and up to 200 activity rows. At size 100 there are 101 available.
Wake reads 50 before filing. These writes bypass full event sequencing.
Private backlinks and concurrent filing are separate tests.

Catch-up size counts unrelated durable title commits to the last of 100
topics. The Topics sequencer then commits 50 changes to the filing window.
The indexed arm reads the change range and refreshes 50 rows. The control
scans documents encoded from the same committed snapshot. Both reread a
fixed checkpoint, excluding change production and position advancement.
This comparison covers only the refresh read.

{details(pairs, {"lunch_poll", "topics"})}

## Server computation and many spaces

The handler probe omits incremental maintenance. Batch runs 100 handlers
serially and upserts 100 rows in one transaction, excluding concurrent
admission. Join size is rows per input relation. Join and cold view use
loaded Topics worlds after checking document round trips. Their row counts
are evaluator scans. The two arms use identical loaded data. CFC measures
800 access and 200 write checks over ten classes. Current compares a saved
input position in memory. None of these CPU-only comparisons measures
storage speedup.

Follow probes one bound directory from a supplied link. Rule stages a
handoff with the source commit and submits to the destination, ending after
the second durable commit, before acknowledgment. It excludes scheduler
dispatch and uses the public class. Parallel reads use one worker per space,
each fetching a summary and its existence label. Parked workers close their
spaces between samples. Warm workers reuse them.

{details(pairs, {"server", "many"})}

## Reproduction

From `runtime/core`, run
`python3 workloads/document_control/record.py --verify` to check the
committed figures and regenerate the tables in memory. Use
`python3 workloads/document_control/record.py --run /tmp/new-gate-a`
from a clean checkout for fresh evidence in a new directory. This leaves
the historical record untouched. Individual selectors run with
`cargo run --release --locked -p commonfabric-core-workloads --example gate-a -- fabrichat`,
substituting any selector except changes or M0 from the load table. For changes
use `cargo test --release --locked -p commonfabric-core-workloads --test gate-a-parked -- --measure`. For M0 use
`cargo run --release --locked -p commonfabric-core-floors -- {" ".join(FLOORS)}`.
Input generators live under
`workloads/` in `fabrichat/room.rs`, `home/house.rs`,
`mixed/collection.rs` and `document_control/harness/`. The four
`figures.release.jsonl` files retain the measurements. M0 samples are in
`document_control/floors.release.jsonl`.
"""
    return subprocess.run(["deno", "fmt", "--no-config", "--ext=md", "-"], cwd=ROOT, input=content,
                          text=True, capture_output=True, check=True).stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--run", type=Path)
    mode.add_argument("--verify", action="store_true")
    mode.add_argument("--collect", type=Path, help="Import a completed run into the workload tree")
    args = parser.parse_args()
    if args.run:
        run(args.run)
        report = collect(args.run, command("git", "rev-parse", "HEAD"), args.run)
        (args.run / "report.md").write_text(report)
        return
    if args.collect:
        revision = command("git", "rev-parse", "HEAD")
        print(collect(args.collect, revision, HERE.parent), end="")
        return
    data = {g: lines(HERE.parent / g / "figures.release.jsonl") for g in GROUPS}
    # Reproduce the archived heading for the byte-for-byte comparison.
    text = render(data, lines(HERE / "floors.release.jsonl"),
                  title="Compiled row runtime, Gate A")
    check(text == RECORD.read_text(), "Archived record differs from the generated table")
    print(f"Verified {len(expected())} pairs and 33 target rows")


if __name__ == "__main__":
    main()
