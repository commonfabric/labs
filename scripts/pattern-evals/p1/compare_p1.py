"""Compare matched situation/repeat pairs from two sealed Pipeline 1 runs."""
import argparse
from collections import Counter
import json
from pathlib import Path
import sys

from spec_judge import canonical, compare_specs, digest, load, probe_live, unseal, write


def read_arm(root):
    report = unseal(root / "sealed-scores.json")
    rows = {}
    for row in report["scores"]:
        key = row["id"], row["repeat"]
        if key in rows:
            raise ValueError(f"Duplicate attempt {key}")
        rows[key] = row
    return report["config"], rows


def verified(path, expected):
    value = load(path)
    if digest(canonical(value)) != expected:
        raise ValueError(f"Content mismatch for {path}")
    return value


def stats(rows):
    return dict(pass_rate=sum(r["passed"] for r in rows) / len(rows),
                mean_spec_score=sum(r["spec_score"] for r in rows) / len(rows))


def validate_fault(report, fault):
    intact = "A" if fault == "B" else "B"
    return (all(report[fault][key] < report[intact][key] for key in ("mean_spec_score", "pass_rate"))
            and not report["taste"][fault])


def compare(args):
    ca, a = read_arm(args.arm_a)
    cb, b = read_arm(args.arm_b)
    keys = sorted(a.keys() & b.keys())
    if not keys:
        raise ValueError("No overlapping situations and repeats")
    if ca["backend"] != cb["backend"]:
        raise ValueError("Cannot mix mock and live scores")
    if any(ca[k] != cb[k] for k in ("eval_model", "eval_reasoning")):
        raise ValueError("Arms require matching eval_model and eval_reasoning")
    backend = args.backend or ca["backend"]
    if args.validate_fault or args.validate_noise:
        if ca["backend"] == "codex" and backend == "mock":
            raise ValueError("Cannot validate live arms with a mock taste backend")
        if not ca.get("run_id") or not cb.get("run_id") or ca["run_id"] == cb["run_id"]:
            raise ValueError("Validation requires distinct sealed run_ids")
        if not ca.get("pool_sha256") or ca["pool_sha256"] != cb.get("pool_sha256"):
            raise ValueError("Validation requires matching specificity pools")
    if args.validate_fault and ca["planted_fault"] == cb["planted_fault"]:
        raise ValueError("Fault validation needs exactly one planted-fault arm")
    if args.validate_fault:
        settings = ("model", "reasoning", "web_search", "seed", "repeats")
        if any(ca[k] != cb[k] for k in settings) or a.keys() != b.keys():
            raise ValueError("Fault validation requires identical generator settings and cases")
    if args.validate_noise:
        if any(ca[k] != cb[k] for k in ca if k not in ("run_id", "seed", "repeats")):
            raise ValueError("Noise requires the same recipe and judge settings")
    pairs = []
    for key in keys:
        sid, repeat = key
        if a[key]["situation_sha256"] != b[key]["situation_sha256"]:
            raise ValueError(f"Situation changed for {sid}")
        arms = [(args.arm_a, a[key]), (args.arm_b, b[key])]
        sources = [verified(root / sid / "situation.json", row["situation_sha256"]) for root, row in arms]
        specs = [verified(root / sid / str(repeat) / "spec.json", row["spec_sha256"]) for root, row in arms]
        pairs.append((key, specs, sources[0]))

    first, second = stats([a[k] for k in keys]), stats([b[k] for k in keys])
    delta = {k: second[k] - first[k] for k in first}
    model = args.eval_model or ca["eval_model"]
    reasoning = args.eval_reasoning or ca["eval_reasoning"]
    if backend == "codex":
        roots = [args.arm_a, args.arm_b]
        ids = sorted({sid for sid, _ in keys})
        probe_live([root / sid / "situation.json" for root in roots for sid in ids], roots, judging=True)
    labels = [label for label in (args.label_a, args.label_b) if label not in ("A", "B")]
    results = []
    for (sid, repeat), specs, situation in pairs:
        pair = compare_specs(*specs, situation, backend=backend, model=model, reasoning=reasoning,
                             arms=labels, models=(ca["model"], cb["model"], ca["eval_model"]))
        results.append(dict(id=sid, repeat=repeat, **pair))
    taste = Counter(dict(A=0, B=0, tie=0))
    taste.update(p["winner"] for p in results)
    report = dict(labels=dict(A=args.label_a, B=args.label_b), matched=len(keys),
                  unmatched=dict(A=len(a) - len(keys), B=len(b) - len(keys)),
                  judge=dict(backend=backend, model=model, reasoning=reasoning),
                  A=first, B=second, delta_b_minus_a=delta, taste=dict(taste), pairs=results)
    if args.validate_fault:
        fault = "A" if ca["planted_fault"] else "B"
        report.update(fault_arm=fault, fault_validated=validate_fault(report, fault))
    if args.validate_fault:
        settings = ("model", "reasoning", "web_search", "seed", "repeats")
        if any(ca[k] != cb[k] for k in settings) or a.keys() != b.keys():
            raise ValueError("Fault validation requires identical generator settings and cases")
    if args.validate_noise:
        report["noise"] = dict(absolute_spread={k: abs(v) for k, v in delta.items()},
                               pass_disagreement_rate=sum(a[k]["passed"] != b[k]["passed"]
                                                          for k in keys) / len(keys),
                               mean_absolute_score_gap=sum(abs(a[k]["spec_score"] - b[k]["spec_score"])
                                                           for k in keys) / len(keys),
                               order_disagreements=sum(not r["consistent"] for r in results))
    return report


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--arm-a", type=Path, required=True)
    p.add_argument("--arm-b", type=Path, required=True)
    p.add_argument("--label-a", default="A")
    p.add_argument("--label-b", default="B")
    p.add_argument("--backend", choices=("codex", "mock"))
    p.add_argument("--eval-model")
    p.add_argument("--eval-reasoning")
    p.add_argument("--out", type=Path, help="Optional fresh comparison JSON file")
    group = p.add_mutually_exclusive_group()
    group.add_argument("--validate-fault", action="store_true")
    group.add_argument("--validate-noise", action="store_true")
    args = p.parse_args(argv)
    report = compare(args)
    if args.out:
        write(args.out, report)
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return int(report.get("fault_validated") is False)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, RuntimeError, AssertionError) as exc:
        sys.exit(f"compare_p1: {exc}")
