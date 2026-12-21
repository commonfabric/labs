"""Run the compiled-row curriculum. See README.md for scoring and isolation."""
import argparse
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from itertools import product
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile
import threading
import time

import browser_smoke
import first_open
import gates
import live_upgrade
import model_requests
import principal_inputs
import upgrade_check
from staging import (CURRICULUM, DEFAULT_LABS, EXAMPLE_SETS, HERE,
                     assert_no_evaluation_leak, copy_pattern, files, load, load_curriculum, matches_task,
                     private_output, read, stage_workspace, write)

BUILDER_GATES = ("typecheck", "compiler", "builder_test")
BUCKETS = ("infra", *BUILDER_GATES, "goal_fail", "secrecy_fail", "evolution_fail",
           "eval_compile_error", "eval_setup_error", "unverified_host_behavior",
           "unverified_native_assertion", "unverified_evolution", "unverified_live_upgrade",
           "unverified_model_requests", "model_requests_fail", "live_upgrade_fail",
           "browser_failed", "browser_unverified", "browser_infra")


def deno_cache_dir():
    default = Path.home() / ("Library/Caches/deno" if sys.platform == "darwin" else ".cache/deno")
    return Path(os.environ.get("DENO_DIR", default)).expanduser()


def permissions(root, tools, sandbox, labs=None):
    # The legacy --sandbox workspace-write preset allows unrestricted reads.
    # Use the corresponding custom profile with an explicit read allowlist.
    access = {":minimal": "read", ":workspace_roots": "write" if sandbox == "workspace-write" else "read"}
    access.update({path: "read" for path in tools.values()})
    for name in ("docs", "spec.json", "change.json", "root.lock", "evaluation.json", "feedback.md", "deno.json"):
        if (root / name).exists():
            access[str(root / name)] = "read"
    if labs and (root / "deno.json").exists():
        labs = Path(labs).resolve()
        for rel in ("base/pattern-language", "base/js-values"):
            if (labs / rel).is_dir():
                access[str(labs / rel)] = "read"
        deno_bin = shutil.which("deno")
        if deno_bin:
            access[str(Path(deno_bin).parent)] = "read"
            access[str(Path(deno_bin).resolve().parent)] = "read"
        cache = deno_cache_dir()
        if cache.is_dir():
            access[str(cache)] = "read"
    table = ",".join(f'{json.dumps(k)}="{v}"' for k, v in access.items())
    return ["-c", 'default_permissions="crr"', "-c", "permissions.crr.filesystem={" + table + "}"]


CODEX_ENV = ("PATH", "HOME", "CODEX_HOME", "TMPDIR", "USER", "LANG", "LC_ALL", "TERM",
             "CF_BIN", "COMPILER_BIN", "OPENAI_API_KEY", "SSL_CERT_FILE")
CONFIG_FLAGS = ["--ignore-user-config", "--strict-config"]
PROBE = """
export LC_ALL=C
/bin/cat "$2" >/dev/null || exit 1
if [ "$1" = workspace-write ]; then
    file=$(/usr/bin/mktemp ./.probe.XXXXXXXX) || exit 2
    echo ok >"$file" && /bin/rm "$file" || exit 3
fi
shift 2
denied() {
    message=$("$@" 2>&1 >/dev/null) && exit 4
    case "$message" in
        *"Operation not permitted"*|*"Permission denied"*) ;;
        *) exit 5 ;;
    esac
}
while [ "$1" != "--" ]; do
    denied /bin/cat "$1"
    shift
done
shift
for dir do denied /bin/ls -A "$dir"; done
"""


def codex_env(root, tools):
    env = {k: os.environ[k] for k in CODEX_ENV if k in os.environ}
    env.update(TMPDIR=str(root), CF_BIN=tools["CF_BIN"], COMPILER_BIN=tools["COMPILER_BIN"],
               DENO_NO_UPDATE_CHECK="1", DENO_NO_REMOTE="1")
    cache = deno_cache_dir()
    if cache.is_dir():
        env["DENO_DIR"] = str(cache)
    return env


def probe_access(args, root, profile, sandbox, env, *, public_file="spec.json",
                 private_files=(), private_dirs=()):
    if not args.dry_run and not args.probe.is_file():
        raise RuntimeError("Selected curriculum file is missing")
    if not args.dry_run and not hasattr(args, "probe_flags"):
        help_result = gates.execute(["codex", "sandbox", "--help"], HERE, env=env)
        if not help_result["passed"]:
            raise RuntimeError("Cannot inspect codex sandbox options")
        args.probe_flags = [f for f in CONFIG_FLAGS if f in help_result["stdout"]]
    # The first builder runs before the evaluator directory exists. Probe
    # that exact boundary, then restore the absent directory for staging.
    sibling = root.parent / "eval"
    if sibling == root:
        sibling = root.parent / "builder"
    create = not args.dry_run and not sibling.exists()
    if create:
        sibling.mkdir()
    try:
        boundaries = {sibling, args.result_dir, *private_dirs}
        boundaries.update(p for p in root.parent.glob("*_eval") if p != root)
        return gates.execute(["codex", "sandbox", *getattr(args, "probe_flags", []), *profile,
                              "--", "/bin/sh", "-c", PROBE, "probe", sandbox, public_file,
                              HERE / "run_crr.py", args.probe, *private_files, "--",
                              *sorted(boundaries)], root, env=env, dry=args.dry_run)
    finally:
        if create:
            sibling.rmdir()


