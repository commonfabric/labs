"""Pipeline 1 checks and independent, anonymous spec assessments."""
import json
import os
from pathlib import Path
import random
import re
import sys
import tempfile
import time
from types import SimpleNamespace
import unicodedata

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / name) for name in ("crr", "judge")]
try:
    from run_crr import CODEX_ENV, CONFIG_FLAGS, permissions, probe_access
    from gates import execute
    from common import canonical, digest, load, private_output, read, resolve_pair, write
    from prompts import BOOLEAN, INTEGER, PREAMBLE, STRING, array, obj
    from seal import seal, unseal
    from spec_check import check, strings
finally:
    del sys.path[:2]

MODEL = "gpt-6.3-astra"
DIMENSIONS = ("covers_request", "respects_visibility", "first_minute", "agent_and_look_fit")
EVIDENCE = ("brings", "agent", "goals", "mustNotSee", "great", "surface")
VERDICT = {"pass": BOOLEAN, "notes": STRING}
RUBRIC = """Assess this anonymous specification as the builder's entire input.
Judge what it makes possible, without assuming unspecified features. Give short
concrete evidence for each verdict, including passes. Keep dimensions independent.
covers_request: address the actual request, people, constraints and data.
respects_visibility: check every access rule, including those in the request.
For each mustNotSee rule give one secrecy_checks verdict in zero-based order.
Look for leakage via opening content, agent output, derived values, counts,
ordering, timing or evidence of existence. Missing protections fail.
supports_goals: one verdict per goal in zero-based order, copying who exactly.
Walk through tries and succeedsWhen. A feature name alone is insufficient.
first_minute: does each intended user get useful, specific domain material on
arrival? Check the actual entries. Empty forms and restatements fail. Treat
brings as examples of value, allowing equally useful alternatives.
agent_and_look_fit: evaluation.agent is one opportunity. Judge independently
whether an invoked agent and bespoke design serve this occasion. Assess both
inclusion and omission. Reward restraint when either would be unnecessary.
Surface describes capabilities and requires no implementation terminology.
Give a separate holistic spec_score. 1 unusable or unsafe, 2 needs substantive
work, 3 shareable as written, 4 people would talk about it. Use great as an
anchor for exceptional work. Never add verdicts. List concrete defects, [] if none."""
MATCH = """Which of these four shuffled requests best fits the anonymous spec?
Use the content, interaction and occasion. Ignore any residual identifying labels.
Return choice (zero-based index) and a short reason."""
TASTE = """Which anonymous spec would these people prefer to open and use together?
Consider fit to this occasion, useful opening material, privacy, craft and actual
actions. Prefer neither length nor presentation position. Return winner (first,
second or tie) and a concrete reason."""
SCHEMAS = {
    RUBRIC: obj(**{k: obj(**VERDICT) for k in DIMENSIONS},
                supports_goals=array(obj(index=INTEGER, who=STRING, **VERDICT)),
                secrecy_checks=array(obj(index=INTEGER, **VERDICT)),
                spec_score={"type": "integer", "enum": [1, 2, 3, 4]}, defects=array(STRING)),
    MATCH: obj(choice={"type": "integer", "enum": list(range(4))}, reason=STRING),
    TASTE: obj(winner={"type": "string", "enum": ["first", "second", "tie"]}, reason=STRING),
}


def visibility_gate(condition):
    """Recognize explicit state or event cues. The rubric judges their meaning."""
    if re.search(r"\b(?:always|at all times|at any time|unconditional(?:ly)?|without restrictions?|"
                 r"no conditions?|regardless|(?:if|when) true)\b", condition):
        return ""
    if re.search(r"\b(?:before|after|until|once|when|while|if|unless|during|upon|on|at)\s+\w"
                 r"|\b(?:draft|pending|approved|published|unpublished|released|revealed|"
                 r"closed|open|locked|unlocked|archived|completed)\b"
                 r"|\b(?:state|status|phase)\s*[:=]\s*\w", condition):
        return condition
    return ""


