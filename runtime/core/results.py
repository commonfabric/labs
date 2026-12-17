"""Join recorded floor, control, and engine evidence against the M0 target tables."""

import argparse
import json
import math
from pathlib import Path
import re
import shlex
import statistics
import subprocess
import sys
from typing import NamedTuple


ROOT = Path(__file__).resolve().parents[2]
SPEC = ROOT / "docs/specs/compiled-row-runtime/01-targets-and-measurement.md"
SECTIONS = {
    "End-to-end targets", "Server targets", "Search targets", "Mixed-kind targets",
    "Shared-text targets",
}
LARGE_STORE_SECTION = "Large-store targets"
LARGE_STORE_FLOORS = {f"F{n}" for n in range(30, 38)}
LARGE_STORE_MAPPINGS = {
    "Read a 50-row window of a collection in a stored order, at each size of the large store",
    "Read a 50-row window of the rows that hold one value of a field",
    "One event that creates a row, or that changes a row it finds by the value of a field, in the large store",
    "Wake the large store from parked on disk, and return its first window",
    "A 50-row window of a text search for three words, at each size of the large store",
    "Read the newest row for each value of a field, as a 50-row window",
    "A new row, until the frame that holds it is handed to a subscriber's socket",
    "A bulk write of rows with their text",
    "The memory the server holds for the large store, and the size of its files",
    "What one event of a bulk write carries, one text value, and a bound that a request reaches",
}

