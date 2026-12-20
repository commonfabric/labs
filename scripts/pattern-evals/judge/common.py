"""Shared paths and formats for the evaluation pipeline."""
import hashlib
import json
import os
import re
from pathlib import Path

LAB = Path(__file__).resolve().parents[1]
ROOT = LAB.parent
GATE_VERSION = 3
SITUATIONS = Path(os.environ.get("SITUATIONS", ROOT.parent /
    "docs/plans/pattern-creation-eval/situations"))


def read(path):
    return Path(path).read_text(encoding="utf-8")


def load(path):
    return json.loads(read(path))


def canonical(value):
    return (json.dumps(value, sort_keys=True, ensure_ascii=False, allow_nan=False,
                       separators=(",", ":")) + "\n").encode()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write(path, value, *, mode=0o666):
    path = Path(path)
    with open(path, "x", encoding="utf-8", opener=lambda p, flags: os.open(p, flags, mode)) as f:
        json.dump(value, f, indent=2, ensure_ascii=False, allow_nan=False)
        f.write("\n")


def manifest(folder):
    rows = load(folder / "manifest.json")
    seen, labels = set(), set()
    for r in rows:
        pid, sid, letter = (r[k] for k in ("program", "situation", "letter"))
        if not all(re.fullmatch(r"[\w-]+", s) for s in (pid, sid, letter)):
            raise ValueError("Invalid blind identifier")
        if pid in seen or (sid, letter) in labels or sid == "specificity":
            raise ValueError("Ambiguous manifest")
        seen.add(pid)
        labels.add((sid, letter))
    if not rows:
        raise ValueError("Empty manifest")
    return rows


def fingerprint(pattern, input_file):
    if not Path(pattern).is_dir():
        raise NotADirectoryError(pattern)
    files = {p.relative_to(pattern).as_posix(): digest(p.read_bytes())
             for p in Path(pattern).rglob("*") if p.is_file()}
    return digest(canonical([files, load(input_file)]))


def builds(report):
    """Yield both legacy and current records keyed by situation, letter, program."""
    for sid, group in report["scores"].items():
        if sid == "specificity":
            continue
        for label, b in group["builds"].items():
            yield sid, label, b.get("program") or b["pid"], b


def resolve_pair(first, second, forward, reverse):
    def choose(left, right, answer):
        return {"first": left, "second": right, "tie": None}[answer["winner"]]
    a = choose(first, second, forward)
    b = choose(second, first, reverse)
    return {"first": first, "second": second, "consistent": a == b,
            "winner": a if a == b else None, "forward": forward, "reverse": reverse}
