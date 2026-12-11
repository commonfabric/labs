"""Join recorded floor, control, and engine evidence against the M0 target tables."""

import argparse
import json
import math
from pathlib import Path
import shlex
import statistics
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[2]
SPEC = ROOT / "docs/specs/compiled-row-runtime/01-targets-and-measurement.md"
SECTIONS = {
    "End-to-end targets", "Server targets", "Search targets", "Mixed-kind targets",
}

# Exact target labels and equations from the M0.7 target table.
TARGETS = {
    "Cold open of an existing Home or room": (("F16-browser", 1), ("F9-single", 1), ("F1-sqlite", 1), ("F17", 1)),
    "First-time Home creation": (("F16-browser", 1), ("F14", 1), ("F7", 1), ("F17", 1)),
    "Shared edit, second viewer": (("F16-browser", 1), ("F5-native", 1), ("F6", 1), ("F15", 1)),
    "Shared edit, local feedback": (("F5-wasm", 1), ("F15", 1)),
    "Shared edit, durable confirmation": (("F16-browser", 1), ("F5-native", 1), ("F6", 1)),
    "Shared edit, convergence": (("F16-browser", 1), ("F5-native", 1), ("F6", 1), ("F15c", 1)),
    "One event: its handler, its CFC check, and one incremental derivation step": (("F5-native", 1),),
    "The same, through the durable commit": (("F5-native", 1), ("F6", 1)),
    "A burst of 100 concurrent events aimed at one pattern, until all are durably settled, with no commit rolled back for a conflict": (("F5-native", 100), ("F7", 1)),
    "A two-hop join or walk over 2,000 rows, with no state kept for it": (("F3-single", 1),),
    "The CFC check of a commit with 800 reads and 200 writes": (("F4", 1),),
    "Read a 50-row window of a maintained view": (("F1-memory", 1),),
    "Read a board summary of about 200 rows from a maintained view": (("F2-200", 1),),
    "Read a parked view that has not changed": (("F11", 1),),
    "Bring a parked view up to date with 50 changes that concern it, among 10,000 commits that do not": (("F12", 1),),
    "Read a cold view once over 1,000 rows already in memory, writing nothing durable and retaining no heap after returning. A `skip` read that owes an audit record is a durable event and has that target (VIEW-10).": (("F2-1000", 1),),
    "Wake a space parked on disk, and return a read or fire a rule": (("F9-single", 1), ("F1-sqlite", 1)),
    "A join across two spaces, or following a statement into another space": (("F3-cross", 1),),
    "A rule in one space fired by a commit in another, through both durable commits": (("F5-native", 2), ("F8", 1)),
    "Read a summary and its labels from 100 spaces in parallel": (("F13", 1),),
    "The same when all 100 spaces start parked on local solid-state storage": (("F9-parallel", 1),),
    "Read from a mirror of a remote projection, held under a current lease": (("F1-memory", 1),),
    "A write on a remote server, until a local view or rule has been updated from it and committed": (("F16-servers", .5), ("F5-native", 1), ("F6", 1)),
    "A read that reaches 1 to 20 spaces on remote servers, through several hops, from parked or cold views": (("F16-servers", 1), ("F13-20", 1)),
    "The same when the remote spaces start parked on disk": (("F16-servers", 1), ("F9-parallel-20", 1)),
    "A commit that depends on remote state being current": (("F16-servers", 1), ("F5-native", 1), ("F6", 1)),
    "A 20-row window of a text search for three words over 100,000 rows of about 200 words each, of which up to 10,000 match, with no state kept for it": (("F18-100000-10-classes", 1),),
    "The same window of a maintained text search, after a commit that changes a searched field in a class the view reads": (("F22-100000-10-classes", 1), ("F18-100000-10-classes", 1)),
    "A 20-row window of a nearest search over 50,000 vectors of 768 dimensions, with the relation in memory": (("F19-100000-10-classes", 1),),
    "The same with the relation not loaded, through the vector index": (("F20-100000-10-classes", 1),),
    "One event that writes a searched field of about 200 words and the row's vector, through the durable commit": (("F5-native", 1), ("F21", 1)),

    # The plan omits the spec's mixed-kind table. These are the primitive
    # equivalents. Per-plan delivery and verification remain engine figures.
    "Cold open of a list of 1,000 messages of 10 plans, from navigation to an interactive first screen of 50 messages": (("F16-browser", 1), ("F9-single", 1), ("F1-sqlite", 1), ("F17", 1)),
    "The same when the 50 messages are of 50 plans and the client holds none of them": (("F16-browser", 1), ("F9-single", 1), ("F1-sqlite", 1), ("F17", 1)),
    "Read a 50-row window of a maintained board of 10,000 topics, each of a different plan, ordered by a field of the interface": (("F1-memory", 1),),
    "Wake that board from parked on disk, and return its first window": (("F9-single", 1), ("F1-sqlite", 1)),
    "One event that changes a topic's title, through the durable commit, with the board's order updated": (("F5-native", 1), ("F6", 1)),
    "Adding a topic of a plan the space does not hold, where the process holds the verified plan by its hash, through the shape check and the durable commit": (("F14", .001), ("F5-native", 1), ("F6", 1)),
    "Shared edit of a topic of a plan the second viewer's client does not hold, from the author's gesture to the second viewer seeing the board's row change": (("F16-browser", 1), ("F5-native", 1), ("F6", 1), ("F15", 1)),
}