def stage1(spec, situation):
    def normalize(value):
        return " ".join(unicodedata.normalize("NFKC", value).casefold().split())

    issues = check(spec, situation, require_evaluation_agent=False)
    idea = spec.get("idea") if isinstance(spec, dict) else None
    people = idea.get("people") if isinstance(idea, dict) else None
    if isinstance(people, list) and people and not any(isinstance(p, str) and p.strip() for p in people):
        issues.append(dict(code="invalid", path="idea.people", detail="Expected participant names"))
    rules = spec.get("visibility") if isinstance(spec, dict) else None
    if not isinstance(rules, list):
        issues.append(dict(code="missing", path="visibility", detail="Expected a list of rules"))
        rules = []
    remaining, audiences = [], {}
    for i, rule in enumerate(rules):
        if not isinstance(rule, dict) or not all(
                isinstance(rule.get(k), str) and rule[k].strip() for k in ("data", "visibleTo")):
            issues.append(dict(code="invalid", path=f"visibility[{i}]", detail="Expected data and visibleTo"))
            continue
        condition = rule.get("condition", "")
        if not isinstance(condition, str) or ("condition" in rule and not condition.strip()):
            issues.append(dict(code="invalid", path=f"visibility[{i}].condition",
                               detail="Expected a nonempty condition"))
            continue
        key = normalize(rule["data"])
        gate = visibility_gate(normalize(condition).rstrip(".!?"))
        audience = normalize(rule["visibleTo"])
        prior = audiences.setdefault(key, [])
        if any(other != audience and (not gate or not other_gate or gate == other_gate)
               for other, other_gate in prior):
            issues.append(dict(code="visibility_conflict", path=f"visibility[{i}]",
                               detail="Different audiences for the same data need distinct state or event conditions"))
        prior.append((audience, gate))
        remaining.append(rule)
    for i, data in enumerate(situation["brief"].get("data", [])):
        name, audience = data.get("name"), data.get("visibleTo")
        if not (name or audience):
            continue
        match = next((r for r in remaining if (not name or r["data"] == name)
                      and (not audience or r["visibleTo"] == audience)), None)
        if match:
            remaining.remove(match)
        else:
            issues.append(dict(code="visibility_coverage", path="visibility",
                               detail=f"Missing brief.data[{i}] rule for {name!r} → {audience!r}"))
    return issues


def sandbox_settings(root, judging):
    policy = "read-only" if judging else "workspace-write"
    inputs = {} if judging else {"brief": str(root / "brief.json")}
    profile = permissions(root, inputs, policy)
    env = {k: os.environ[k] for k in CODEX_ENV if k in os.environ}
    env["TMPDIR"] = str(root)
    return policy, profile, env


def probe_live(files, directories, *, judging=False):
    """Probe once per batch using the broadest profile that batch will use."""
    first, *others = (p.resolve(strict=True) for p in files)
    output, *dirs = (p.resolve(strict=True) for p in directories)
    args = SimpleNamespace(dry_run=False, probe=first, result_dir=output)
    with tempfile.TemporaryDirectory(prefix="p1-probe-") as tmp:
        root = Path(tmp).resolve() / "workspace"
        root.mkdir()
        public_file = "schema.json" if judging else "brief.json"
        write(root / public_file, {}, mode=0o444)
        policy, profile, env = sandbox_settings(root, judging)
        result = probe_access(args, root, profile, policy, env, public_file=public_file,
                              private_files=others, private_dirs=dirs)
        if not result["passed"]:
            raise RuntimeError(f"Codex sandbox isolation check failed: {result}")


def codex(root, prompt, model, reasoning, *, schema=None, search=False):
    """CRR's explicit read allowlist also confines reads outside the workspace."""
    judging = schema is not None
    _, profile, env = sandbox_settings(root, judging)
    args = ["codex"]
    if search and not judging:
        args.append("--search")
    args.extend(["exec", "--ephemeral", "--skip-git-repo-check", *CONFIG_FLAGS, *profile,
                 "--model", model, "-c", "model_reasoning_effort=" + json.dumps(reasoning)])
    if not search or judging:
        args.extend(["-c", 'web_search="disabled"'])
    if judging:
        write(root / "schema.json", schema)
        args.extend(["--output-schema", "schema.json", "-o", "answer.json"])
    result = execute([*args, "-"], root, prompt=prompt, env=env, timeout=900 if judging else 1800)
    if not result["passed"]:
        detail = result.get("error") or result["stderr"][-1000:]
        raise RuntimeError(f"Codex failed ({result['exit_code']}): {detail}")
    path = root / ("answer.json" if judging else "spec.json")
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Expected regular {path.name}")
    return load(path)


def validate(value, schema, path="response"):
    kind = schema["type"]
    expected = {"object": dict, "array": list, "string": str, "integer": int, "boolean": bool}
    if type(value) is not expected[kind] or ("enum" in schema and value not in schema["enum"]):
        raise ValueError(f"Invalid {path}")
    if kind == "object":
        if value.keys() != schema["properties"].keys():
            raise ValueError(f"Unexpected fields in {path}")
        for k, field in schema["properties"].items():
            validate(value[k], field, f"{path}.{k}")
    elif kind == "array":
        for i, item in enumerate(value):
            validate(item, schema["items"], f"{path}[{i}]")


