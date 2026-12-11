"""Join portable floor observations to each target and reject incomplete evidence."""

import argparse
import json
import math
import pathlib


ROOT = pathlib.Path(__file__).resolve().parents[3]
SPEC = ROOT / "docs/specs/compiled-row-runtime/01-targets-and-measurement.md"
# Keys are the exact spec table labels. Each term is a floor and its multiplier.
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
    "A 20-row window of a text search for three words over 100,000 rows of about 200 words each, of which up to 10,000 match, with no state kept for it": (("F18-10-classes", 1),),
    "The same window of a maintained text search, after a commit that changes a searched field in a class the view reads": (("F22-10-classes", 1), ("F18-10-classes", 1)),
    "A 20-row window of a nearest search over 50,000 vectors of 768 dimensions, with the relation in memory": (("F19-10-classes", 1),),
    "The same with the relation not loaded, through the vector index": (("F23-10-classes", 1),),
    "One event that writes a searched field of about 200 words and the row's vector, through the durable commit": (("F5-native", 1), ("F21", 1)),
}

# M0.7 also requires these measurements outside its per-target equations.
COMPANION_FLOORS = {
    "F10": "Load 10,000 rows into columns",
    "F15c-summed": "Total browser work in the three-viewer convergence sample",
    "F18-1000-classes": "Text search across 1,000 readable classes",
    "F19-1000-classes": "In-memory nearest search across 1,000 readable classes",
    "F20-10-classes": "sqlite-vec alternative across 10 readable classes",
    "F20-1000-classes": "sqlite-vec alternative across 1,000 readable classes",
    "F23-1000-classes": "Ordinary-table nearest search across 1,000 readable classes",
}


def targets():
    """Use the spec's target budgets so changing a table cannot silently drop a target."""
    section = None
    for line in SPEC.read_text().splitlines():
        if line.startswith("## "):
            section = line
            if line == "## What the end-to-end budgets leave":
                return
        if not line.startswith("| ") or section is None:
            continue
        fields = [field.strip() for field in line.split("|")[1:-1]]
        if fields[0] in ("Scenario", "Operation", "---"):
            continue
        if section == "## End-to-end targets":
            yield fields[0], fields[2], fields[3], "end-to-end"
        elif section in ("## Server targets", "## Search targets"):
            yield fields[0], fields[1], fields[2], "search" if section == "## Search targets" else "server"


def read_floors(directory):
    observed = {}
    for source in sorted(directory.glob("*-floors-local.jsonl")):
        for line in source.read_text().splitlines():
            record = json.loads(line)
            key, samples = record["floor"], record["samples"]
            if key in observed:
                raise ValueError(f"Multiple figures for {key}")
            if len(samples) < 300 or len(samples) != record["count"] or any(
                type(value) not in (int, float) or not math.isfinite(value) or value < 0
                for value in samples
            ):
                raise ValueError(f"Invalid samples for {key}")
            ranked = sorted(samples)
            if record["p95Ms"] != ranked[math.ceil(len(ranked) * .95) - 1]:
                raise ValueError(f"{key} does not match its raw p95Ms")
            # Compute the midpoint median directly from the samples, including
            # earlier artifacts that retained the lower of the two values.
            record["medianMs"] = (ranked[(len(ranked) - 1) // 2] + ranked[len(ranked) // 2]) / 2
            observed[key] = record
    return observed


def read_control(directory, target, category):
    manifest = directory / "control-evidence.json"
    controls = json.loads(manifest.read_text()) if manifest.exists() else {}
    entry = controls.get(target)
    if entry is None:
        return ("No current server search counterpart", True) if category == "search" else ("Control evidence pending", False)
    if entry.get("noCounterpart"):
        if category == "end-to-end" or not entry.get("reason"):
            raise ValueError(f"No-counterpart ruling required for {target}")
        return (f"No counterpart ({entry['reason']})", True)
    required_counts = {"rowsRead", "pagesRead", "syncs", "roundTrips", "coreEntries", "wireBytes"}
    counts = entry.get("counts", {})
    unknown = set(counts) - required_counts
    if unknown:
        raise ValueError(f"Unknown counters for {target}: {sorted(unknown)}")
    unaccounted = required_counts - set(counts)
    if unaccounted:
        raise ValueError(f"Missing counts for {target}: {sorted(unaccounted)}")
    for key, count in counts.items():
        if not ((type(count) is int and count >= 0) or
                (isinstance(count, dict) and count.get("unavailable"))):
            raise ValueError(f"Missing count or unavailability reason for {target}, {key}")
    if not entry.get("qualifies") or entry.get("validatedSamples", 0) < 300:
        return ("Diagnostic or insufficient samples", False)
    if not all(entry.get(field) for field in ("mainRevision", "scope", "endpoint", "machine", "rawEvidence")):
        raise ValueError(f"Missing provenance for {target}")
    return (f"Qualified control ({entry['validatedSamples']} samples)", True)


def report(directory):
    available = read_floors(directory)
    spec_rows = list(targets())
    if {label for label, *_ in spec_rows} != set(TARGETS):
        missing = {label for label, *_ in spec_rows} - set(TARGETS)
        extra = set(TARGETS) - {label for label, *_ in spec_rows}
        raise ValueError(f"Floor table mismatch. Missing: {sorted(missing)}. Extra: {sorted(extra)}")
    complete = True
    print("| Target | Median / p95 budget | Floor components | Sum of local medians / p95s (ms) | Control |")
    print("| --- | --- | --- | --- | --- |")
    for label, median, p95, category in spec_rows:
        terms = TARGETS[label]
        equation = " + ".join(f"{multiple:g} × {floor}" if multiple != 1 else floor for floor, multiple in terms)
        missing = [key for key, _ in terms if key not in available]
        if missing:
            local = "Missing " + ", ".join(missing)
        else:
            total = lambda field: sum(available[key][field] * multiple for key, multiple in terms)
            local = f"{total('medianMs'):.5g} / {total('p95Ms'):.5g} (diagnostic)"
        control, control_complete = read_control(directory, label, category)
        complete &= control_complete and not missing and all(
            available[key].get("referenceQualified") is True for key, _ in terms
        )
        print(f"| {label} | {median} / {p95} | {equation} | {local} | {control} |")
    print()
    print("The sum of component p95 values describes the floor model. It is not an observed end-to-end percentile.")
    print()
    print("| Other required measurement | Floor | Samples | Median / p95 (ms) | Reference qualification |")
    print("| --- | --- | ---: | --- | --- |")
    for key, description in COMPANION_FLOORS.items():
        record = available.get(key)
        if record is None:
            print(f"| {description} | {key} | 0 | Missing | Pending |")
            complete = False
            continue
        qualified = record.get("referenceQualified") is True
        complete &= qualified
        times = f"{record['medianMs']:.5g} / {record['p95Ms']:.5g}"
        print(f"| {description} | {key} | {record['count']} | {times} | {'Qualified' if qualified else 'Local only'} |")
    return complete


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=pathlib.Path)
    parser.add_argument("--diagnostic", action="store_true")
    args = parser.parse_args()
    complete = report(args.directory)
    if not complete:
        print("This evidence is incomplete for the M0 gate.")
    return 0 if complete or args.diagnostic else 1


if __name__ == "__main__":
    raise SystemExit(main())
