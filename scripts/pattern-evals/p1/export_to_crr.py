"""Export a checked spec and its private situation as a Tier 3 curriculum item."""
import argparse
from copy import deepcopy
from pathlib import Path
import sys

from spec_judge import anonymous, load, stage1, write

ROLES = {"owner", "writer", "reader", "sender", "stranger"}


def export_to_crr(spec, situation):
    if issues := stage1(spec, situation):
        raise ValueError(f"Spec failed checks: {issues}")
    ev = deepcopy(situation["evaluation"])
    ev["tier"] = 3
    # CRR has no brief. Bind its vocabulary exception to the input names,
    # independently of any extra data the candidate chose to describe.
    ev["publicDataNames"] = [d["name"] for d in situation["brief"].get("data", []) if d.get("name")]
    for key in ("goals", "mustNotSee", "changes"):
        ev.setdefault(key, [])
    people = situation["brief"].get("people", [])
    roles = {p["name"]: p.get("role") for p in people if p.get("role") in ROLES}
    for g in ev["goals"]:
        if g.get("role") in ROLES:
            roles[g["who"]] = g["role"]
    if "owner" not in roles.values():
        founder = next((p["name"] for p in people if p["name"] not in roles), None)
        if founder is None and not people and ev["goals"]:
            founder = ev["goals"][0]["who"]
        if founder:
            roles.setdefault(founder, "owner")
    for g in ev["goals"]:
        g["role"] = roles.get(g["who"], "writer")
    return dict(id=situation["id"], tier=3, title=situation["title"], spec=anonymous(spec), evaluation=ev)


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--spec", type=Path, required=True)
    p.add_argument("--situation", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args(argv)
    item = export_to_crr(load(args.spec), load(args.situation))
    args.out.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    write(args.out, item, mode=0o600)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError) as exc:
        sys.exit(f"export_to_crr: {exc}")