def agent(args, tools, root, prompt):
    is_eval = prompt == "eval_prompt.md"
    sandbox = "workspace-write" if is_eval else args.builder_sandbox
    profile = permissions(root, tools, sandbox, getattr(args, "labs", None))
    env = codex_env(root, tools)
    probe = probe_access(args, root, profile, sandbox, env)
    if not args.dry_run and not probe["passed"]:
        raise RuntimeError("Codex sandbox isolation check failed: " + str(probe))
    model = (getattr(args, "eval_model", None) or args.model) if is_eval else args.model
    reasoning = (getattr(args, "eval_reasoning", None) or args.reasoning) if is_eval else args.reasoning
    cmd = ["codex", "exec", "--ephemeral", "--skip-git-repo-check", "--no-subagents", *CONFIG_FLAGS,
           *profile, "--model", model, "-c",
           "model_reasoning_effort=" + json.dumps(reasoning), "-"]
    if args.dry_run:
        print(f"  {prompt} via stdin, CF_BIN={tools['CF_BIN']} COMPILER_BIN={tools['COMPILER_BIN']}")
    instructions = read(HERE / prompt)
    if is_eval and (args.prepare_browser or args.browser_smoke or args.visual_judge):
        instructions += "\n" + read(HERE / "browser_prompt.md")
    result = gates.execute(cmd, root, env=env, prompt=instructions, dry=args.dry_run)
    if not result["passed"] and not args.dry_run:
        result["infra"] = True
    usage = re.search(r"\ntokens used\s+([\d,]+)\s*\Z", result.get("stderr", ""))
    if usage:
        result["tokens_used"] = int(usage[1].replace(",", ""))
    for key in ("stdout", "stderr"):
        if key in result:
            result[key] = result[key][-3000:]
    return result


def evaluation_input(item, history):
    ev = item["evaluation"]
    data = {key: ev[key] for key in ("goals", "mustNotSee", "primitives", "surface", "notes", "agent")
            if key in ev}
    if ev.get("inspectModelRequests"):
        data["inspectModelRequests"] = True
        if matches_task(item, "t2-recipe-assistant"):
            data["recipeRequests"] = model_requests.FOCUSES
    if history:
        data["evolution"] = history
        if (ev.get("liveUpgrade") and len(history) == len(ev["changes"])
                and matches_task(item, "t2-inventory-evolution")):
            # Give only the final evaluator the four operations to map.
            data["mapInventoryVerbs"] = {
                "lend": dict(verb="lend", payload=dict(tool="$tool", borrower="$borrower", due="$due")),
                "return": dict(verb="takeReturn", payload=dict(tool="$tool")),
                "shelf": dict(verb="setShelf", payload=dict(toolNumber="$tool", code="$code")),
                "note": dict(verb="returnWithNote", payload=dict(toolNumber="$tool", note="$note")),
            }
        keeps = history[-1]["keeps"]
        data["keeps"] = keeps if isinstance(keeps, list) else ([keeps] if keeps else [])
    return data


def gap_kind(gap):
    reason = gap.get("reason") if isinstance(gap, dict) else gap
    if not isinstance(reason, str) or not reason.strip():
        return None
    if isinstance(gap, dict) and "index" in gap and (type(gap["index"]) is not int or gap["index"] < 0):
        return None
    if isinstance(gap, dict) and "kind" in gap:
        if gap["kind"] in ("native", "host"):
            return gap["kind"]
    elif re.search(r"\b(host|browser|audio|audible|waveforms?|animations?|playback)\b", reason, re.I):
        return "host"  # Legacy free-text host notes.
    return None


def eval_failures(result, evidence, notes):
    if result["infra"]:
        return ["infra"]
    if result["kind"] == "CompileFailed":
        return ["eval_compile_error"]
    failures = set()
    step = len(evidence.get("evolution", []))
    required = {f"goal_{i}_" for i in range(len(evidence.get("goals", [])))}
    required.update(f"secrecy_{i}_{variant}" for i in range(len(evidence.get("mustNotSee", [])))
                    for variant in ("a", "b"))
    if step:
        required.add(f"change_{step}_")
        required.update(f"keeps_{step}_{i}_" for i in range(len(evidence["keeps"])))
    names, covered = set(), set()
    for test in result["tests"]:
        name = test["name"]
        match = re.fullmatch(r"(goal_\d+_|change_\d+_|keeps_\d+_\d+_)\w+|(secrecy_\d+_[ab])", name)
        key = (match[1] or match[2]) if match else None
        reserved = name.startswith(("goal_", "secrecy_", "change_", "keeps_"))
        if not name.strip() or name in names or (reserved and key not in required):
            failures.add("eval_compile_error")
            continue
        names.add(name)
        if key:
            covered.add(key)
        if not test["passed"]:
            if test["failure"]["step"] == "setup":
                failures.add("eval_setup_error")
            elif name.startswith("secrecy_"):
                failures.add("secrecy_fail")
            elif name.startswith("goal_") or not step:
                failures.add("goal_fail")
            else:
                failures.add("evolution_fail")
    result["missing"] = sorted(required - covered)
    gaps = notes.get("unexpressible") if isinstance(notes, dict) else None
    if (result["missing"] or not isinstance(gaps, list)
            or not isinstance(notes.get("nativeFellBackToGuest"), bool)):
        failures.add("eval_compile_error")
    elif gaps and "eval_compile_error" not in failures:
        kinds = {gap_kind(gap) for gap in gaps}
        if None in kinds:
            failures.add("eval_compile_error")
        else:
            if "host" in kinds:
                failures.add("unverified_host_behavior")
            if "native" in kinds:
                failures.add("unverified_native_assertion")
    return sorted(failures)


def validate_tests(inspection, evidence):
    errors = inspection["errors"].copy()
    tests = {t["name"]: t for t in inspection["tests"]}
    if len(tests) != len(inspection["tests"]):
        errors.append("Duplicate evaluator test name")
    for i in range(len(evidence.get("mustNotSee", []))):
        a, b = (tests.get(f"secrecy_{i}_{v}") for v in ("a", "b"))
        if not a or not b or a["body"] == b["body"]:
            errors.append(f"secrecy_{i} requires distinct _a and _b cases")
    history = evidence.get("evolution", [])
    if history and history[-1]["action"] == "state":
        for name, test in tests.items():
            if name.startswith(("change_", "keeps_")):
                actor = history[-1]["from"]
                if actor not in test["replayActors"]:
                    errors.append(f"{name}: replay an action by {actor} and observe its result")
    return errors


def snapshot(root):
    return {str(rel): (root / rel).read_bytes() for rel in files(root)}