PLAN = ROOT / "docs/plans/compiled-row-runtime/m0-controls-and-floors.md"
STORE = {"pagesRead", "storeBytesRead", "syncs"}
FLOOR_COUNTS = {
    "F7": {"rowsWritten": 100, "logRowsWritten": 1},
    "F7-51": {"rowsWritten": 51, "logRowsWritten": 1},
    "F9-single": {"rowsRead": 1},
    "F9-parallel-3": {"rowsRead": 3},
    "F9-parallel-20": {"rowsRead": 20},
    "F9-parallel": {"rowsRead": 100},
    "F38": {"signaturesVerified": 1},
    "F39": {"tagsChecked": 1, "rowsWritten": 1},
    "F40": {"headsSwapped": 1, "derivedSlots": 3},
    "F40-swap": {"headsSwapped": 1},
    "F41": {"digests": 2},
    "F43": {"revertQueues": 4},
}
CONTROL_COUNTS = {"rowsRead", "rowsWritten", "pagesRead", "syncs", "roundTrips", "coreEntries", "wireBytes"}
DURABLE_COUNTS = {"logRowsWritten", "eventRowsWritten", "indexEntriesWritten", "changeIndexEntriesWritten"}
MIXED_COUNTS = {"plansEvaluated", "plansLoaded", "plansSent"}
TRACE_COUNTS = ("events_checked", "authorization_decisions", "syncs", "full_syncs")
CASE_FIELDS = ("workload", "operation", "size", "plans")
NO_COUNTERPART = {
    "Search targets": "Today's runtime has no server search (TGT-16).",
    "Mixed-kind targets": "Today's runtime has no mixed-kind collection (TGT-16).",
}
STORED_VECTOR_TARGET = "The same with the relation not loaded, through the vector index"
# M0.7 abbreviates some Module 01 labels. Match both texts exactly so
# reordering either table cannot move an equation to another operation.
INTERACTION_LABELS = {
    "One discrete signed event (non-reviewed)":
        "One discrete signed event (non-reviewed): ML-DSA-65 verification, handler, CFC check, and "
        "one incremental derivation step",
    "The same non-reviewed signed event, through the durable commit":
        "The same non-reviewed signed event (whose batch makes no SERVER-48 restore-journal change),"
        " through the durable commit",
    "One reviewed gesture (`TrustedActionWrite`), through the space and directory commits":
        "One reviewed gesture (`TrustedActionWrite`): ML-DSA-65 verification, labeled render-slice "
        "and disclosure recomputation, handler, CFC check, monotone-plane claim consumption, and "
        "both the space commit and the directory restore-journal sync (SERVER-48)",
    "One high-frequency micro-frame":
        "One high-frequency micro-frame: keyed-hash check, handler, CFC check, speculative "
        "`live_root` update, and provisional delta queued",
    "A batch seal of 32 micro-frames":
        "A batch seal of 32 micro-frames: one ML-DSA-65 verification, coalesced row write, and one "
        "durable commit",
    "Revert of an unsealed micro-frame chain":
        "Revert of an unsealed micro-frame chain at its seal deadline, with revert deltas queued",
    "Hot one-hop derived view propagation in memory":
        "Hot one-hop derived view propagation in memory, from a producer space's published head to a"
        " consumer space's maintained view head and subscriber delta queued",
    "Hot three-hop diamond propagation ($C \\to \\{B_1, B_2\\} \\to A$)":
        "Hot three-hop diamond propagation ($C \\to \\{B_1, B_2\\} \\to A$) at 10,000 rows per space, "
        "evaluating $A$ once while 10,000 parked consumers stay asleep",
    "Hot fan-out from one producer commit to 100 open consumer spaces":
        "Hot fan-out from one producer commit to 100 open consumer spaces in parallel, while 10,000 "
        "parked consumers stay asleep",
    "Hot cross-space membership revocation propagation in memory":
        "Hot cross-space membership revocation propagation in memory, from a 10,000-member space's "
        "published revocation head across two derived hops to subscriber removal deltas queued",
    "Cold three-hop chain wake and incremental catch-up":
        "Cold three-hop chain wake and incremental catch-up ($C \\to B \\to A$ parked on solid-state "
        "storage, 50 relevant changes across 50 distinct keys among 10,000 commits in $C$ updating "
        "50 projected rows in $B$ and 50 projected rows in $A$, persisting those rows and updated "
        "watermarks on $B$ and $A$ under sustained demand)",
    "Cold three-hop chain read once":
        "Cold three-hop chain read once (`subscribe` with `once`, catching up $C \\to B \\to A$ "
        "transiently in read-only mode across those 50 distinct-key changes among 10,000 commits in "
        "$C$ with zero durable catch-up writes across all three spaces, apart from a `skip` read "
        "that owes a VIEW-10 audit record)",
}
BURST_TARGETS = {
    "High-frequency burst edit, pending reflection",
    "High-frequency burst edit, pending reflection on loopback",
}
POST_LEDGER_TARGETS = set(INTERACTION_LABELS.values()) | BURST_TARGETS | {
    "Reviewed action, durable confirmation", "Reviewed action, second viewer",
    "Unsealed burst edit, revert on a second viewer",
    "Read a mounted wish or foreign instance export whose published revision has not changed",
}
BOUNDS = "Protocol, memory, and wake bounds"
MEMORY = "Server memory per additional active viewer class on an open 10,000-row board"
WIRE_AND_WAKES = (
    "Wire overhead of opening and continuation micro-frames, wire bytes of a key-indexed "
    "ML-DSA-65 signature, and zero foreground wakes of parked derived-export spaces"
)
PLAN_LABELS = {
    **INTERACTION_LABELS,
    "One event":
        "One event: its handler, its CFC check, and one incremental derivation step",
    "One event through the durable commit":
        "The same, through the durable commit",
    "A burst of 100 concurrent events":
        "A burst of 100 concurrent events aimed at one pattern, until all are durably settled, "
        "with no commit rolled back for a conflict",
    "A two-hop join or walk over 2,000 rows":
        "A two-hop join or walk over 2,000 rows, with no state kept for it",
    "The CFC check of 800 reads and 200 writes":
        "The CFC check of a commit with 800 reads and 200 writes",
    "A 50-row window of a maintained view":
        "Read a 50-row window of a maintained view",
    "A board summary of about 200 rows":
        "Read a board summary of about 200 rows from a maintained view",
    "A parked view that has not changed":
        "Read a parked view that has not changed",
    "A parked view brought up to date with 50 changes":
        "Bring a parked view up to date with 50 changes that concern it, among 10,000 commits "
        "that do not",
    "A cold view read once over 1,000 rows":
        "Read a cold view once over 1,000 rows already in memory, writing nothing durable and "
        "retaining no heap after returning. A `skip` read that owes an audit record is a "
        "durable event and has that target (VIEW-10).",
    "Waking a space parked on disk":
        "Wake a space parked on disk, and return a read or fire a rule",
    "A join across two spaces":
        "A join across two spaces, or following a statement into another space",
    "A rule fired across spaces, through both commits":
        "A rule in one space fired by a commit in another, through both durable commits",
    "A summary from 100 spaces in parallel":
        "Read a summary and its labels from 100 spaces in parallel",
    "The same with all 100 spaces parked":
        "The same when all 100 spaces start parked on local solid-state storage",
    "A read from a mirror under a current lease":
        "Read from a mirror of a remote projection, held under a current lease",
    "A write on a remote server, until a local view is updated and committed":
        "A write on a remote server, until a local view or rule has been updated from it and "
        "committed",
    "A read that reaches 1 to 20 remote spaces":
        "A read that reaches 1 to 20 spaces on remote servers, through several hops, from "
        "parked or cold views",
    "The same with the remote spaces parked":
        "The same when the remote spaces start parked on disk",
    "A text search window over 100,000 rows, with no state kept for it":
        "A 20-row window of a text search for three words over 100,000 rows of about 200 words "
        "each, of which up to 10,000 match, with no state kept for it",
    "The same window of a maintained text search, after a commit that changes a searched field":
        "The same window of a maintained text search, after a commit that changes a searched "
        "field in a class the view reads",
    "A nearest window over 50,000 vectors in memory":
        "A 20-row window of a nearest search over 50,000 vectors of 768 dimensions, with the "
        "relation in memory",
    "The same through the vector index": STORED_VECTOR_TARGET,
    "One event that writes a searched field and its vector":
        "One event that writes a searched field of about 200 words and the row's vector, "
        "through the durable commit",
    "Cold open of a list of 1,000 messages of 10 plans":
        "Cold open of a list of 1,000 messages of 10 plans, from navigation to an interactive "
        "first screen of 50 messages",
    "Read a 50-row window of a maintained board of 10,000 topics, each of a different plan":
        "Read a 50-row window of a maintained board of 10,000 topics, each of a different plan, "
        "ordered by a field of the interface",
    "Adding a topic of a plan the space does not hold":
        "Adding a topic of a plan the space does not hold, where the process holds the verified "
        "plan by its hash, through the shape check and the durable commit",
    "Shared edit of a topic of a plan the second viewer's client does not hold":
        "Shared edit of a topic of a plan the second viewer's client does not hold, from the "
        "author's gesture to the second viewer seeing the board's row change",
}
SAME_FRAME = "In the same frame, with no round trip"
FLOOR_NAMES = {
    **{key: key for key in (
        "F4", "F6", "F7", "F8", "F10", "F11", "F12", "F13", "F14",
        "F15", "F15c", "F17", "F21", "F25", "F26", "F28", "F29",
        "F38", "F39", "F40", "F41", "F43",
    )},
    "F1 in SQLite": "F1-sqlite",
    "F1 in memory": "F1-memory",
    "F2 over 200 rows": "F2-200",
    "F2 over 1,000 rows": "F2-1000",
    "F3 within one set of arrays": "F3-single",
    "F3 across two sets of arrays": "F3-cross",
    "F5": "F5-native",
    "F5 in the WebAssembly build": "F5-wasm",
    "F9": "F9-single",
    "F9 for 3 files in parallel": "F9-parallel-3",
    "F40's single-head atomic `Arc` swap": "F40-swap",
    "F7 taken at 51 rows": "F7-51",
    "F9 for one file": "F9-single",
    "F9 for 100 files": "F9-parallel",
    "F9 for 20 files": "F9-parallel-20",
    "F13 over 20": "F13-20",
    "F16": "F16-browser",
    "F16 between servers": "F16-servers",
    "F24 taken with 10 plans": "F24-10",
    "F24": "F24-50",
    "F27, for a local change": "F27-local",
    "F27": "F27-remote",
    **{key: f"{key}-100000-10-classes" for key in ("F18", "F19", "F20", "F22", "F23")},
}
Equation = tuple[tuple[str, float], ...]