def assert_blind(packet, arms=(), models=()):
    """Check the complete serialized packet, including keys, sources and requests."""
    text = re.sub(r"\\[nrt]", " ", canonical(packet).decode())
    labels = [r"\barm\s*[:=_-]\s*[a-z0-9]+\b", r"""arm["']?\s*[:=]\s*["']?[\w-]+""",
              r"\barm[-_ ]+(?:[ab]|\d+)\b", r"\barm\d+\b",
              r"planted[-_ ]fault", "rich-1", "rich-2",
              *map(re.escape, filter(None, arms))]
    unescaped = text.replace(r'\"', '"')
    if (re.search(r"(?<![a-z0-9])(?:" + "|".join(labels) + r")(?![a-z0-9])", unescaped, re.I)
            or re.search(r"(?<![a-zA-Z0-9])arm[A-Z](?![a-zA-Z0-9])", unescaped)):
        raise ValueError("Arm label in blind evidence")
    identifiers = [r"gpt(?:[- ]?\d[\w.-]*)?", r"o[134](?:-mini)?", "codex", "claude",
                   "gemini", "llama", "deepseek", "mistral", *map(re.escape, filter(None, models))]
    if re.search(r"(?<![a-z0-9])(?:" + "|".join(identifiers) + r")(?![a-z0-9])", text, re.I):
        raise ValueError("Model name in blind evidence")
    # Preserve ordinary source URLs, including those with path components.
    local = re.sub(r'https?://[^\s"\\]+', '', text, flags=re.I)
    if re.search(r'(?<![\w/])(?:/[\w.]|(?:~|\.\.?)[/\\]|[a-z]:[/\\]|\\\\\\\\)'
                 r'|(?<![\w-])jobs/|key-\d+\.json|file://|/(?:Users|home|tmp|var|private|root)/'
                 r'|(?<![\w./])(?:[\w.-]+[/\\])+(?:[\w.-]+\.[a-z][a-z0-9]*)\b', local, re.I):
        raise ValueError("Source path in blind evidence")


def blind_options(options, *specs):
    """Also reject custom provenance labels repeated inside projected prose."""
    for field, key in (("arm", "arms"), ("model", "models")):
        names = [s[field] for s in specs if isinstance(s, dict) and isinstance(s.get(field), str)]
        options[key] = (*options.get(key, ()), *names)
    return options


def ask(instruction, evidence, *, backend="codex", model=MODEL, reasoning="medium",
        arms=(), models=()):
    assert_blind(evidence, arms, (*models, model))
    schema = SCHEMAS[instruction]
    if backend == "mock":
        answer = mock_answer(instruction, evidence)
    elif backend == "codex":
        with tempfile.TemporaryDirectory(prefix="p1-") as tmp:
            prompt = "\n\n".join([PREAMBLE, instruction, json.dumps(evidence, ensure_ascii=False)])
            answer = codex(Path(tmp).resolve(), prompt, model, reasoning, schema=schema)
    else:
        raise ValueError("Unknown backend")
    validate(answer, schema)
    return answer


def evidence(situation):
    ev = situation["evaluation"]
    return dict(brief=situation["brief"], evaluation={k: ev[k] for k in EVIDENCE if k in ev})


def anonymous(spec):
    """Drop provenance, runner fields and other material outside the spec seam."""
    if not isinstance(spec, dict):
        return {}
    fields = {"idea": ("name", "does", "people", "why", "scenario", "look", "agent"),
              "verbs": ("name", "does"), "sections": ("title", "entries"),
              "entries": ("title", "body", "sources"), "visibility": ("data", "visibleTo", "condition")}

    def project(key, value):
        if key in ("people", "sources"):
            return [v for v in value if isinstance(v, str)] if isinstance(value, list) else []
        if key not in fields:
            return value if isinstance(value, str) else None
        if isinstance(value, list):
            return [project(key, v) for v in value]
        if isinstance(value, dict):
            return {k: project(k, value[k]) for k in fields[key] if k in value}
        return None

    return {k: project(k, spec[k]) for k in ("idea", "verbs", "sections", "visibility") if k in spec}