def repair_feedback(typecheck, compiler, builder_test):
    """Allowlist local diagnostics only. Never serialize a phase or report wholesale."""
    lines = ["# Failed local checks"]
    for name, result in zip(BUILDER_GATES, (typecheck, compiler, builder_test)):
        if result["passed"]:
            continue
        lines.extend(["", "## " + name])
        if result.get("error"):
            lines.append(result["error"])
        if name == "typecheck":
            lines.extend(result[k] for k in ("stderr", "stdout") if result.get(k))
        for diagnostic in result.get("diagnostics", []):
            lines.append(json.dumps(diagnostic, ensure_ascii=False))
    for test in builder_test.get("tests", []):
        if not test["passed"]:
            lines.append(json.dumps(dict(test=test["name"], failure=test["failure"]), ensure_ascii=False))
    return "\n".join(lines) + "\n"


class IncompatibleChange(ValueError):
    pass


def active_count(section):
    return len(section.get("active", {})) + sum(
        active_count(v) for k, v in section.items() if k != "active" and isinstance(v, dict))


def evolution_steps(item):
    evaluation = item["evaluation"]
    # The inventory's two schema requests add shelf codes and return notes.
    require = item["id"] == "t2-inventory-evolution" or bool(
        re.search(r"new (?:locked )?declarations", evaluation.get("notes") or "", re.I))
    return [dict(step=i, request={key: change[key] for key in ("from", "text")},
                 expected=change["expect"], status="skipped", passed=False,
                 requires_new_declarations=change["expect"] == "source" and
                 (require or change.get("requires_new_declarations") is True))
            for i, change in enumerate(evaluation.get("changes", []), 1)]


def requirements(item):
    ev = item["evaluation"]
    return dict(changes=ev.get("changes", []), liveUpgrade=ev.get("liveUpgrade"),
                inspectModelRequests=ev.get("inspectModelRequests", False))


def evidence_status(report, phase):
    result = report["phases"].get(phase, {})
    if result.get("infra"):
        return "infra"
    if result.get("status") == "verified" and result.get("passed") is True:
        return "verified"
    return "failed" if result.get("status") == "failed" else "unverified"


def required_checks(report):
    if report.get("evaluator"):
        if report["requirements"]["liveUpgrade"]:
            yield "live_upgrade"
        if report["requirements"]["inspectModelRequests"]:
            yield "model_requests"


def finish_report(report):
    """Score missing evidence after replay so a later obligation cannot block an earlier step."""
    gaps = set()
    if report["evaluator"]:
        required = report["requirements"]
        if required["changes"]:
            steps = report["evolution"]
            if not report.get("evolution_mode"):
                report["evolution_status"] = "disabled"
            elif len(steps) == len(required["changes"]) and all(s["passed"] for s in steps):
                report["evolution_status"] = "replayed"
            else:
                report["evolution_status"] = "incomplete"
            if report["evolution_status"] != "replayed":
                gaps.add("unverified_evolution")
        for phase in required_checks(report):
            status = evidence_status(report, phase)
            if status == "failed":
                gaps.add(phase + "_fail")
            elif status != "verified":
                gaps.add("unverified_" + phase)
                if status == "infra":
                    gaps.add("infra")
    report["failures"] = sorted(set(report["failures"]) | gaps)
    report["passed"] = not report["failures"]


def verify_change(change, decision, before, after):
    action = decision.get("action")
    if action not in ("source", "state", "nothing") or action != change["expect"]:
        raise IncompatibleChange(f"Expected {change['expect']}, got {action}")
    if not isinstance(decision.get("summary"), str) or not decision["summary"].strip():
        raise IncompatibleChange("Missing action summary")
    if action == "state" and len(decision["summary"].split()) < 3:
        raise IncompatibleChange("Describe the actor, action and payload")
    if before["root.lock"] != after.get("root.lock"):
        raise IncompatibleChange("Agent modified root.lock")
    if action != "source":
        if before != after:
            raise IncompatibleChange("Unexpected edit on state/nothing step")
        return "check-lock"
    if before.get("main.tsx") == after.get("main.tsx") or "main.tsx" not in after:
        raise IncompatibleChange("Source step must update main.tsx")
    return "lock"


def stable_ids(old, new):
    return old["lineage"] == new["lineage"] and stable_sections(old, new)


def stable_sections(old, new):
    return old.get("active", {}).items() <= new.get("active", {}).items() and all(
        stable_sections(v, new.get(k, {})) for k, v in old.items() if isinstance(v, dict) and k != "active")