# Each name below must be independently observed for its operation.
STORE = {"pagesRead", "storeBytesRead", "syncs"}
CONTROL_COUNTS = {"rowsRead", "rowsWritten", "pagesRead", "syncs", "roundTrips", "coreEntries", "wireBytes"}
MIXED_COUNTS = {"plansEvaluated", "plansLoaded", "plansSent"}
SEARCH_ALTERNATIVES = {
    "A 20-row window of a text search": ("F18",),
    "The same window of a maintained text search": ("F22", "F18"),
    "A 20-row window of a nearest search": ("F19",),
    "The same with the relation not loaded": ("F23",),
}
SEARCH_FLOORS = {
    f"F{number}-{size}-{classes}-classes"
    for number in (18, 19, 20, 22, 23)
    for size, classes in ((10_000, 10), (100_000, 10), (100_000, 1000))
}
COMPANIONS = {"F10", "F15c-summed"} | SEARCH_FLOORS
REQUIRED = COMPANIONS | {floor for terms in TARGETS.values() for floor, _ in terms}


def targets(spec=SPEC):
    """Read target labels and budgets directly from the authoritative tables."""
    section = None
    found = {}
    for line in spec.read_text(encoding="utf-8").splitlines():
        if line.startswith("## "):
            section = line[3:]
        if section not in SECTIONS or not line.startswith("| "):
            continue
        fields = [field.strip() for field in line.split("|")[1:-1]]
        label = fields[0]
        if label in ("Scenario", "Operation", "---"):
            continue
        if label in found:
            raise ValueError(f"Duplicate target in specification: {label}")
        offset = 2 if section == "End-to-end targets" else 1
        found[label] = (section, fields[offset], fields[offset + 1])
    if found.keys() != TARGETS.keys():
        raise ValueError(
            f"Floor mappings missing for {sorted(found.keys() - TARGETS.keys())}; "
            f"stale mappings: {sorted(TARGETS.keys() - found.keys())}"
        )
    return found


def required_floor_counts(key):
    """Identify the binding and operation counts a floor must account for."""
    operation = key.split("-")[0]
    if key in ("F1-sqlite", "F10") or operation == "F9":
        return STORE | {"rowsRead"}
    if key in ("F1-memory", "F2-200", "F2-1000") or operation == "F3":
        return {"rowsRead"}
    return {
        "F4": {"memoChecks"},
        "F5": {"wasmEntries"} if key.endswith("-wasm") else {"rowsRead", "rowsWritten", "memoChecks"},
        "F6": STORE | {"rowsWritten", "logRowsWritten"},
        "F7": STORE | {"rowsWritten", "logRowsWritten"},
        "F8": STORE | {"rowsWritten", "logRowsWritten"},
        "F11": {"rowsRead"},
        "F12": {"indexEntriesRead"},
        "F13": {"rowsRead", "memoChecks"},
        "F14": {"identifiersMinted"},
        "F15": {"domRows"},
        "F15c": {"domRows", "viewers"},
        "F16": {"roundTrips", "wireBytes"},
        "F17": {"domRows"},
        "F18": STORE | {"indexEntriesRead"},
        "F19": {"vectorsRead"},
        "F20": STORE | {"candidatesRead", "vectorsRead"},
        "F21": STORE | {"rowsWritten", "logRowsWritten", "indexEntriesWritten"},
        "F22": STORE | {"rowsRead", "rowsWritten", "indexEntriesWritten"},
        "F23": STORE | {"rowsRead", "vectorsRead"},
    }[operation]