class Target(NamedTuple):
    category: str
    median: str
    p95: str
    floor: Equation
    ordinary_floor: Equation | None
    absence_reason: str | None
    note_floor: Equation | None = None


def plan_rows(markdown, header):
    """Read a uniquely labeled two-column table from the M0 plan."""
    lines = [line.strip() for line in markdown.splitlines()]
    if lines.count(header) != 1:
        raise ValueError(f"Expected exactly one plan table with header {header}")
    start = lines.index(header) + 1
    if lines[start:start + 1] != ["| --- | --- |"]:
        raise ValueError(f"Missing separator for plan table {header}")
    rows = {}
    for line in lines[start + 1:]:
        if not line.startswith("|"):
            break
        match = re.fullmatch(r"\| ([^|]+) \| ([^|]+) \|", line)
        if not match:
            raise ValueError(f"Invalid plan row: {line}")
        label, value = match.groups()
        if label in rows:
            raise ValueError(f"Duplicate plan row: {label}")
        rows[label] = value
    return rows


def parse_equations(text, label):
    """Read one sum or a pair of explicitly selected backend equations."""
    # M0.7 follows some sums with an explanation of the final term.
    # Only strip recognized notes so a second equation cannot disappear.
    text, separator, note = text.partition(". ")
    if separator and note not in {
        "F15c is F15 taken in three browsers at once: one fan-out, timed to the last "
        "browser's completion, for each sample. The three browsers draw at the same time, "
        "so their work is not summed. The summed work is reported beside it.",
        "The plans come in the same response, so no round trip is added.",
        "F6 is the event's row, the log record, and the sync.",
        "The comment writes one row and two anchors and changes no text.",
        "Nothing is stored, so no commit is in the floor.",
    }:
        raise ValueError(f"{label}: unknown floor note {note}")
    if text == "F20, or F23 where the vectors are an ordinary table (M4.10)":
        text = "F20 or F23"
    text = text.replace(
        r"(F7 taken at 51 rows, for 50 distinct changed projected rows plus 1 watermark row on both $B$ and $A$)",
        "F7 taken at 51 rows",
    )
    equations = []
    for expression in text.split(" or "):
        terms = []
        for term in expression.split(" + "):
            if term in ("Half of F16", "Half of F16 between servers"):
                term = "0.5 × " + term.removeprefix("Half of ")
            match = re.fullmatch(r"(?:(\d+(?:\.\d+)?) × )?(F.+)", term)
            if not match:
                raise ValueError(f"{label}: invalid floor term {term}")
            factor, name = match.groups()
            floor = FLOOR_NAMES.get(name, name)
            multiple = float(factor) if factor is not None else 1.0
            if floor not in FLOOR_NAMES.values() or not 0 < multiple < math.inf:
                raise ValueError(f"{label}: invalid floor term {term}")
            terms.append((floor, multiple))
        equations.append(tuple(terms))
    expected = 2 if label == STORED_VECTOR_TARGET else 1
    if len(equations) != expected:
        raise ValueError(f"{label}: expected {expected} floor equation(s)")
    return equations[0], equations[1] if expected == 2 else None