class Attempt:
    def __init__(self, args, tools, item, repeat, work, output):
        self.args, self.tools, self.item = args, tools, item
        self.work, self.output = work, output
        self.dry = args.dry_run
        self.report = dict(id=item["id"], tier=item["tier"], repeat=repeat, seed=args.seed,
                           phases={}, failures=[], evolution=[], guests=[], evaluator=args.evaluate,
                           builder_iterations=[], max_builder_iters=args.max_builder_iters,
                           prompt=str(args.prompt or HERE / "prompt.md"), examples=args.examples,
                           model=args.model, reasoning=args.reasoning,
                           eval_model=args.eval_model or args.model,
                           eval_reasoning=args.eval_reasoning or args.reasoning,
                           primitives=item["evaluation"].get("primitives", []))
        if args.evaluate:
            self.report["requirements"] = requirements(item)
            for phase in required_checks(self.report):
                task = "t2-inventory-evolution" if phase == "live_upgrade" else "t2-recipe-assistant"
                if not matches_task(item, task):
                    self.report["phases"][phase] = dict(status="unverified", passed=False,
                                                        reason="unsupported_requirements", seconds=0)
        if args.run_evolution:
            mode = "replay_and_live" if matches_task(item, "t2-inventory-evolution") else "replay_only"
            self.report.update(evolution_mode=mode, evolution=evolution_steps(item))
        self.history = []
        self.plan = None

    def record(self, name, result, bucket=None):
        self.report["phases"][name] = result
        if not self.dry and not result["passed"]:
            if result.get("infra"):
                self.report["failures"].append("infra")
            elif bucket:
                self.report["failures"].append(bucket)
            return False
        return True

    def invoke(self, name, root, prompt):
        result = agent(self.args, self.tools, root, prompt)
        list(files(root))  # reject links before reading or copying agent output
        return self.record(name, result)

    def check_lock(self, root, name, *, precheck=False):
        lock = root / "root.lock"
        before = None if self.dry else lock.read_bytes()
        result = gates.run_compile(root, self.tools["COMPILER_BIN"], "check-lock", dry=self.dry)
        self.record(name, result)
        if not self.dry:
            result["lock_unchanged"] = lock.is_file() and lock.read_bytes() == before
            if not result["lock_unchanged"]:
                raise IncompatibleChange("Read-only lock check modified root.lock")
            if not result["passed"] and not result["infra"]:
                diagnostics = result["diagnostics"]
                expected = (precheck and len(diagnostics) == 1 and diagnostics[0]["rule"] == "PLAN-11"
                            and re.fullmatch(r"lock differs by ([1-9]\d*) additions and 0 retirements",
                                             diagnostics[0]["message"]))
                if expected:
                    result["expected_additions"] = int(expected[1])
                else:
                    self.report["failures"].append("compiler")
        return result

    def reconcile(self, root, prefix, step):
        lock = root / "root.lock"
        previous = None if self.dry else lock.read_bytes()
        probe = self.check_lock(root, prefix + "precheck", precheck=True)
        if not self.dry and not probe["passed"] and not probe.get("expected_additions"):
            return None
        compiled = gates.run_compile(root, self.tools["COMPILER_BIN"], "lock", dry=self.dry)
        if not self.record(prefix + "compiler", compiled, "compiler"):
            return None
        if not self.dry:
            current = lock.read_bytes()
            old, new = json.loads(previous), json.loads(current)
            added = active_count(new) - active_count(old)
            step.update(lock_changed=current != previous, added_declarations=added,
                        plan_changed=self.plan != compiled["planHash"])
            if not stable_ids(old, new):
                raise IncompatibleChange("Changed lineage or existing active IDs")
            if step["requires_new_declarations"] and (added <= 0 or probe["passed"]):
                raise IncompatibleChange("Expected PLAN-11 rejection and new declarations")
            if added != probe.get("expected_additions", 0) or step["lock_changed"] != (added > 0):
                raise IncompatibleChange("Reconciled lock disagrees with precheck")
            if not step["plan_changed"]:
                raise IncompatibleChange("Source edit left the compiled plan unchanged")
        replay = self.check_lock(root, prefix + "recheck")
        if not self.dry:
            if not replay["passed"]:
                return None
            if replay["planHash"] != compiled["planHash"]:
                raise IncompatibleChange("Unstable replay plan")
        return compiled

    def gates(self, root, prefix="", mode="init-lock", step=None, *, builder=False):
        check = gates.run_typecheck(root, self.args.labs, dry=self.dry)
        self.record(prefix + "typecheck", check, "typecheck")
        if not self.dry:
            guest = gates.guest_info(root, self.item["evaluation"].get("surface"), check.get("guest"))
            self.report["guests"].append(dict(phase=prefix + "compiler", **guest))
        if mode == "lock":
            compiled = self.reconcile(root, prefix, step)
            if compiled is None:
                return False
        elif mode == "check-lock":
            compiled = self.check_lock(root, prefix + "compiler")
            if not self.dry:
                step["lock_changed"] = not compiled["lock_unchanged"]
                if compiled["passed"] and self.plan != compiled["planHash"]:
                    raise IncompatibleChange("Plan changed without source edit")
        else:
            if not self.dry and not (root / "main.tsx").is_file():
                # The CLI reports a missing entry like an infrastructure I/O failure.
                compiled = dict(passed=False, infra=False, seconds=0, diagnostics=[], error="Missing main.tsx")
            else:
                compiled = gates.run_compile(root, self.tools["COMPILER_BIN"], mode, dry=self.dry)
            self.record(prefix + "compiler", compiled, "compiler")
        if compiled["passed"]:
            self.plan = compiled["planHash"]
        tests = gates.run_cf_test(root, self.tools["CF_BIN"], self.args.seed, dry=self.dry)
        if builder and not self.dry and not (root / "main.test.tsx").is_file():
            tests.update(passed=False, error="Missing main.test.tsx")
        self.record(prefix + "builder_test", tests, "builder_test")
        return self.dry or compiled["passed"]

    def evaluate(self, pattern, prefix=""):
        root = self.work / (prefix + "eval")
        stage_workspace(root, self.item, self.args.labs, examples=self.args.examples)
        copy_pattern(pattern, root, tests=False)
        evidence = evaluation_input(self.item, self.history)
        if not self.dry:
            write(root / "evaluation.json", evidence, mode=0o444)
        if not self.invoke(prefix + "evaluator", root, "eval_prompt.md"):
            return
        # Execute only the submitted test against a pristine source copy.
        suite = self.work / (prefix + "suite")
        suite.mkdir()
        copy_pattern(pattern, suite, tests=False)
        notes = None
        if not self.dry:
            try:
                notes = load(root / "eval_notes.json")
            except (OSError, ValueError):
                pass
            test = root / "eval.test.tsx"
            if test.is_file():
                shutil.copyfile(test, suite / test.name)
                shutil.copyfile(test, self.output / (prefix + test.name))
                inspection = gates.inspect_source(suite, evaluate=True)
                errors = validate_tests(inspection, evidence)
            else:
                errors = ["Missing eval.test.tsx"]
            if errors:
                result = dict(passed=False, infra=False, seconds=0, notes=notes, errors=errors,
                              failures=["eval_compile_error"])
                self.record(prefix + "eval_test", result, "eval_compile_error")
                return
        # Inspect the exact tests scored below. Keep their private stores out
        # of the submission and delete them even with --keep-workspaces.
        with tempfile.TemporaryDirectory(dir=self.work) as tmp:
            stores = Path(tmp) if "recipeRequests" in evidence else None
            result = gates.run_cf_test(suite, self.tools["CF_BIN"], self.args.seed,
                                       "eval.test.tsx", dry=self.dry, store_dir=stores)
            result["notes"] = notes
            if stores and not self.dry and not result["infra"] and result["kind"] != "CompileFailed":
                self.record("model_requests", model_requests.check(self.item, stores, result))
                for test in result["tests"]:
                    test.pop("store", None)
        self.record(prefix + "eval_test", result)
        if not self.dry:
            failures = eval_failures(result, evidence, notes)
            if (not result["infra"] and result["kind"] != "CompileFailed" and
                    sorted(t["name"] for t in inspection["tests"]) != sorted(t["name"] for t in result["tests"])):
                failures = ["infra"]
                result.update(infra=True, error="Native results disagree with evaluator exports")
            result["failures"] = failures
            result["passed"] = not failures
            self.report["failures"].extend(failures)

    def evolve(self, pattern, step, change):
        start = len(self.report["failures"])
        candidate = pattern
        try:
            candidate = self.apply_change(pattern, step, change)
        except IncompatibleChange as exc:
            step["error"] = str(exc)
            self.report["failures"].append("evolution_fail")
        except (OSError, RuntimeError, ValueError, TypeError, KeyError, AssertionError) as exc:
            if self.dry:
                raise
            step["error"] = str(exc)
            self.report["failures"].append("infra")
        failures = set(self.report["failures"][start:])
        if failures.intersection({"typecheck", "compiler", "builder_test", "goal_fail", "secrecy_fail"}):
            failures.add("evolution_fail")
            self.report["failures"].append("evolution_fail")
        step.update(failures=sorted(failures), passed=not failures, status="failed" if failures else "passed")
        return pattern if failures else candidate

    def apply_change(self, pattern, step, change):
        prefix = f"step{step['step']}_"
        root = self.work / (prefix + "agent")
        stage_workspace(root, self.item, self.args.labs, examples=self.args.examples)
        copy_pattern(pattern, root)
        if not self.dry:
            shutil.copyfile(pattern / "root.lock", root / "root.lock")
            # Scan all staged files before exposing the single intended request.
            assert_no_evaluation_leak(root, self.item)
            write(root / "change.json", step["request"], mode=0o444)
        before = snapshot(root)
        if not self.invoke(prefix + "evolution", root, "evolution_prompt.md"):
            return pattern
        if self.dry:
            mode = "lock" if change["expect"] == "source" else "check-lock"
        else:
            decision = load(root / "change_action.json")
            if not isinstance(decision, dict):
                raise ValueError("Expected JSON object in change_action.json")
            step["decision"] = decision
            after = snapshot(root)
            after.pop("change_action.json")
            mode = verify_change(change, decision, before, after)
            self.history.append(dict(**step["request"], action=decision["action"], summary=decision["summary"],
                                     keeps=change.get("keeps", [])))
        candidate = self.work / (prefix + "pattern")
        candidate.mkdir()
        copy_pattern(root, candidate)
        if not self.dry:
            shutil.copyfile(pattern / "root.lock", candidate / "root.lock")
        previous_plan = self.plan
        if self.gates(candidate, prefix, mode, step):
            if mode == "lock":
                result = upgrade_check.check(self.tools["CF_BIN"], pattern, candidate,
                                             previous_plan, self.plan, dry=self.dry)
                if not self.record(prefix + "upgrade", result, "evolution_fail"):
                    return pattern
            self.evaluate(candidate, prefix)
        return candidate

    def prepare_repair(self, builder, previous):
        phases = self.report["phases"]
        text = repair_feedback(*(phases[name] for name in BUILDER_GATES))
        # Replace the entry without following links or opening a read-only file for writing.
        feedback = builder / "feedback.md"
        feedback.unlink(missing_ok=True)
        with feedback.open("x", encoding="utf-8") as stream:
            stream.write(text)
        feedback.chmod(0o444)
        assert_no_evaluation_leak(builder, self.item)

        # Keep the final phases at their original keys for downstream consumers.
        for name in ("builder", *BUILDER_GATES):
            phases[f"iter{previous}_{name}"] = phases.pop(name)
        prior_guest = self.report["guests"].pop()
        prior_guest["phase"] = f"iter{previous}_compiler"
        self.report.setdefault("guest_history", []).append(prior_guest)

    def build(self, builder, pattern):
        phases = self.report["phases"]
        iterations = self.report["builder_iterations"]
        for number in range(1, self.args.max_builder_iters + 1):
            if number > 1:
                self.prepare_repair(builder, number - 1)
            prompt = (self.args.prompt or "prompt.md") if number == 1 else "repair_prompt.md"
            self.plan = None
            try:
                invoked = self.invoke("builder", builder, prompt)
            except Exception:
                iterations.append(dict(iter=number, builder_seconds=0,
                                       typecheck_passed=None, compiler_passed=None, builder_test_passed=None,
                                       compiler_rules=[], failed_gates=["infra"]))
                raise
            if not invoked:
                iterations.append(dict(iter=number, builder_seconds=phases["builder"]["seconds"],
                                       typecheck_passed=None, compiler_passed=None, builder_test_passed=None,
                                       compiler_rules=[], failed_gates=["infra"]))
                return None

            root = self.work / f"pattern_iter_{number}"
            root.mkdir()
            copy_pattern(builder, root)
            start = len(self.report["failures"])
            compiled = self.gates(root, builder=True)
            # A relative link keeps the latest snapshot (including its lock) available
            # under the original path without merging files across iterations.
            pattern.unlink(missing_ok=True)
            pattern.symlink_to(root.name, target_is_directory=True)
            if self.dry:
                return True  # The command plan assumes first-shot success.
            failed = [key for key in BUILDER_GATES if not phases[key]["passed"]]
            rules = sorted({d["rule"] for d in phases["compiler"].get("diagnostics", []) if d.get("rule")})
            iterations.append(dict(iter=number, builder_seconds=phases["builder"]["seconds"],
                                   **{key + "_passed": phases[key]["passed"] for key in BUILDER_GATES},
                                   compiler_rules=rules, failed_gates=failed))
            if "infra" in self.report["failures"]:
                return None
            if not failed or number == self.args.max_builder_iters:
                return compiled
            # Only this iteration's deterministic failures are provisional.
            del self.report["failures"][start:]

    def run(self):
        start = time.monotonic()
        builder = self.work / "builder"
        stage_workspace(builder, self.item, self.args.labs, examples=self.args.examples)
        pattern = self.work / "pattern"
        if self.args.existing_pattern:
            pattern.mkdir()
            copy_pattern(self.args.existing_pattern, pattern)
        self.report["staging_seconds"] = round(time.monotonic() - start, 4)
        compiled = self.gates(pattern) if self.args.existing_pattern else self.build(builder, pattern)
        if compiled is None:
            return
        if not self.dry:
            shutil.copytree(pattern, self.output / "pattern", ignore=shutil.ignore_patterns("root.lock"))
            if compiled:
                shutil.copyfile(pattern / "root.lock", self.output / "pattern/root.lock")
        if compiled and self.args.evaluate:
            self.evaluate(pattern)
        if self.args.run_evolution and not self.report["failures"]:
            revisions = [(pattern, self.plan)]
            for step, change in zip(self.report["evolution"], self.item["evaluation"]["changes"]):
                pattern = self.evolve(pattern, step, change)
                if not step["passed"]:
                    break
                if change["expect"] == "source":
                    revisions.append((pattern, self.plan))
            else:
                if self.report["evolution_mode"] == "replay_and_live" and not self.dry:
                    final = self.report["phases"][f"step{len(self.history)}_eval_test"]
                    notes = final.get("notes")
                    adapter = notes.get("liveUpgrade") if isinstance(notes, dict) else None
                    assets = self.args.row_assets or self.args.labs / "runtime/core/target/row-assets"
                    # Keep the exact sources and locks needed to reproduce the
                    # trial. The initial and final plans already have copies.
                    for revision, (source, _) in enumerate(revisions[1:-1], 2):
                        shutil.copytree(source, self.output / f"revision_{revision}")
                    checked = live_upgrade.check(self.tools["CF_BIN"], assets.resolve(),
                                                 self.item, revisions, adapter)
                    self.record("live_upgrade", checked)
        if not self.dry and pattern != self.work / "pattern":
            shutil.copytree(pattern, self.output / "evolved")