def number(value):
    return type(value) in (float, int) and math.isfinite(value) and value >= 0


def counter(value):
    return type(value) is int and value >= 0


def description(value):
    return isinstance(value, str) and bool(value.strip())


def valid_count(value, unavailable):
    if counter(value):
        return True
    if not isinstance(value, dict):
        return False
    if unavailable and set(value) == {"unavailable"}:
        return description(value["unavailable"])
    return (
        set(value) == {"min", "max"}
        and counter(value["min"]) and counter(value["max"])
        and value["min"] <= value["max"]
    )


def validate_record(key, record, required_counts, *, unavailable=False):
    """Validate statistics and observed counts before any table is printed."""
    samples = record.get("samples")
    if (
        not isinstance(samples, list) or len(samples) < 300
        or type(record.get("count")) is not int or record["count"] != len(samples)
        or not all(number(sample) for sample in samples)
    ):
        raise ValueError(f"{key}: expected at least 300 finite nonnegative samples")
    if record.get("naiveCheck") is not True:
        raise ValueError(f"{key}: missing successful result check")
    rank = sorted(samples)
    for field, expected in (
        ("medianMs", statistics.median(rank)),
        ("p95Ms", rank[(len(rank) * 95 + 99) // 100 - 1]),
    ):
        value = record.get(field)
        if not number(value) or not math.isclose(value, expected, rel_tol=1e-12):
            raise ValueError(f"{key}: {field} disagrees with the raw samples")
    for field in ("scope", "endpoint", "hardware"):
        if not description(record.get(field)):
            raise ValueError(f"{key}: missing {field}")
    counts = record.get("counts")
    if not isinstance(counts, dict):
        raise ValueError(f"{key}: missing counts")
    missing = required_counts - counts.keys()
    if missing:
        raise ValueError(f"{key}: missing counts {', '.join(sorted(missing))}")
    for name, value in counts.items():
        if not valid_count(value, unavailable):
            raise ValueError(f"{key}: invalid count {name}")
    expected_syncs = {"F6": 1, "F7": 1, "F8": 2, "F21": 1, "F22": 0}
    operation = key.split("-")[0]
    if operation in expected_syncs:
        expected_sync = expected_syncs[operation]
        if counts["syncs"] not in (expected_sync, {"min": expected_sync, "max": expected_sync}):
            raise ValueError(f"{key}: expected {expected_sync} sync calls per sample")


def read_records(source):
    """Accept a JSON object, a JSON array, or one record per JSON line."""
    try:
        decoded = json.loads(source)
    except json.JSONDecodeError:
        decoded = [json.loads(line) for line in source.splitlines() if line.strip()]
    return decoded if isinstance(decoded, list) else [decoded]


def index(records, field):
    indexed = {}
    for record in records:
        if not isinstance(record, dict) or not description(record.get(field)):
            raise ValueError(f"Each observation needs a {field} identifier")
        name = record[field]
        if name in indexed:
            raise ValueError(f"Duplicate measurement: {name}")
        indexed[name] = record
    return indexed


def control_for(label, category, controls):
    record = controls.get(label)
    if record is None:
        if category == "Search targets":
            return "No counterpart per TGT-16. Today's runtime has no server search."
        if category == "Mixed-kind targets":
            return "No counterpart per TGT-16. Today's runtime has no mixed-kind collection."
        raise ValueError(f"{label}: missing control or recorded absence")
    if record.get("noCounterpart") is True:
        if category == "End-to-end targets" or not all(
            description(record.get(key)) for key in ("reason", "source")
        ):
            raise ValueError(f"{label}: missing required control or sourced reason")
        return f"No counterpart. {record['reason']} ({record['source']})"
    if not all(description(record.get(key)) for key in ("mainRevision", "rawEvidence")):
        raise ValueError(f"{label}: control needs its main revision and raw evidence")
    validate_record(f"{label} control", record, CONTROL_COUNTS, unavailable=True)
    return record


def cell(value):
    return str(value).replace("\\", "\\\\").replace("|", "\\|").replace("\n", " ")


def counts_text(record):
    def render(value):
        if isinstance(value, int):
            return str(value)
        if "unavailable" in value:
            return f"unavailable ({value['unavailable']})"
        low, high = value["min"], value["max"]
        return str(low) if low == high else f"{low}–{high}"

    return ", ".join(f"{name}={render(value)}" for name, value in sorted(record["counts"].items()))


def times(record):
    return f"{record['medianMs']:.6g} / {record['p95Ms']:.6g} ms ({record['count']} samples)"


def budget_ms(text):
    if text == "One frame":
        return 1000 / 60
    value, unit = text.split()
    return float(value) * {"ms": 1, "s": 1000}[unit]


def validate_floors(floors, *, complete=True):
    if not floors:
        raise ValueError("No floor observations were supplied")
    unknown = floors.keys() - REQUIRED
    missing = REQUIRED - floors.keys()
    if unknown:
        raise ValueError(f"Unrecognized floors: {', '.join(sorted(unknown))}")
    if complete and missing:
        raise ValueError(f"Missing floors: {', '.join(sorted(missing))}")
    for key, record in floors.items():
        validate_record(key, record, required_floor_counts(key))


def table(headers, rows):
    lines = ["| " + " | ".join(headers) + " |", "| " + " | ".join(["---"] * len(headers)) + " |"]
    lines.extend("| " + " | ".join(map(cell, row)) + " |" for row in rows)
    return "\n".join(lines)


def floor_sum(terms, floors):
    return tuple(sum(floors[key][field] * multiple for key, multiple in terms)
                 for field in ("medianMs", "p95Ms"))


def equation(terms):
    return " + ".join(f"{factor:g} × {key}" if factor != 1 else key for key, factor in terms)


def floor_times(terms, floors):
    median, p95 = floor_sum(terms, floors)
    return f"{median:.6g} / {p95:.6g} ms"


def floor_rows(floors):
    for key, record in sorted(floors.items()):
        yield (key, times(record), counts_text(record), record["endpoint"], record["scope"], record["hardware"])


def report(floors, controls, figures, *, sqlite_vectors, check_targets):
    rows = []
    misses = []
    target_data = targets()
    for unused, kind in ((controls.keys() - target_data.keys(), "controls"), (figures.keys() - target_data.keys(), "figures")):
        if unused:
            raise ValueError(f"Unknown targets in {kind}: {sorted(unused)}")
    for label, (category, median, p95) in target_data.items():
        terms = TARGETS[label]
        prefix = next((p for p in SEARCH_ALTERNATIVES if label.startswith(p)), None)
        if sqlite_vectors == "ordinary" and prefix == "The same with the relation not loaded":
            terms = (("F23-100000-10-classes", 1),)
        floor_median, floor_p95 = floor_sum(terms, floors)
        control = control_for(label, category, controls)
        figure = figures.get(label)
        control_text = control if isinstance(control, str) else (
            f"{times(control)}. {control['endpoint']}. {control['scope']}. "
            f"{control['hardware']}. Main {control['mainRevision']}; evidence {control['rawEvidence']}."
        )
        control_counts = "" if isinstance(control, str) else counts_text(control)
        observed = "Pending engine measurement"
        verdict = ""
        if figure:
            required_counts = CONTROL_COUNTS.copy()
            if category == "Mixed-kind targets":
                required_counts |= MIXED_COUNTS
            if category == "Search targets" and prefix is not None:
                required_counts.add("indexEntriesRead" if prefix in tuple(SEARCH_ALTERNATIVES)[:2] else "vectorsRead")
            validate_record(f"{label} engine", figure, required_counts)
            if isinstance(control, dict) and control["endpoint"] != figure["endpoint"]:
                raise ValueError(f"{label}: control and engine endpoints differ")
            observed = f"{times(figure)}. {counts_text(figure)}. {figure['endpoint']}. {figure['scope']}. {figure['hardware']}."
            if figure["medianMs"] > budget_ms(median) or figure["p95Ms"] > budget_ms(p95):
                verdict = "Target miss"
            if figure["medianMs"] > 5 * floor_median or figure["p95Ms"] > 5 * floor_p95:
                verdict = f"{verdict}. Investigate >5× floor".strip(". ")
            if check_targets:
                if figure.get("referenceQualified") is not True:
                    raise ValueError(f"{label}: gate requires reference-hardware evidence")
                if verdict:
                    misses.append(label)
        elif check_targets:
            raise ValueError(f"{label}: missing engine figure for the gate")
        if prefix:
            components = SEARCH_ALTERNATIVES[prefix]
            if prefix == "The same with the relation not loaded":
                components = ("F20",) if sqlite_vectors == "vec0" else ("F23",)
            for size, classes in ((10_000, 10), (100_000, 1000)):
                alternate = tuple((f"{component}-{size}-{classes}-classes", 1) for component in components)
                component_times = f"{equation(alternate)} = {floor_times(alternate, floors)}"
                observed += f" Floor at {size:,} rows and {classes:,} classes: {component_times}."
        floor_counts = "; ".join(f"{key}: {counts_text(floors[key])}" for key, _ in terms)
        rows.append((label, f"{median} / {p95}", equation(terms), floor_times(terms, floors),
                     floor_counts, control_text, control_counts, observed, verdict))
    return rows, misses


def read_commands(paths, commands):
    for path in paths:
        yield from read_records(path.read_text(encoding="utf-8"))
    for command in commands:
        yield from read_records(subprocess.check_output(shlex.split(command), cwd=ROOT, text=True))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--floor", action="append", type=Path, default=[])
    parser.add_argument("--control", action="append", type=Path, default=[])
    parser.add_argument("--figures", action="append", type=Path, default=[])
    parser.add_argument("--run-floor", action="append", default=[])
    parser.add_argument("--run-control", action="append", default=[])
    parser.add_argument("--sqlite-vectors", choices=["vec0", "ordinary"], default="vec0")
    parser.add_argument("--floors-only", action="store_true", help="Check a floor smoke run outside the publication gate.")
    parser.add_argument("--check-targets", action="store_true")
    args = parser.parse_args(argv)
    if args.floors_only and (args.control or args.run_control or args.figures or args.check_targets):
        parser.error("--floors-only accepts floor evidence only")
    try:
        targets()
        floors = index(read_commands(args.floor, args.run_floor), "floor")
        validate_floors(floors, complete=not args.floors_only)
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
        dirty = subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT, text=True)
        rows, misses = [], []
        if not args.floors_only:
            controls = index(read_commands(args.control, args.run_control), "target")
            figures = index(read_commands(args.figures, []), "target")
            for observations in (floors, figures):
                for key, record in observations.items():
                    if record.get("revision") != revision:
                        raise ValueError(f"{key}: measurement revision differs from checkout {revision}")
            revisions = {record.get("mainRevision") for record in controls.values()
                         if record.get("noCounterpart") is not True and description(record.get("mainRevision"))}
            if len(revisions) > 1:
                raise ValueError("Control evidence spans multiple main revisions")
            rows, misses = report(floors, controls, figures, sqlite_vectors=args.sqlite_vectors,
                                   check_targets=args.check_targets)
    except (OSError, OverflowError, ValueError, subprocess.CalledProcessError) as error:
        print(f"T-TGT-1: {error}", file=sys.stderr)
        return 1

    print(f"# {'Floor smoke check' if args.floors_only else 'Compiled row runtime results'}\n")
    print(f"Checkout `{revision}`{' with working tree changes' if dirty else ''}.\n")
    if rows:
        print(table(["Target", "Median / p95 budget", "Floor equation", "Floor median / p95",
                     "Floor counts", "Current-runtime control", "Control counts", "Engine figure",
                     "Status"], rows))
        print("\nSums of component percentiles describe the floor model.\n")
    print(table(["Floor", "Median / p95", "External counts per sample", "Timed endpoint",
                 "Scope", "Hardware"], floor_rows(floors)))
    if misses:
        print(f"Target gate failed for {len(misses)} rows.", file=sys.stderr)
    return bool(misses)


if __name__ == "__main__":
    sys.exit(main())