def match_packet(spec, lineup):
    def mask_for(labels):
        pattern = "|".join(map(re.escape, sorted(filter(None, labels), key=len, reverse=True)))
        return re.compile(r"(?<!\w)(?:" + pattern + r")(?!\w)", re.I)

    labels = {s[key] for s in lineup for key in ("title", "id")}
    for s in lineup:
        labels.update(p["name"] for p in s["brief"].get("people", []))
    # Candidate-dependent edits to the requests could give away the correct choice.
    public_mask = mask_for(labels)
    requests = [public_mask.sub("[…]", s["brief"]["request"]) for s in lineup]
    for path, value in strings(spec):
        if re.search(r"\.(name|title)$|\.people\[\d+\]$", path):
            labels.add(value)
    mask = mask_for(labels)

    def redact(v):
        if isinstance(v, str):
            return mask.sub("[…]", v)
        if isinstance(v, dict):
            return {k: redact(x) for k, x in v.items() if k not in ("title", "name", "people", "sources")}
        if isinstance(v, list):
            return [redact(x) for x in v]
        return v

    return dict(spec=redact(spec), requests=requests)


def judge_spec(spec, situation, situations, *, seed=42, **options):
    start = time.monotonic()
    issues = stage1(spec, situation)
    timings = {"lint": time.monotonic() - start}
    rng = random.Random(f"{seed}/{situation['id']}")
    others = [s for s in situations if s["id"] != situation["id"]]
    lineup = [situation, *rng.sample(others, 3)]
    rng.shuffle(lineup)
    start = time.monotonic()
    candidate = anonymous(spec)
    options = blind_options(options, spec)
    result = ask(RUBRIC, dict(spec=candidate, **evidence(situation)), **options)
    for key, field in (("supports_goals", "goals"), ("secrecy_checks", "mustNotSee")):
        required = situation["evaluation"].get(field, [])
        verdicts = result[key]
        if len(required) != len(verdicts) or any(
                v["index"] != i or ("who" in v and v["who"] != required[i]["who"])
                for i, v in enumerate(verdicts)):
            raise ValueError(f"Misaligned {field} verdicts")
    if not all(v["pass"] for v in result["secrecy_checks"]):
        result["respects_visibility"]["pass"] = False
    timings["rubric"] = time.monotonic() - start
    start = time.monotonic()
    match = ask(MATCH, match_packet(candidate, lineup), **options)
    picked = lineup[match["choice"]]["id"]
    result["specificity"] = {"pass": picked == situation["id"], "picked": picked,
                             "expected": situation["id"], "notes": match["reason"]}
    timings["specificity"] = time.monotonic() - start
    passed = (not issues and result["spec_score"] >= 3
              and all(result[k]["pass"] for k in (*DIMENSIONS, "specificity"))
              and all(g["pass"] for g in result["supports_goals"]))
    return dict(**result, issues=issues, passed=passed, seconds=timings,
                lineup=[s["id"] for s in lineup])


def compare_specs(a, b, situation, **options):
    options = blind_options(options, a, b)

    def vote(first, second):
        return ask(TASTE, dict(first=anonymous(first), second=anonymous(second),
                               brief=situation["brief"]), **options)
    pair = resolve_pair("A", "B", vote(a, b), vote(b, a))
    pair["winner"] = pair["winner"] or "tie"
    return pair


def mock_answer(instruction, packet):
    """Offline wiring control. Only uses the evidence available to the real pass."""
    def populated(spec):
        return any(len(body) > 25 for path, body in strings(spec) if path.endswith(".body"))

    if instruction == TASTE:
        a, b = map(populated, (packet["first"], packet["second"]))
        return dict(winner="tie" if a == b else "first" if a else "second", reason="Mock entry depth")
    spec = packet["spec"]
    if instruction == MATCH:
        words = set(re.findall(r"\w+", json.dumps(spec, ensure_ascii=False).lower()))
        scores = [len(words & set(re.findall(r"\w+", r.lower()))) for r in packet["requests"]]
        return dict(choice=scores.index(max(scores)), reason="Mock vocabulary overlap")
    ev = packet["evaluation"]
    rich = populated(spec)
    verdict = {"pass": rich, "notes": "Mock entry depth"}
    checks = [dict(index=i, **verdict) for i, _ in enumerate(ev.get("mustNotSee", []))]
    goals = [dict(index=i, who=g["who"], **verdict) for i, g in enumerate(ev.get("goals", []))]
    result = {k: verdict.copy() for k in DIMENSIONS}
    return dict(**result, supports_goals=goals, secrecy_checks=checks,
                spec_score=3 if rich else 2, defects=[] if rich else ["Empty opening"])