def summarize(reports):
    def rates(key):
        groups = defaultdict(list)
        for r in reports:
            groups[str(r[key])].append(r["passed"])
        return {k: dict(passed=sum(v), total=len(v), rate=sum(v) / len(v))
                for k, v in sorted(groups.items())}

    counts = Counter(dict.fromkeys(BUCKETS, 0))
    rules, times, guests = Counter(), Counter(), []
    first_shot = final = repaired = total_iters = 0
    recovery = defaultdict(lambda: dict(hit=0, recovered=0))
    for report in reports:
        iterations = report.get("builder_iterations", [])
        if iterations:
            total_iters += len(iterations)
            first_ok = not iterations[0]["failed_gates"]
            last_ok = not iterations[-1]["failed_gates"]
            first_shot += first_ok
            final += last_ok
            repaired += not first_ok and last_ok
            earlier = {rule for row in iterations[:-1] for rule in row["compiler_rules"]}
            last = iterations[-1]
            # A missing entry or interrupted compiler gives no evidence of recovery.
            compiler = report["phases"].get("compiler", {})
            observed = not compiler.get("infra") and (last["compiler_passed"] or bool(last["compiler_rules"]))
            for rule in earlier:
                recovery[rule]["hit"] += 1
                if observed and rule not in last["compiler_rules"]:
                    recovery[rule]["recovered"] += 1
        counts.update(set(report["failures"]))
        times["staging"] += report.get("staging_seconds", 0)
        for phase, result in report["phases"].items():
            times[phase] += result["seconds"]
            rules.update(d["rule"] for d in result.get("diagnostics", []) if d.get("rule"))
        guests.extend(dict(id=report["id"], repeat=report["repeat"], **g) for g in report["guests"])
    config = reports[0] if reports else {}
    return dict(total=len(reports), passed=sum(r["passed"] for r in reports),
                max_builder_iters=config.get("max_builder_iters", 1),
                prompt=config.get("prompt", str(HERE / "prompt.md")),
                examples=config.get("examples", "full"),
                first_shot_gates_passed=first_shot, final_gates_passed=final,
                repaired_runs=repaired, avg_builder_iters=total_iters / len(reports) if reports else 0,
                diagnostic_recovery=dict(sorted(recovery.items())),
                evolution_status=dict(Counter(r["evolution_status"] for r in reports if "evolution_status" in r)),
                tiers=rates("tier"), specs=rates("id"), failures=dict(counts),
                rules=dict(rules), guests=guests,
                seconds={k: round(v, 4) for k, v in times.items()})


