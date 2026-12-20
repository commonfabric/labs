"""Deterministic Stage 1 checks on a spec or drive.py research job."""
import argparse
import json
import re
from pathlib import Path

from common import load

FRAMEWORK = re.compile(r"\b(?:iframes?|svg|dom|css|(?-i:React(?:\.js|JS)?)|jsx|tsx|html|javascript|"
                       r"LitElement|(?-i:Lit)\s+(?:component|element|template|web\s+component)s?|"
                       r"canvas|webgl|web\s+audio|audiocontext|innerhtml|shadow\s*dom|(?:cf|wf)-[\w-]+)\b"
                       r"""|\bfrom\s+["']lit["']""", re.I)
AUDIT = re.compile(r"\b(?:SUPPLIED|(?i:not (?:independently )?verified|scale unspecified|"
                   r"unverified|not to scale as supplied|provided by (?:the )?user|"
                   r"supplied (?:targets?|values?|rows?|list|data|history)|(?:has )?not (?:been )?checked))\b")
INQUIRY = re.compile(r"\b(?:discover\w*|without telling|doesn['’]t tell|lets? them look)\b", re.I)
SPOILER = re.compile(r"\b(?:(?:the )?(?:answer|solution|winner|culprit|correct choice|conclusion)"
                     r"\s*(?:is\b|:)|spoiler:|reveal(?:s)? the answer (?:immediately|up front))", re.I)
CONCLUSION = re.compile(r"\b(?:largest (?:recorded )?total|most (?:common|frequent)|"
                        r"(?:wins|comes? (?:in|when|on)|prefers?) (?:the )?(?:cold|winter)|"
                        r"(?:announce|show|give|tell|reveal)s? (?:them |the class )?(?:which|who|the result))\b", re.I)


def strings(value, path=""):
    if isinstance(value, str):
        yield path, value
    elif isinstance(value, dict):
        for key, item in value.items():
            if key != "sources":
                yield from strings(item, f"{path}.{key}" if path else key)
    elif isinstance(value, list):
        for index, item in enumerate(value):
            yield from strings(item, f"{path}[{index}]")


def check(spec, situation=None, *, sections_only=False, require_evaluation_agent=True):
    issues = []
    def flag(code, path, detail):
        issues.append({"code": code, "path": path, "detail": detail})

    def required(obj, path, keys):
        for key in keys:
            if not isinstance(obj, dict) or not isinstance(obj.get(key), str) or not obj[key].strip():
                flag("missing", path + "." + key, key)

    def items(obj, key, path):
        values = obj.get(key) if isinstance(obj, dict) else None
        if not isinstance(values, list) or not values:
            flag("missing", path, "Expected a nonempty list")
            return []
        return values

    if not isinstance(spec, dict):
        return [{"code": "invalid", "path": "spec", "detail": "Expected a spec object"}]
    ev = situation.get("evaluation") if isinstance(situation, dict) else None
    if not sections_only and situation is not None and not isinstance(ev, dict):
        flag("invalid", "evaluation", "Expected an evaluation object")
    ev = ev if isinstance(ev, dict) else {}
    if sections_only:
        spec = {"sections": spec.get("sections")}
    else:
        idea = spec.get("idea")
        needs_agent = (require_evaluation_agent and isinstance(ev.get("agent"), str)
                       and bool(ev["agent"].strip()))
        required(idea, "idea", ["name", "does", "why", "scenario"] + (["agent"] if needs_agent else []))
        for opt in ("look", "agent"):
            if isinstance(idea, dict) and opt in idea and idea[opt] is not None:
                if not isinstance(idea[opt], str) or not idea[opt].strip():
                    flag("missing", "idea." + opt, opt)
        has_agent = needs_agent or (isinstance(idea, dict) and isinstance(idea.get("agent"), str) and bool(idea["agent"].strip()))
        for i, person in enumerate(items(idea, "people", "idea.people")):
            if not isinstance(person, str) or not person.strip():
                flag("invalid", f"idea.people[{i}]", "Expected a nonempty name")
        verbs = items(spec, "verbs", "verbs")
        for i, verb in enumerate(verbs):
            required(verb, f"verbs[{i}]", ["name", "does"])
        if has_agent and verbs and not any(isinstance(v, dict) and isinstance(v.get("does"), str)
                                           and re.search(r"\bagent\b", v["does"], re.I) for v in verbs):
            flag("agent_review", "verbs", "Check that a verb invokes the described agent")
    for i, section in enumerate(items(spec, "sections", "sections")):
        path = f"sections[{i}]"
        required(section, path, ["title"])
        for j, entry in enumerate(items(section, "entries", path + ".entries")):
            field = f"{path}.entries[{j}]"
            required(entry, field, ["title", "body"])
            if not isinstance(entry, dict) or not isinstance(entry.get("sources"), list):
                flag("missing", field + ".sources", "Expected a list of sources")
    # Even a sections-only pass must keep valid held-out goals out of the text.
    goals = ev.get("goals", [])
    if not isinstance(goals, list):
        if not sections_only:
            flag("invalid", "evaluation.goals", "Expected a list")
        goals = []
    successes = []
    for i, goal in enumerate(goals):
        success = goal.get("succeedsWhen", "") if isinstance(goal, dict) else None
        if not isinstance(success, str):
            if not sections_only:
                flag("invalid", f"evaluation.goals[{i}].succeedsWhen", "Expected a string")
        elif len(success.strip()) > 12:
            successes.append(success.strip())
    inquiry = any(INQUIRY.search(text) for _, text in strings(goals))
    checks = [("framework", FRAMEWORK), ("audit", AUDIT)]
    if inquiry:
        checks.extend([("spoiler", SPOILER), ("inquiry_review", CONCLUSION)])
    for path, text in strings(spec):
        for code, regex in checks:
            if hit := regex.search(text):
                flag(code, path, hit.group())
        for success in successes:
            if success.casefold() in text.casefold():
                flag("goal_leak", path, success)
    return issues


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("spec", type=Path)
    p.add_argument("--situation", type=Path)
    p.add_argument("--sections-only", action="store_true", help="Check just the sections and entries")
    args = p.parse_args()
    spec = load(args.spec)
    if isinstance(spec, dict):
        spec = spec.get("result", spec)
    if isinstance(spec, str):
        spec = json.loads(spec)
    if isinstance(spec, dict):
        spec = spec.get("value", spec)
    situation = load(args.situation) if args.situation else None
    if isinstance(spec, dict) and {"spec", "evaluation", "tier"} <= spec.keys():
        if situation is None:
            situation = spec
        spec = spec["spec"]
    item = situation if isinstance(situation, dict) else {}
    ev = item.get("evaluation")
    tier = item.get("tier") or (ev.get("tier") if isinstance(ev, dict) else None)
    issues = check(spec, situation, sections_only=args.sections_only, require_evaluation_agent=str(tier) != "3")
    print(json.dumps({"pass": not issues, "issues": issues}, indent=2, ensure_ascii=False))
    raise SystemExit(int(bool(issues)))