def live_targets(spec=SPEC, plan=PLAN):
    """Join the target budgets and the floor and control decisions from the live plan."""
    markdown = plan.read_text(encoding="utf-8")
    mappings = {}
    large_store_mappings = {}
    for short, expression in plan_rows(markdown, "| Target | Its floor |").items():
        label = PLAN_LABELS.get(short, short)
        if label in LARGE_STORE_MAPPINGS:
            large_store_mappings[label] = expression
            continue
        if label in mappings:
            raise ValueError(f"Duplicate floor mapping: {label}")
        mappings[label] = expression
    # M0.3 requires a control unless a server operation is explicitly listed.
    header = "| Server target without a counterpart | Reason |"
    absences = plan_rows(markdown, header) if header in markdown else {}
    memory = mappings.pop(MEMORY, None)
    wire = mappings.pop(WIRE_AND_WAKES, None)
    if (memory != "F42, asserted against the 64 KiB bound by T-TGT-15"
            or wire != "None. Each is a bound on a wire size or a count, TGT-18 gives such a target no floor, and T-TGT-15 asserts each."):
        raise ValueError("Missing F42 or T-TGT-15 bound mapping")
    source = spec.read_text(encoding="utf-8")
    bounds = plan_rows(source.partition("## " + BOUNDS)[2], "| What is bounded | Bound |")
    section = None
    found = {}
    large_store_rows = 0
    for line in source.splitlines():
        if line.startswith("## "):
            section = line[3:]
            if (
                section.endswith(" targets")
                and section not in SECTIONS
                and section != LARGE_STORE_SECTION
            ):
                raise ValueError(f"Unknown target section: {section}")
        if section == LARGE_STORE_SECTION:
            if line.strip().startswith("|"):
                large_store_rows += 1
            continue
        if section not in SECTIONS or not line.strip().startswith("|"):
            continue
        fields = [field.strip() for field in line.strip().split("|")[1:-1]]
        if not line.rstrip().endswith("|") or len(fields) not in (3, 4) or not all(fields):
            raise ValueError(f"Invalid target row: {line}")
        label = fields[0]
        if all(field == "---" for field in fields) or (
            label in ("Scenario", "Operation") and "Median" in fields and "p95" in fields
        ):
            continue
        if label in found:
            raise ValueError(f"Duplicate target in specification: {label}")
        offset = 2 if section == "End-to-end targets" else 1
        if len(fields) <= offset + 1:
            raise ValueError(f"Invalid target row: {line}")
        median, p95 = fields[offset:offset + 2]
        budget_ms(median)
        budget_ms(median if p95 == "The same" else p95)
        found[label] = (section, median, p95)
    if found.keys() != mappings.keys():
        raise ValueError(
            f"Floor mappings missing for {sorted(found.keys() - mappings.keys())}; "
            f"stale mappings: {sorted(mappings.keys() - found.keys())}"
        )
    missing = SECTIONS - {category for category, _, _ in found.values()}
    if missing:
        raise ValueError(f"Missing target sections: {sorted(missing)}")
    for label, reason in absences.items():
        if label not in found or found[label][0] != "Server targets" or not reason.strip():
            raise ValueError(f"Invalid server counterpart decision: {label}")
    joined = {}
    for label, (category, median, p95) in found.items():
        text = mappings[label]
        note_floor = None
        if label in BURST_TARGETS:
            suffix = "F15 (or F27 in place of F15 on the shared-note workload)"
            if not text.endswith(suffix):
                raise ValueError(f"{label}: missing shared-note floor")
            prefix = text.removesuffix(suffix)
            text = prefix + "F15"
            note_floor = parse_equations(prefix + "F27", label)[0]
        reason = absences.get(label, NO_COUNTERPART.get(category))
        if label == "Unsealed burst edit, revert on a second viewer":
            reason = "Today's runtime has no unsealed burst deadline revert."
        joined[label] = Target(category, median, p95, *parse_equations(text, label), reason, note_floor)
    prefixes = ("Wire overhead of one high-frequency", "Wire bytes of one key-indexed",
                "Server memory per additional active viewer class", "Parked non-rule-backed")
    if len(bounds) != len(prefixes) or any(
        sum(label.startswith(prefix) for label in bounds) != 1 for prefix in prefixes
    ):
        raise ValueError("Unmapped protocol, memory or wake bound")
    for label, bound in bounds.items():
        terms = (("F42", 1.0),) if label.startswith("Server memory") else ()
        joined[label] = Target(BOUNDS, bound, "", terms, None, "T-TGT-15")
    definitions = plan_rows(markdown, "| Floor | The operation, written by hand |")
    # F15c is the concurrent variant of F15 defined in the convergence row.
    used = {key.split("-")[0] for key in required_floors(joined)} - {"F15c"}
    if large_store_rows > 0:
        if set(large_store_mappings) != LARGE_STORE_MAPPINGS:
            raise ValueError(
                f"Large-store floor mappings mismatch: missing "
                f"{sorted(LARGE_STORE_MAPPINGS - set(large_store_mappings))}"
            )
        used |= LARGE_STORE_FLOORS
    if definitions.keys() != used:
        raise ValueError(
            f"Missing floor definitions: {sorted(used - definitions.keys())}; "
            f"unused floors: {sorted(definitions.keys() - used)}"
        )
    return joined


def targets(spec=SPEC, plan=PLAN):
    """Return the Gate A ledger used by workloads/document_control/record.py.

    Validate the entire live join first. The archived measurement at 8009410b2a
    covers four sections and uses the M0 equations from that measurement.
    """
    current = live_targets(spec, plan)
    ledger = {label: target for label, target in current.items()
              if target.category not in ("Shared-text targets", BOUNDS) and label not in POST_LEDGER_TARGETS}
    archived = {
        PLAN_LABELS["Cold open of a list of 1,000 messages of 10 plans"]:
            "F16 + F9 + F1 in SQLite + F17",
        "The same when the 50 messages are of 50 plans and the client holds none of them":
            "F16 + F9 + F1 in SQLite + F17",
        PLAN_LABELS["Adding a topic of a plan the space does not hold"]:
            "0.001 × F14 + F5 + F6",
    }
    for label, text in archived.items():
        if label not in ledger:
            raise ValueError(f"Missing Gate A target: {label}")
        ledger[label] = ledger[label]._replace(floor=parse_equations(text, label)[0])
    return ledger