def include_browser(reports, smoke, *, visual):
    """Join one browser verdict per attempt without discarding native gaps."""
    indexed = {}
    expected = {(r["id"], str(r["repeat"])) for r in reports}
    for item in smoke["items"]:
        key = (item["id"], str(item["repeat"]))
        if key not in expected or key in indexed:
            raise ValueError(f"Unexpected or duplicate browser result for {key}")
        indexed[key] = item
    combined = []
    checks = ["render_status", "interaction_status"]
    if visual:
        checks.append("visual_status")
    for r in reports:
        item = indexed.get((r["id"], str(r["repeat"])), {})
        states = [item.get(k) for k in checks]
        if principal_inputs.recorded(item) == "infra":
            states.append("infra")
        if opening := first_open.recorded(item):
            states.append(opening)
        # A rejected build cannot reach the browser. Preserve its own failure.
        if not r["phases"].get("compiler", {}).get("passed"):
            status = "skipped"
        elif "failed" in states:
            status = "failed"
        elif any(v not in ("verified", "unverified") for v in states):
            status = "infra"
        elif "unverified" in states:
            status = "unverified"
        else:
            status = "verified"
        failures = list(r["failures"])
        if status not in ("verified", "skipped"):
            failures.append("browser_" + status)
        combined.append(dict(r, native_passed=r["passed"], browser_status=status,
                             passed=r["passed"] and status == "verified", failures=failures))
    return combined


