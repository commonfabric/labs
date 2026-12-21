"""Compare completed build-only runs with independent tests and visual checks."""
import argparse
from collections import Counter
import json
from pathlib import Path
import sys

import first_open
import principal_inputs
from run_crr import finish_report, include_browser
from staging import load

SETTINGS = ("reasoning", "eval_model", "eval_reasoning", "examples", "seed",
            "max_builder_iters", "prompt")
GAPS = {"unverified_host_behavior", "unverified_native_assertion"}


def results(directory):
    reports = []
    seen = set()
    for path in sorted(directory.glob("*/*/report.json")):
        report = load(path)
        key = report["id"], report["repeat"]
        if path != directory / key[0] / str(key[1]) / "report.json" or key in seen:
            raise ValueError(f"Ambiguous attempt at {path}")
        seen.add(key)
        if not report["evaluator"] or report.get("evolution_mode") or report.get("evolution") != []:
            raise ValueError(f"Use independent evaluation with --no-run-evolution at {path}")
        required = report.get("requirements")
        if (not isinstance(required, dict) or not isinstance(required.get("changes"), list)
                or not isinstance(required.get("inspectModelRequests"), bool)
                or "liveUpgrade" not in required):
            raise ValueError(f"Missing evaluation requirements at {path}")
        live = required["liveUpgrade"]
        if live is not None and (not isinstance(live, str) or not live.strip()
                                 or not any(isinstance(c, dict) and c.get("expect") == "source"
                                            for c in required["changes"])):
            raise ValueError(f"Invalid live upgrade requirements at {path}")
        if report["passed"] != (not report["failures"]):
            raise ValueError(f"Inconsistent verdict at {path}")
        finish_report(report)
        reports.append(report)
    if not reports:
        raise ValueError(f"No attempts at {directory}")
    smoke = load(directory / "browser_smoke_summary.json")
    browser = {(r["id"], str(r["repeat"])): r for r in smoke["items"]}
    rows = []
    for r in include_browser(reports, smoke, visual=True):
        item = browser.get((r["id"], str(r["repeat"])), {})
        phases = r["phases"]
        turns = r["builder_iterations"]
        suite = phases.get("eval_test", {})
        tests = suite.get("tests", [])
        complete = bool(tests) and not suite.get("infra") and not (set(suite.get("failures", [])) - GAPS)
        row = dict(id=r["id"], repeat=r["repeat"], tier=r["tier"], requirements=r["requirements"],
                   first=bool(turns and not turns[0]["failed_gates"]),
                   final=bool(turns and not turns[-1]["failed_gates"]),
                   compiled=bool(phases.get("compiler", {}).get("passed")),
                   suite=complete and all(t["passed"] for t in tests),
                   native=r["native_passed"], combined=r["passed"],
                   failures=r["failures"], turns=len(turns),
                   builder_seconds=sum(t["builder_seconds"] for t in turns),
                   builder_tokens=sum(p.get("tokens_used", 0) for k, p in phases.items()
                                      if k == "builder" or k.endswith("_builder")),
                   rules=sorted({rule for t in turns for rule in t["compiler_rules"]}))
        for check in ("render", "interaction", "visual"):
            row[check] = item.get(check + "_status", "infra") if row["compiled"] else "skipped"
        row["first_open"] = first_open.recorded(item) if row["compiled"] else None
        row["first_open_config"] = item.get("first_open_config")
        row["principal_inputs"] = item.get("principal_inputs")
        row["principal_inputs_status"] = principal_inputs.recorded(item) if row["compiled"] else None
        rows.append(row)
    models = {r["model"] for r in reports}
    settings = {tuple(r[k] for k in SETTINGS) for r in reports}
    if len(models) != 1 or len(settings) != 1:
        raise ValueError(f"Mixed settings at {directory}")
    return models.pop(), settings.pop(), rows


def compare(directories):
    by_model = {}
    baseline = None
    for directory in directories:
        model, settings, rows = results(directory)
        cohort = [(r["id"], r["repeat"], r["tier"], r["requirements"], r["first_open_config"], r["principal_inputs"])
                  for r in rows]
        if model in by_model or (baseline and baseline != (settings, cohort)):
            raise ValueError("Use different builders with identical settings, IDs, tiers, repeats, "
                             "requirements, first-open checks and principal inputs")
        baseline = settings, cohort
        by_model[model] = rows
    return dict(settings=dict(zip(SETTINGS, baseline[0])), models=by_model)


def markdown(comparison):
    models = comparison["models"]
    lines = ["# Pattern builders", "", "All counts use the same attempts. Each column counts its own check.",
             "Suite counts complete passing independent tests, including runs with declared coverage gaps.",
             "Native requires all local gates, the independent suite and no coverage gaps.",
             "Combined additionally requires verified rendering, any requested first-open content, interaction and visual quality.", "",
             "| Builder | Runs | First | Final | Compiled | Suite | Native | Render | Interaction | Visual | Combined |",
             "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"]
    for model, rows in models.items():
        counts = [sum(r[k] is True or r[k] == "verified" for r in rows) for k in
                  ("first", "final", "compiled", "suite", "native", "render", "interaction", "visual", "combined")]
        lines.append(f"| {model} | {len(rows)} | " + " | ".join(map(str, counts)) + " |")
    lines.extend(["", "## Outcomes by spec", "", "| Spec | Repeat | " + " | ".join(models) + " |",
                  "| --- | ---: |" + " --- |" * len(models)])
    for group in zip(*models.values()):
        cells = []
        for row in group:
            issues = [f for f in row["failures"] if not f.startswith("browser_")]
            if row["principal_inputs_status"] == "infra":
                issues.append("principal inputs infra")
            if row["first_open"] not in (None, "verified"):
                issues.append(f"first open {row['first_open']}")
            for k in ("render", "interaction", "visual"):
                if row[k] not in ("verified", "skipped"):
                    issues.append(f"{k} {row[k] or 'missing'}")
            cells.append("pass" if row["combined"] else ", ".join(issues) or "incomplete")
        lines.append(f"| {group[0]['id']} | {group[0]['repeat']} | " + " | ".join(cells) + " |")
    lines.extend(["", "## Compiler rules by affected attempt", ""])
    for model, rows in models.items():
        rules = Counter(rule for r in rows for rule in r["rules"])
        lines.append(f"- {model} — " + (", ".join(f"{k} ({v})" for k, v in rules.most_common()) or "None"))
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directories", type=Path, nargs="+")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    try:
        data = compare(args.directories)
    except (ValueError, OSError, KeyError) as exc:
        sys.exit(f"compare: {exc}")
    print(json.dumps(data, indent=2) if args.json else markdown(data).rstrip())