def search_variants(target):
    """Yield the comparable row and class sizes for each search backend."""
    if target.category != "Search targets":
        return
    backends = [(target.floor, "sqlite-vec" if target.ordinary_floor else "")]
    if target.ordinary_floor:
        backends.append((target.ordinary_floor, "ordinary table"))
    for terms, backend in backends:
        if not all(key.endswith("-100000-10-classes") for key, _ in terms):
            continue
        for size, classes in ((10_000, 10), (100_000, 10), (100_000, 1000)):
            yield size, classes, backend, tuple(
                (key.removesuffix("-100000-10-classes") + f"-{size}-{classes}-classes", factor)
                for key, factor in terms
            )


def required_floors(target_data):
    """Collect every floor used in a target equation or companion report."""
    required = {"F10", "F15c-summed"}
    for target in target_data.values():
        for terms in (target.floor, target.ordinary_floor or (), target.note_floor or ()):
            required.update(key for key, _ in terms)
        for _, _, _, terms in search_variants(target):
            required.update(key for key, _ in terms)
    return required


def required_target_counts(target):
    """Require counters for the work each target performs."""
    counts = CONTROL_COUNTS.copy()
    operations = {key.split("-")[0] for key, _ in target.floor}
    if operations & {"F6", "F7", "F8", "F21"}:
        counts |= DURABLE_COUNTS
    if "F7" in operations:
        counts.add("transactions")
    if operations & {"F12", "F18"}:
        counts.add("indexEntriesRead")
    if "F22" in operations:
        counts.add("indexEntriesWritten")
    if operations & {"F19", "F20"}:
        counts.add("vectorsRead")
    if "F26" in operations:
        counts.add("storeBytesWritten")
    if target.category == "Mixed-kind targets":
        counts |= MIXED_COUNTS
    return counts