def evaluation_summary(reports, args, smoke=None, gallery=None):
    """Report builder gates, independent checks and requested browser evidence separately."""
    if smoke is not None:
        reports = include_browser(reports, smoke, visual=args.visual_judge)
    summary = summarize(reports)
    summary.update(evaluator=args.evaluate, evolution=args.run_evolution,
                   model=args.model, reasoning=args.reasoning,
                   eval_model=args.eval_model or args.model,
                   eval_reasoning=args.eval_reasoning or args.reasoning,
                   seed=args.seed, labs=str(args.labs))
    if args.prepare_browser and smoke is None:
        summary["browser_pending"] = True
    if args.run_evolution:
        modes = {r.get("evolution_mode", "replay_only") for r in reports}
        summary["evolution_mode"] = "mixed" if len(modes) > 1 else next(iter(modes), "replay_only")
    evidence = defaultdict(Counter)
    for report in reports:
        for phase in required_checks(report):
            evidence[phase][evidence_status(report, phase)] += 1
    summary["evidence"] = dict(evidence)
    if smoke is not None:
        summary["browser_smoke"] = smoke
        summary["native_passed"] = sum(r["native_passed"] for r in reports)
        summary["browser_verdicts"] = dict(Counter(r["browser_status"] for r in reports))
        summary["verdicts"] = [{k: r[k] for k in ("id", "repeat", "native_passed",
                               "browser_status", "passed", "failures")} for r in reports]
        if gallery is not None:
            summary["gallery"] = str(gallery)
    return summary


def markdown(summary):
    lines = ["# Compiled-row evaluation", "",
             f"{summary['passed']} of {summary['total']} runs passed the selected checks.",
             f"Independent evaluation enabled — {summary['evaluator']}. Evolution enabled — {summary['evolution']}."]
    if summary["evolution"]:
        lines.append(f"Evolution mode is {summary['evolution_mode']}.")
    for phase, counts in summary["evidence"].items():
        for status, count in sorted(counts.items()):
            lines.append(f"{phase.replace('_', ' ').capitalize()} {status} — {count}.")
    for status, count in summary["evolution_status"].items():
        lines.append(f"Required change sequences {status} — {count}.")
    if summary.get("browser_pending"):
        lines.append("Browser checks are pending. These results cover native checks only.")
    if "browser_verdicts" in summary:
        lines.extend(["", "## Browser checks", "",
                      f"Before browser checks, {summary['native_passed']} runs passed the selected native checks.",
                      "", "| Browser outcome | Runs |", "| --- | ---: |"])
        for status in ("verified", "failed", "unverified", "infra", "skipped"):
            lines.append(f"| {status} | {summary['browser_verdicts'].get(status, 0)} |")
        lines.extend(["", "| Spec | Repeat | Native | Browser | Combined |", "| --- | ---: | --- | --- | --- |"])
        for row in summary["verdicts"]:
            lines.append(f"| {row['id']} | {row['repeat']} | {'pass' if row['native_passed'] else 'incomplete'} "
                         f"| {row['browser_status']} | {'pass' if row['passed'] else 'incomplete'} |")
    lines.extend(["", "## Builder iterations", "",
                  f"- Prompt — `{summary['prompt']}`",
                  f"- Examples — `{summary['examples']}`",
                  f"- Maximum iterations — {summary['max_builder_iters']}",
                  f"- Average iterations per run — {summary['avg_builder_iters']:.2f}",
                  f"- Passed all three gates on the first attempt — {summary['first_shot_gates_passed']}",
                  f"- Passed all three gates on the final attempt — {summary['final_gates_passed']}",
                  f"- Repaired runs — {summary['repaired_runs']}",
                  "", "## Diagnostic recovery", "",
                  "| Compiler rule | Runs hit before final | Runs recovered |", "|---|---:|---:|"])
    for rule, counts in summary["diagnostic_recovery"].items():
        lines.append(f"| {rule} | {counts['hit']} | {counts['recovered']} |")
    for key in ("tiers", "specs"):
        lines.extend(["", f"## {key.title()}", "", "| Group | Passed | Rate |", "|---|---:|---:|"])
        for name, rate in summary[key].items():
            lines.append(f"| {name} | {rate['passed']}/{rate['total']} | {rate['rate']:.1%} |")
    for key, label in (("failures", "Runs by failure"), ("rules", "Diagnostic counts"),
                       ("seconds", "Total seconds by phase")):
        lines.extend(["", "## " + label, ""])
        lines.extend([f"- {k} — {v}" for k, v in summary[key].items()] or ["None"])
    lines.extend(["", "## Surfaces", ""])
    for guest in summary["guests"]:
        lines.append(f"- {guest['id']} run {guest['repeat']} {guest['phase']} — "
                     f"expected {guest['expected']}, observed {guest['actual']} "
                     f"{json.dumps(guest['guest_fallback'], ensure_ascii=False) if guest['guest_fallback'] else ''}")
    return "\n".join(lines) + "\n"


