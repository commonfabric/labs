"""Immutable-by-default round records and an explicit, seal-checked publication step."""
import argparse
import hmac
import json
import os
import tempfile
from pathlib import Path

from common import LAB, ROOT, builds, canonical, digest, fingerprint, load, read


def seal(path, value):
    path = Path(path)
    side = path.with_suffix(".sha256")
    if side.exists():
        raise FileExistsError(side)
    data = canonical(value)
    with path.open("xb") as f:
        f.write(data)
    with side.open("x") as f:
        f.write(f"{digest(data)}  {path.name}\n")
    return digest(data)


def unseal(path):
    path = Path(path)
    expected, *rest = read(path.with_suffix(".sha256")).strip().split(maxsplit=1)
    raw = path.read_bytes()
    if (rest and Path(rest[0]).name != path.name) or not hmac.compare_digest(expected, digest(raw)):
        raise ValueError(f"Seal mismatch for {path}")
    # Legacy sidecars hash the exact indented file, including its trailing newline.
    return json.loads(raw)


def score_path(n, base=LAB):
    return base / f"sealed-judge-round-{n}.json"


def verified(n, base=LAB):
    scores = unseal(score_path(n, base))
    if scores["round"] != n:
        raise ValueError("Wrong round")
    return scores


def verify(n, base=LAB, *, require_binding=False):
    scores = verified(n, base)
    diagnosis = unseal(base / f"sealed-diagnosis-round-{n}.json")
    if not isinstance(diagnosis, dict):
        raise ValueError("Invalid diagnosis")
    if n == 2 and not require_binding and "round" not in diagnosis and "judge_sha256" not in diagnosis:
        return scores
    if diagnosis.get("round") != n or diagnosis.get("judge_sha256") != digest(canonical(scores)):
        raise ValueError("Diagnosis does not bind this score report")
    return scores


def publish(n, base=LAB, root=ROOT):
    scores = verify(n, base, require_binding=True)
    pending = load(base / f"round-{n}-pending.json")
    picked_file = root / "picked.json"
    old = load(picked_file)
    ids = {p["program"] for p in pending}
    records = {pid: b for _, _, pid, b in builds(scores)}
    if (not pending or len(ids) != len(pending) or ids != records.keys()
            or any(p["round"] != n for p in pending)
            or any(p["program"] in ids or p.get("round", 1) == n for p in old)):
        raise ValueError("Round already published or program mismatch")
    for p in pending:
        if records[p["program"]]["fingerprint"] != fingerprint(p["dir"], p["input"]):
            raise ValueError("Candidate changed since capture")
    with tempfile.NamedTemporaryFile(dir=root, delete=False) as f:
        f.write(canonical(old + pending))
    os.replace(f.name, picked_file)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["verify", "publish"])
    parser.add_argument("--round", type=int, required=True)
    args = parser.parse_args()
    if args.action == "publish":
        publish(args.round)
    else:
        verify(args.round)
    print(f"Round {args.round} {args.action} OK")