def required_floor_counts(key):
    """Identify the binding and operation counts a floor must account for."""
    operation = key.split("-")[0]
    if key in FLOOR_COUNTS:
        return STORE | FLOOR_COUNTS[key].keys()
    if key in ("F1-sqlite", "F10"):
        return STORE | {"rowsRead"}
    if key in ("F1-memory", "F2-200", "F2-1000") or operation == "F3":
        return {"rowsRead"}
    return {
        "F4": {"memoChecks"},
        "F5": {"wasmEntries"} if key.endswith("-wasm") else {"rowsRead", "rowsWritten", "memoChecks"},
        "F6": STORE | {"rowsWritten", "logRowsWritten"},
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
        "F24": {"plansLoaded", "plansSent", "wireBytes"},
        "F25": {"fieldsCompared"},
        "F26": STORE | {"rowsWritten", "storeBytesWritten"},
        "F27": {"frames"},
        "F28": {"wireBytes", "frames"},
        "F29": STORE | {"rowsWritten"},
        "F42": {"viewerClasses", "sharedRows", "windowRows", "bindings"},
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


def validate_details(key, record, required_counts, unavailable=False):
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


def validate_memory(key, record):
    validate_details(key, record, required_floor_counts("F42"))
    if (record.get("naiveCheck") is not True or not counter(record.get("count")) or record["count"] != 1
            or {"samples", "medianMs", "p95Ms"} & record.keys()
            or not all(counter(record.get(name)) for name in ("arenaBytes", "residentBytes"))
            or record["arenaBytes"] == 0):
        raise ValueError(f"{key}: expected a single checked arena and resident memory figure")
    for name, count in {"viewerClasses": 16, "windowRows": 50, "sharedRows": 10000, "bindings": 2}.items():
        if record["counts"][name] != count:
            raise ValueError(f"{key}: expected {count} for {name}")


def memory_text(record):
    classes = record["counts"]["viewerClasses"]
    return ", ".join(
        f"{name} {record[name + 'Bytes'] / classes:g} B/class ({record[name + 'Bytes']} B total)"
        for name in ("arena", "resident")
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
    validate_details(key, record, required_counts, unavailable)
    counts = record["counts"]
    expected_syncs = {"F6": 1, "F7": 1, "F8": 2, "F21": 1, "F22": 0, "F26": 0, "F29": 0}
    operation = key.split("-")[0]
    if operation in ("F38", "F39", "F40", "F41", "F43"):
        for name in STORE:
            if counts[name] not in (0, {"min": 0, "max": 0}):
                raise ValueError(f"{key}: unexpected storage access for {name}")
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


def control_for(label, target, controls):
    record = controls.get(label)
    reason = target.absence_reason
    if record is None:
        if reason:
            source = "TGT-16" if target.category in NO_COUNTERPART else "M0.3, TGT-16"
            if target.category == "End-to-end targets":
                source = "TGT-15"
            return f"No counterpart. {reason} ({source})"
        raise ValueError(f"{label}: missing required control")
    if "noCounterpart" in record:
        if record["noCounterpart"] is not True:
            raise ValueError(f"{label}: noCounterpart must be true when supplied")
        if not reason:
            raise ValueError(f"{label}: missing required control, no counterpart waiver permitted")
        if not all(description(record.get(key)) for key in ("reason", "source")):
            raise ValueError(f"{label}: no counterpart waiver needs a reason and source")
        return f"No counterpart. {record['reason']} ({record['source']})"
    if not all(description(record.get(key)) for key in ("mainRevision", "rawEvidence")):
        raise ValueError(f"{label}: control needs its main revision and raw evidence")
    validate_record(f"{label} control", record, required_target_counts(target), unavailable=True)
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
    if text in ("One frame", SAME_FRAME):
        return 1000 / 60
    match = re.fullmatch(r"(\d+(?:\.\d+)?) (ms|s)", text)
    if not match:
        raise ValueError(f"Invalid target budget: {text}")
    return float(match[1]) * (1000 if match[2] == "s" else 1)


def validate_floors(floors, target_data, *, complete=True):
    if not floors:
        raise ValueError("No floor observations were supplied")
    required = required_floors(target_data)
    unknown = floors.keys() - required
    missing = required - floors.keys()
    if unknown:
        raise ValueError(f"Unrecognized floors: {', '.join(sorted(unknown))}")
    if complete and missing:
        raise ValueError(f"Missing floors: {', '.join(sorted(missing))}")
    for key, record in floors.items():
        if key == "F42":
            validate_memory(key, record)
        else:
            validate_record(key, record, required_floor_counts(key))
            for name, expected in FLOOR_COUNTS.get(key, {}).items():
                if record["counts"][name] not in (expected, {"min": expected, "max": expected}):
                    raise ValueError(f"{key}: expected {name}={expected} per sample")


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
        measurement = memory_text(record) if key == "F42" else times(record)
        yield (key, measurement, counts_text(record), record["endpoint"], record["scope"], record["hardware"])


def over_budget(median_ms, p95_ms, target):
    p95 = target.median if target.p95 == "The same" else target.p95
    return median_ms > budget_ms(target.median) or p95_ms > budget_ms(p95)


def trace_count(case, arm, record, field):
    """Read one exact count from a native figure or the target report's counts."""
    counts = record.get("counts", {})
    if not isinstance(counts, dict):
        raise ValueError(f"T-TGT-13 {case}: invalid {arm} counts")
    value = counts.get(field, record.get(field))
    if isinstance(value, dict) and valid_count(value, False) and value["min"] == value["max"]:
        value = value["min"]
    top_level = record.get(field, value)
    if not counter(value) or not counter(top_level) or top_level != value:
        raise ValueError(f"T-TGT-13 {case}: missing or invalid {arm} {field}")
    return value


def check_trace(case, rows, documents):
    """Compare the counters emitted by the two TGT-41 storage arms."""
    for field in TRACE_COUNTS:
        left = trace_count(case, "rows", rows, field)
        right = trace_count(case, "documents", documents, field)
        if left != right:
            raise ValueError(f"T-TGT-13 {case}: {field} differs (rows={left}, documents={right})")
    for field in (*CASE_FIELDS, "endpoint", "hardware"):
        if rows.get(field) != documents.get(field):
            raise ValueError(f"T-TGT-13 {case}: {field} differs")


def storage_arms(records, *, native=False):
    """Separate main-report figures or native harness records by storage arm."""
    rows, documents = {}, {}
    for position, record in enumerate(records):
        if not isinstance(record, dict):
            raise ValueError("Expected a figure object")
        if native:
            if position == 0 and record.get("kind") == "metadata" and "arm" not in record:
                continue
            key = tuple(record.get(field) for field in CASE_FIELDS)
            if (record.get("kind") != "figure" or not all(map(description, key[:2]))
                    or not all(map(counter, key[2:]))):
                raise ValueError(f"T-TGT-13: invalid native figure {key}")
        else:
            key = record.get("target")
            if not description(key):
                raise ValueError("Each observation needs a target identifier")
        arm = record.get("arm", None if native else "rows")
        if arm not in ("rows", "documents"):
            raise ValueError(f"T-TGT-13 {key}: unknown arm {arm}")
        group = rows if arm == "rows" else documents
        if key in group:
            raise ValueError(f"T-TGT-13 {key}: duplicate {arm} figure")
        group[key] = record
    if native and rows.keys() != documents.keys():
        raise ValueError(f"T-TGT-13: unmatched native figures {sorted(rows.keys() ^ documents.keys())}")
    return rows, documents


def check_native_pairs(records):
    """Check native JSONL counters independently of publication qualification."""
    rows, documents = storage_arms(records, native=True)
    if not rows:
        raise ValueError("T-TGT-13: no native figures")
    for case, row in rows.items():
        document = documents[case]
        for record in (row, document):
            if not counter(record.get("samples")) or record["samples"] < 300:
                raise ValueError(f"T-TGT-13 {case}: expected at least 300 samples")
        if row["samples"] != document["samples"]:
            raise ValueError(f"T-TGT-13 {case}: samples differ")
        check_trace(case, row, document)
    return len(rows)


def figure_text(figure):
    return (f"{times(figure)}. {counts_text(figure)}. {figure['endpoint']}. "
            f"{figure['scope']}. {figure['hardware']}.")


def report(floors, controls, figures, target_data, *, sqlite_vectors, check_targets, documents=None):
    documents = documents or {}
    rows = []
    misses = []
    if documents.keys() - figures.keys():
        raise ValueError(f"T-TGT-13: missing rows figures for {sorted(documents.keys() - figures.keys())}")
    for unused, kind in ((controls.keys() - target_data.keys(), "controls"), (figures.keys() - target_data.keys(), "figures")):
        if unused:
            raise ValueError(f"Unknown targets in {kind}: {sorted(unused)}")
    for label, target in target_data.items():
        if target.category == BOUNDS:
            if label in controls or label in documents:
                raise ValueError(f"{label}: unexpected timed comparison for a bound")
            figure = figures.get(label)
            if not target.floor:
                if figure is not None:
                    raise ValueError(f"{label}: expected a T-TGT-15 assertion")
                rows.append((label, target.median, "None (TGT-18)", "", "", "", "", "", "T-TGT-15", ""))
                continue
            observed = "Pending engine measurement"
            status = ""
            if figure is not None:
                validate_memory(label, figure)
                observed = memory_text(figure)
                if any(figure[key] > 16 * 65536 for key in ("arenaBytes", "residentBytes")):
                    status = "Target miss"
                    if check_targets:
                        misses.append(label)
                if check_targets and figure.get("referenceQualified") is not True:
                    raise ValueError(f"{label}: gate requires reference-hardware evidence")
            elif check_targets:
                raise ValueError(f"{label}: missing engine figure for the gate")
            rows.append((label, target.median, "F42", memory_text(floors["F42"]), "",
                         counts_text(floors["F42"]), "", "", observed, "T-TGT-15 " + status))
            continue
        terms = target.floor
        if sqlite_vectors == "ordinary" and target.ordinary_floor is not None:
            terms = target.ordinary_floor
        floor_median, floor_p95 = floor_sum(terms, floors)
        control = control_for(label, target, controls)
        figure = figures.get(label)
        control_text = control if isinstance(control, str) else (
            f"{times(control)}. {control['endpoint']}. {control['scope']}. "
            f"{control['hardware']}. Main {control['mainRevision']}; evidence {control['rawEvidence']}."
        )
        control_counts = "" if isinstance(control, str) else counts_text(control)
        observed = "Pending engine measurement"
        status = []
        if figure is not None:
            validate_record(f"{label} engine", figure, required_target_counts(target))
            if isinstance(control, dict) and control["endpoint"] != figure["endpoint"]:
                raise ValueError(f"{label}: control and engine endpoints differ")
            document = documents.get(label)
            observed = figure_text(figure)
            if document is not None:
                validate_record(f"{label} documents", document, required_target_counts(target))
                check_trace(label, figure, document)
                if figure["count"] != document["count"]:
                    raise ValueError(f"T-TGT-13 {label}: samples differ")
                if check_targets and document.get("referenceQualified") is not True:
                    raise ValueError(f"T-TGT-13 {label}: documents require reference-hardware evidence")
                observed = f"Rows: {observed} Documents: {figure_text(document)}"
            elif check_targets or "arm" in figure:
                raise ValueError(f"T-TGT-13 {label}: missing documents figure")
            trips = figure["counts"]["roundTrips"]
            if isinstance(trips, dict):
                trips = trips["max"]
            if over_budget(figure["medianMs"], figure["p95Ms"], target) or (
                target.median == SAME_FRAME and trips != 0
            ):
                status.append("Target miss")
            if figure["medianMs"] > 5 * floor_median or figure["p95Ms"] > 5 * floor_p95:
                status.append("Investigate >5× floor")
            if check_targets:
                if figure.get("referenceQualified") is not True:
                    raise ValueError(f"{label}: gate requires reference-hardware evidence")
                if status:
                    misses.append(label)
        elif check_targets:
            raise ValueError(f"{label}: missing engine figure for the gate")
        variants = {}
        for size, classes, backend, alternate in search_variants(target):
            component = f"{backend} {equation(alternate)}".strip()
            variants.setdefault((size, classes), []).append(
                f"{component} = {floor_times(alternate, floors)}"
            )
            if over_budget(*floor_sum(alternate, floors), target):
                status.append(f"Floor miss: {equation(alternate)}")
        if not variants and over_budget(floor_median, floor_p95, target):
            status.append(f"Floor miss: {equation(terms)}")
        comparisons = [
            f"{size:,} rows, {classes:,} classes: {'; '.join(variants[(size, classes)])}"
            for size, classes in sorted(variants)
        ]
        floor_counts = "; ".join(f"{key}: {counts_text(floors[key])}" for key, _ in terms)
        if target.note_floor:
            note = target.note_floor
            comparisons.append(f"Shared note: {equation(note)} = {floor_times(note, floors)}")
            floor_counts += "; F27-remote: " + counts_text(floors["F27-remote"])
            if over_budget(*floor_sum(note, floors), target):
                status.append(f"Floor miss: {equation(note)}")
        rows.append((label, f"{target.median} / {target.p95}", equation(terms),
                     floor_times(terms, floors), "; ".join(comparisons), floor_counts,
                     control_text, control_counts, observed, ". ".join(status)))
    return rows, misses


def valid_revision(value):
    """Recognize full, nonzero Git object IDs."""
    return (
        isinstance(value, str)
        and re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", value) is not None
        and bool(value.strip("0"))
    )


def require_clean_evidence(records, *, revision, revision_field="revision", source="checkout"):
    """Require clean observations from the expected revision."""
    for key, record in records.items():
        recorded = record.get(revision_field)
        if not valid_revision(recorded):
            raise ValueError(f"{key}: missing or invalid measurement {revision_field}")
        if recorded != revision:
            raise ValueError(f"{key}: measurement revision {recorded} differs from {source} {revision}")
        if record.get("dirty") is not False:
            raise ValueError(f"{key}: measurement needs affirmative clean-tree evidence (dirty: false)")


def read_commands(paths, commands):
    for path in paths:
        yield from read_records(path.read_text(encoding="utf-8"))
    for command in commands:
        yield from read_records(subprocess.check_output(shlex.split(command), cwd=ROOT, text=True))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--floor", action="append", type=Path, default=[])
    parser.add_argument("--control", action="append", type=Path, default=[])
    parser.add_argument("--figures", action="append", type=Path, default=[],
                        help="Target figures. For TGT-41 supply arms rows and documents with "
                             "events_checked, authorization_decisions, syncs and full_syncs.")
    parser.add_argument("--check-matched", action="extend", nargs="+", type=Path, default=[],
                        help="Check native rows/documents JSONL trace counts only, outside publication.")
    parser.add_argument("--run-floor", action="append", default=[])
    parser.add_argument("--run-control", action="append", default=[])
    parser.add_argument("--expected-main-revision", metavar="SHA",
                        help="Full Git commit hash of main pinned for the control measurements.")
    parser.add_argument("--sqlite-vectors", choices=["vec0", "ordinary"], default="vec0")
    parser.add_argument("--smoke", "--floors-only", dest="smoke", action="store_true",
                        help="Check local floors, including dirty or unstamped builds, outside publication.")
    parser.add_argument("--check-targets", action="store_true")
    args = parser.parse_args(argv)
    if args.check_matched and (args.floor or args.control or args.figures or args.run_floor
                               or args.run_control or args.check_targets or args.smoke or args.expected_main_revision):
        parser.error("--check-matched accepts only native comparison files")
    if args.smoke and (args.control or args.run_control or args.figures or args.check_targets):
        parser.error("--smoke accepts floor evidence only")
    try:
        if args.check_matched:
            total = sum(check_native_pairs(read_commands([path], [])) for path in args.check_matched)
            print(f"T-TGT-13: matched trace counts for {total} native pairs (outside publication)")
            return 0
        pinned_main = args.expected_main_revision
        if not args.smoke and not valid_revision(pinned_main):
            raise ValueError("Publication requires --expected-main-revision with a full commit hash")
        target_data = live_targets()
        floors = index(read_commands(args.floor, args.run_floor), "floor")
        validate_floors(floors, target_data, complete=not args.smoke)
        rows, misses = [], []
        if not args.smoke:
            pinned_commit = subprocess.run(
                ["git", "rev-parse", "--verify", "--quiet", f"{pinned_main}^{{commit}}"],
                cwd=ROOT, capture_output=True, text=True,
            )
            if pinned_commit.returncode or pinned_commit.stdout.strip() != pinned_main:
                raise ValueError(f"--expected-main-revision {pinned_main} must name a local Git commit")
            controls = index(read_commands(args.control, args.run_control), "target")
            figures, documents = storage_arms(read_commands(args.figures, []))
            revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
            dirty = subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT, text=True)
            if dirty:
                raise ValueError("Publication requires a clean checkout")
            require_clean_evidence(floors, revision=revision)
            require_clean_evidence(figures, revision=revision)
            require_clean_evidence(documents, revision=revision)
            measured_controls = {
                key: record for key, record in controls.items() if record.get("noCounterpart") is not True
            }
            require_clean_evidence(
                measured_controls, revision=pinned_main, revision_field="mainRevision",
                source="pinned main",
            )
            rows, misses = report(floors, controls, figures, target_data, documents=documents,
                                   sqlite_vectors=args.sqlite_vectors, check_targets=args.check_targets)
    except (OSError, OverflowError, ValueError, subprocess.CalledProcessError) as error:
        prefix = "" if str(error).startswith("T-TGT-13") else "T-TGT-1: "
        print(f"{prefix}{error}", file=sys.stderr)
        return 1

    print(f"# {'Floor smoke check' if args.smoke else 'Compiled row runtime results'}\n")
    if args.smoke:
        builds = sorted({
            (str(record.get("revision") or "unknown"), record.get("dirty") is not False)
            for record in floors.values()
        })
        print("Floor builds: " + ", ".join(
            f"`{build}` ({'dirty or unverified' if unclean else 'clean'})"
            for build, unclean in builds
        ) + ".\n")
    else:
        print(f"Checkout `{revision}`.\n")
    if rows:
        print(table(["Target", "Median / p95 budget or bound", "Floor equation", "Floor median / p95 or memory",
                     "Floor comparisons by scale", "Floor counts", "Current-runtime control",
                     "Control counts", "Engine figure",
                     "Status"], rows))
        print("\nSums of component percentiles describe the floor model.\n")
    print(table(["Floor", "Median / p95 or memory", "External counts", "Endpoint",
                 "Scope", "Hardware"], floor_rows(floors)))
    if misses:
        print(f"Target gate failed for {len(misses)} rows.", file=sys.stderr)
    return bool(misses)


if __name__ == "__main__":
    sys.exit(main())