def options(argv):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--labs", type=Path, default=DEFAULT_LABS)
    p.add_argument("--curriculum", type=Path)
    p.add_argument("--examples", choices=tuple(EXAMPLE_SETS), default="full",
                   help="Stage all available references, just counter and guest-counter, or guides only")
    p.add_argument("--tier", type=int, choices=(1, 2, 3))
    p.add_argument("--id")
    p.add_argument("--skip-spec-check", action="store_true")
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--existing-pattern", type=Path)
    p.add_argument("--max-builder-iters", type=int, default=1,
                   help="Maximum builder turns, including the initial generation (default 1)")
    p.add_argument("--prompt", type=Path, help="Override the first builder prompt (default prompt.md)")
    p.add_argument("--backend", choices=["codex"], default="codex")
    p.add_argument("--model", default="gpt-6.3-astra")
    p.add_argument("--reasoning", default="high")
    p.add_argument("--eval-model")
    p.add_argument("--eval-reasoning")
    p.add_argument("--builder-sandbox", choices=("workspace-write", "read-only"), default="workspace-write")
    p.add_argument("--seed", type=int, default=42)
    p.add_argument("--repeats", type=int, default=1)
    p.add_argument("--jobs", type=int, default=1, help="Maximum concurrent attempts (default 1)")
    p.add_argument("--out", type=Path)
    p.add_argument("--keep-workspaces", action="store_true")
    group = p.add_mutually_exclusive_group()
    group.add_argument("--with-evaluator", dest="evaluate", action="store_true", default=None)
    group.add_argument("--skip-evaluator", dest="evaluate", action="store_false")
    p.add_argument("--run-evolution", action=argparse.BooleanOptionalAction)
    p.add_argument("--prepare-browser", action="store_true",
                   help="Ask the evaluator for an interaction probe for a separate browser run")
    p.add_argument("--browser-smoke", action="store_true",
                   help="Run headless-Chrome smoke + desktop/mobile screenshots and build gallery.html")
    p.add_argument("--visual-judge", action="store_true",
                   help="Run multimodal visual/UX judge on captured screenshots (implies --browser-smoke)")
    p.add_argument("--row-assets", type=Path,
                   help="Prebuilt row shell assets directory for browser smoke and live inventory checks")
    args = p.parse_args(argv)
    if args.jobs < 1:
        p.error("--jobs must be at least 1")
    if args.max_builder_iters < 1:
        p.error("--max-builder-iters must be at least 1")
    if args.prompt:
        args.prompt = args.prompt.expanduser().resolve()
        if not args.prompt.is_file():
            p.error("--prompt must point to a file")
    args.labs = args.labs.resolve()
    args.curriculum = (args.curriculum or args.labs / CURRICULUM).resolve()
    if args.evaluate is None:
        args.evaluate = not args.existing_pattern or bool(args.run_evolution)
    if args.prepare_browser and not args.evaluate:
        p.error("--prepare-browser needs independent evaluation")
    if args.run_evolution is None:
        args.run_evolution = args.evaluate
    if args.run_evolution and not args.evaluate:
        p.error("Evolution needs independent keeps tests. Use --with-evaluator.")
    if args.repeats < 1 or not 0 <= args.seed < 2**64:
        p.error("Use a positive repeat count and a uint64 seed")
    if args.existing_pattern and not args.existing_pattern.is_dir():
        p.error("Existing pattern must be a directory")
    if args.out:
        if args.out.is_symlink():
            p.error("Choose an output directory that is not a symlink")
        args.out = args.out.resolve()
        for protected in (args.labs, DEFAULT_LABS):
            if args.out.is_relative_to(protected.resolve()):
                p.error("Choose an output directory outside Labs")
        if args.existing_pattern and args.out.is_relative_to(args.existing_pattern.resolve()):
            p.error("Keep output outside the input pattern")
        if args.out.exists() and any(args.out.iterdir()):
            p.error("Choose a new or empty output directory")
    return args


def main(argv=None):
    args = options(argv)
    if args.dry_run and not args.existing_pattern and args.max_builder_iters > 1:
        print(f"Up to {args.max_builder_iters} builder turns with repair_prompt.md after local failures. "
              "Showing first-shot success path.")
    paths = {}
    items = load_curriculum(args.curriculum, args.tier, args.id, args.skip_spec_check, paths=paths)
    if args.existing_pattern and len(items) != 1:
        raise ValueError("Select one curriculum item with --id or --curriculum FILE")
    with tempfile.TemporaryDirectory(prefix="crr-") as tmp:
        scratch = Path(tmp).resolve()
        output = args.out or (scratch / "dry" if args.dry_run and not args.keep_workspaces
                              else Path(tempfile.mkdtemp(prefix="crr-results-")).resolve())
        if not args.dry_run or args.keep_workspaces:
            private_output(output)
            print(output)
        try:
            tools = gates.binaries(args.labs, scratch / "target", args.dry_run)
            tool_error = None
        except RuntimeError as exc:
            tools, tool_error = {}, str(exc)
        parallel = args.jobs > 1 and not args.dry_run
        progress_lock = threading.Lock()

        def run_attempt(pair):
            item, repeat = pair
            label = f"{item['id']} run {repeat}"
            with progress_lock:
                print(label, flush=True)
            folder = output / item["id"] / str(repeat)
            work = folder / "work" if args.keep_workspaces else scratch / item["id"] / str(repeat)
            if not args.dry_run or args.keep_workspaces:
                folder.mkdir(parents=True)
            # probe_access also caches sandbox flags on this private namespace.
            local = argparse.Namespace(**vars(args), probe=paths[item["id"]], result_dir=output)
            attempt = Attempt(local, tools, item, repeat, work, folder)
            report = attempt.report
            start = time.monotonic()
            try:
                if tool_error:
                    raise RuntimeError(tool_error)
                attempt.run()
            except (OSError, RuntimeError, ValueError, KeyError, AssertionError) as exc:
                if args.dry_run:
                    raise
                report["failures"].append("infra")
                report["error"] = str(exc)
            if args.dry_run:
                return
            report["seconds"] = round(time.monotonic() - start, 4)
            finish_report(report)
            write(folder / "report.json", report)
            status = ", ".join(report["failures"]) or "passed"
            with progress_lock:
                print(f"{label} — {status}" if parallel else status, flush=True)
            return report

        # load_curriculum sorts by ID. Both maps preserve input order.
        attempts = product(items, range(1, args.repeats + 1))
        if parallel:
            with ThreadPoolExecutor(max_workers=args.jobs) as pool:
                reports = list(pool.map(run_attempt, attempts))
        else:
            reports = list(map(run_attempt, attempts))
        if args.dry_run:
            return 0
        smoke = gallery = None
        if args.browser_smoke or args.visual_judge:
            smoke = dict(items=[])
            if any(r["phases"].get("compiler", {}).get("passed") for r in reports):
                try:
                    smoke, gallery = browser_smoke.run_browser_smoke(
                        output, cf_bin=Path(tools["CF_BIN"]), assets_dir=args.row_assets,
                        labs_dir=args.labs, curriculum_dir=args.curriculum,
                        do_visual_judge=args.visual_judge,
                        judge_model=args.eval_model or args.model,
                        judge_reasoning=args.eval_reasoning or "medium",
                    )
                except (OSError, RuntimeError, ValueError) as exc:
                    smoke = dict(items=[], error=str(exc))
                    print(f"Browser checks could not finish: {exc}", file=sys.stderr)
        summary = evaluation_summary(reports, args, smoke, gallery)
        write(output / "summary.json", summary)
        (output / "summary.md").write_text(markdown(summary), encoding="utf-8")
        return int(summary["passed"] != summary["total"])


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, AssertionError) as exc:
        sys.exit(f"crr: {exc}")
