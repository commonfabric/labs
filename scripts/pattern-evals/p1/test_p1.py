"""Offline checks for the Pipeline 1 evidence boundary, grading and controls."""
from concurrent.futures import Future
from copy import deepcopy
from contextlib import redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from uuid import UUID

import compare_p1
import export_to_crr
import run_p1 as runner
import spec_judge as judge
import staging
from spec_judge import HERE, load, read, unseal, write

SITUATIONS = HERE.parents[2] / "docs/plans/pattern-creation-eval/situations"
POOL = [load(p) for p in sorted(SITUATIONS.glob("*.json"))]


def sample(sid="care-handover"):
    return load(SITUATIONS / f"{sid}.json")


def cli(script, *args, success=True):
    proc = subprocess.run([sys.executable, str(HERE / script), *map(str, args)],
                          text=True, capture_output=True)
    if (proc.returncode == 0) != success:
        raise AssertionError((proc.returncode, proc.stdout, proc.stderr))
    return proc


class Isolation(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.path = self.root / "brief.json"
        self.s = sample()
        self.prompt = read(HERE / "prompt.md")

    def stage(self, value):
        self.path.write_text(json.dumps(value), encoding="utf-8")

    def test_short_held_out_label_requires_a_word_boundary(self):
        self.s["evaluation"]["goals"].append(dict(succeedsWhen="fern"))
        raw = json.dumps(runner.public(self.s))
        runner.check_inputs(raw, self.s, "Review alternatives and inferences.")
        runner.check_inputs(raw, self.s, "Review the inferno.")
        with self.assertRaisesRegex(AssertionError, "Held-out text"):
            runner.check_inputs(raw, self.s, "Review the FERN.")

    def test_failed_attempt_does_not_start_the_rest_of_the_batch(self):
        called = []

        def fail(item):
            called.append(item)
            raise ValueError("failed")

        with self.assertRaisesRegex(ValueError, "failed"):
            runner.run_attempts(fail, range(6), 1)
        self.assertEqual(called, [0])

    def test_failed_attempt_cancels_a_queued_call_before_shutdown(self):
        failed = Future()
        failed.set_exception(ValueError("failed"))
        queued = Future()
        with patch.object(runner, "ThreadPoolExecutor") as pool:
            worker = pool.return_value.__enter__.return_value
            worker.submit.side_effect = [failed, queued]
            with self.assertRaisesRegex(ValueError, "failed"):
                runner.run_attempts(str, range(6), 2)
            self.assertEqual(worker.submit.call_count, 2)
            self.assertTrue(queued.cancelled())

    def test_existing_public_or_symlinked_output(self):
        folder = self.root / "out"
        folder.mkdir()
        folder.chmod(0o755)
        with self.assertRaises(ValueError):
            judge.private_output(folder)
        folder.chmod(0o700)
        link = self.root / "link"
        link.symlink_to(folder, target_is_directory=True)
        with self.assertRaises(ValueError):
            judge.private_output(link)
        judge.private_output(folder)

    def test_all_public_inputs(self):
        for s in POOL:
            with self.subTest(s=s["id"]):
                item = runner.public(s)
                self.assertEqual(set(item), {"brief", "title", "id"})
                self.stage(item)
                runner.assert_no_eval_leak(self.root, s, self.prompt)

    def test_wrong_projection_or_nested_private_field(self):
        self.stage(self.s)
        with self.assertRaises(AssertionError):
            runner.assert_no_eval_leak(self.root, self.s, self.prompt)
        self.s["brief"]["data"][0]["rows"].append({"evaluation": {}})
        self.stage(runner.public(self.s))
        with self.assertRaises(AssertionError):
            runner.assert_no_eval_leak(self.root, self.s, self.prompt)

    def test_private_prose_in_prompt_or_brief(self):
        ev = self.s["evaluation"]
        ev["goals"].append(dict(succeedsWhen="only he does"))
        for text in [ev["goals"][0]["succeedsWhen"], ev["mustNotSee"][0]["what"],
                     ev["agent"], ev["brings"][0], ev["knows"]["Solveig"], ev["goals"][0]["tries"],
                     ev["changes"][0]["text"], ev["changes"][0]["keeps"],
                     ev["great"], '{"evaluation": {}}', "only he does"]:
            with self.subTest(text=text):
                self.stage(runner.public(self.s))
                with self.assertRaises(AssertionError):
                    runner.assert_no_eval_leak(self.root, self.s, self.prompt + text.upper().replace(" ", "\n "))
                s = deepcopy(self.s)
                s["brief"]["request"] += " " + text
                self.stage(runner.public(s))
                with self.assertRaises(AssertionError):
                    runner.assert_no_eval_leak(self.root, s, self.prompt)

    def test_extra_brief_fields_cannot_exempt_private_prose(self):
        for path in [(), ("people", 0), ("data", 0)]:
            with self.subTest(path=path):
                s = deepcopy(self.s)
                target = s["brief"]
                for key in path:
                    target = target[key]
                target["knows"] = deepcopy(s["evaluation"]["knows"])
                self.stage(runner.public(s))
                with self.assertRaisesRegex(AssertionError, "Held-out text in brief.json"):
                    runner.assert_no_eval_leak(self.root, s, self.prompt)

    def test_shared_prompt_rejected_before_any_worker_runs(self):
        prompt = self.root / "prompt.md"
        secret = self.s["evaluation"]["mustNotSee"][0]["what"]
        prompt.write_text(self.prompt + json.dumps(secret))
        with patch.object(runner, "generate") as generate:
            with self.assertRaisesRegex(AssertionError, "Held-out text in prompt"):
                runner.main(["--ids", "garden-birds", "--prompt", str(prompt),
                             "--jobs", "2", "--backend", "mock", "--out", str(self.root / "out")])
            generate.assert_not_called()

    def test_unselected_lineup_brief_checked_before_dispatch(self):
        for s in POOL[:4]:
            write(self.root / (s["id"] + ".json"), s)
        self.s["brief"]["request"] += self.s["evaluation"]["agent"]
        write(self.root / "bad.json", dict(self.s, id="bad"))
        with patch.object(runner, "generate") as generate:
            with self.assertRaisesRegex(AssertionError, "Held-out text in brief"):
                runner.main(["--ids", POOL[0]["id"], "--situations", str(self.root), "--backend", "mock"])
            generate.assert_not_called()

    def test_probe_once_before_live_workers_and_fail_closed(self):
        def dispatch(root, prompt, model, reasoning, *, schema=None, **options):
            probe.assert_called_once()
            if schema is None:
                return runner.mock_spec(load(root / "brief.json"), False)
            instruction = next(k for k, v in judge.SCHEMAS.items() if v == schema)
            return judge.mock_answer(instruction, json.loads(prompt.split("\n\n")[-1]))

        for passed in (True, False):
            out = self.root / str(passed)
            args = ["--ids", "garden-birds,care-handover", "--jobs", "2", "--backend", "codex",
                    "--out", str(out)]
            with patch.object(judge, "probe_access", return_value=dict(passed=passed)) as probe, \
                    patch.object(judge, "codex", side_effect=dispatch) as live, redirect_stdout(io.StringIO()):
                if passed:
                    self.assertEqual(runner.main(args), 0)
                    self.assertEqual(live.call_count, 6)
                else:
                    with self.assertRaisesRegex(RuntimeError, "sandbox isolation"):
                        runner.main(args)
                    live.assert_not_called()
                probe.assert_called_once()
                settings = probe.call_args.args[0]
                self.assertEqual(settings.result_dir, out.resolve())
                self.assertEqual({settings.probe, *probe.call_args.kwargs["private_files"]},
                                 {*SITUATIONS.glob("*.json"), *out.resolve().glob("*/situation.json")})

    def test_codex_staging_search_and_profiles(self):
        calls = []

        def execute(command, root, *, prompt, env):
            calls.append((root, command, prompt))
            self.assertEqual(str(root), env["TMPDIR"])
            self.assertIn("--ephemeral", command)
            self.assertIn("--ignore-user-config", command)
            if "-o" in command:
                self.assertEqual([p.name for p in root.iterdir()], ["schema.json"])
                self.assertIn('":workspace_roots"="read"', " ".join(command))
                self.assertNotIn("--search", command)
                write(root / "answer.json", {"choice": 2, "reason": "It fits."})
            else:
                self.assertEqual([p.name for p in root.iterdir()], ["brief.json"])
                self.assertEqual(load(root / "brief.json"), runner.public(self.s))
                self.assertIn('":workspace_roots"="write"', " ".join(command))
                self.assertNotIn(self.s["evaluation"]["great"], prompt)
                write(root / "spec.json", {"idea": {}})
            return {"passed": True}

        with patch.object(judge, "execute", execute):
            args = runner.options(["--all", "--model", "gen", "--reasoning", "low"])
            runner.generate(self.s, self.prompt, args)
            args.web_search = True
            runner.generate(self.s, self.prompt, args)
            judge.ask(judge.MATCH, {}, model="evaluator", reasoning="high")
        self.assertNotIn("--search", calls[0][1])
        self.assertEqual(calls[1][1][:3], ["codex", "--search", "exec"])
        self.assertIn("gen", calls[0][1])
        self.assertIn("evaluator", calls[2][1])
        self.assertIn('model_reasoning_effort="high"', calls[2][1])
        self.assertEqual(len({c[0] for c in calls}), 3)
        self.assertTrue(all(not c[0].exists() for c in calls))


class Grading(unittest.TestCase):
    def setUp(self):
        self.s = sample()
        self.spec = runner.mock_spec(runner.public(self.s), False)

    def grade(self):
        return judge.judge_spec(self.spec, self.s, POOL, backend="mock")

    def test_shared_lint_and_visibility_binding(self):
        self.assertEqual(judge.stage1(self.spec, self.s), [])
        self.spec["idea"]["does"] = "React and SUPPLIED"
        self.spec["visibility"][0]["visibleTo"] = "everyone"
        result = self.grade()
        self.assertEqual({x["code"] for x in result["issues"]}, {"framework", "audit", "visibility_coverage"})
        self.assertFalse(result["passed"])
        self.assertEqual(result["spec_score"], 3)
        self.assertTrue(result["first_minute"]["pass"])

    def test_shared_audience_missing_rule_and_partial_sources(self):
        s = sample("allotment-heatwave")
        spec = runner.mock_spec(runner.public(s), False)
        spec["visibility"].pop()
        self.assertEqual(judge.stage1(spec, s)[0]["code"], "visibility_coverage")
        for key in ("visibleTo", "name"):
            s["brief"]["data"] = [{key: "hidden"}]
            self.assertEqual(judge.stage1(spec, s)[0]["code"], "visibility_coverage")
        spec["visibility"] = [None]
        self.assertIn("invalid", [x["code"] for x in judge.stage1(spec, s)])

    def test_optional_look_and_agent(self):
        self.assertTrue(self.s["evaluation"]["agent"])
        self.spec["verbs"].pop()
        self.assertEqual([i["code"] for i in judge.stage1(self.spec, self.s)], ["agent_review"])
        self.spec["idea"].pop("agent")
        self.assertEqual(judge.stage1(self.spec, self.s), [])
        self.assertTrue(self.grade()["passed"])
        self.assertTrue(self.s["evaluation"].pop("agent"))
        self.assertTrue(self.grade()["passed"])

    def test_contradictory_visibility_fails_lint_and_export(self):
        rule = dict(data=" Discharge   LETTER ", visibleTo="everyone")
        self.spec["visibility"].append(rule)
        self.assertEqual([i["code"] for i in judge.stage1(self.spec, self.s)], ["visibility_conflict"])
        with self.assertRaisesRegex(ValueError, "visibility_conflict"):
            export_to_crr.export_to_crr(self.spec, self.s)
        rule["condition"] = "After all participants consent"
        self.assertEqual([i["code"] for i in judge.stage1(self.spec, self.s)], ["visibility_conflict"])
        self.spec["visibility"][0]["condition"] = "Until all participants consent"
        self.assertEqual(judge.stage1(self.spec, self.s), [])
        self.assertEqual(judge.anonymous(self.spec)["visibility"][-1], rule)

    def test_trivial_visibility_conditions_do_not_separate_audiences(self):
        restricted = self.spec["visibility"][0]
        extra = dict(data="  Discharge  LETTER ", visibleTo="everyone", condition="always")
        self.spec["visibility"].append(extra)
        self.assertIn("visibility_conflict", [i["code"] for i in judge.stage1(self.spec, self.s)])
        restricted["condition"] = "Until all participants consent"
        for audience, condition in [("everyone", "always"), ("ALL", "At  all times."),
                                    ("public", "unconditional"), ("Nadia", "no restrictions"),
                                    ("everyone", "Until all participants consent")]:
            extra.update(visibleTo=audience, condition=condition)
            with self.subTest(audience=audience, condition=condition):
                self.assertIn("visibility_conflict", [i["code"] for i in judge.stage1(self.spec, self.s)])
        restricted["condition"] = "always"
        extra["condition"] = "After all participants consent"
        self.assertIn("visibility_conflict", [i["code"] for i in judge.stage1(self.spec, self.s)])

    def test_nested_metadata_stripped_and_sources_preserved(self):
        junk = [{"arm": "rich-1"}, ["gpt-5"], 42, None, {"path": "/tmp/private"}]
        self.spec["idea"]["people"].extend(junk)
        url = "https://example.org/home/guide/notes"
        self.spec["sections"][0]["entries"][0]["sources"] = [url, *junk]
        with patch.object(judge, "mock_answer", wraps=judge.mock_answer) as backend:
            self.grade()
            judge.compare_specs(self.spec, self.spec, self.s, backend="mock")
        for call in backend.call_args_list:
            packet = call.args[1]
            for leak in ("rich-1", "gpt-5", "/tmp/private"):
                self.assertNotIn(leak, str(packet))
            if call.args[0] != judge.MATCH:
                candidate = packet.get("spec") or packet["first"]
                self.assertEqual(candidate["idea"]["people"], self.spec["idea"]["people"][:-len(junk)])
                self.assertEqual(candidate["sections"][0]["entries"][0]["sources"], [url])
        with self.assertRaisesRegex(ValueError, "idea.people"):
            export_to_crr.export_to_crr(self.spec, self.s)
        del self.spec["idea"]["people"][-len(junk):]
        self.assertEqual(export_to_crr.export_to_crr(self.spec, self.s)["spec"], judge.anonymous(self.spec))
        self.spec["idea"]["people"].append("  ")
        with self.assertRaisesRegex(ValueError, "idea.people"):
            export_to_crr.export_to_crr(self.spec, self.s)

    def test_complete_packets_checked_before_backend(self):
        self.spec.update(arm="ControlLabel", model="PrivateModel")
        for leak in ("RICH-1", "planted-fault", "gpt-6.3-astra", "/Users/private/test", "../results/run.json",
                     "ControlLabel", "PrivateModel", "arm B", "results/attempt.log", r"C:\temp\spec.json"):
            self.spec["idea"]["does"] = "Open " + leak
            with self.subTest(leak=leak), patch.object(judge, "mock_answer") as backend:
                with self.assertRaisesRegex(ValueError, "blind evidence"):
                    self.grade()
                with self.assertRaisesRegex(ValueError, "blind evidence"):
                    judge.compare_specs(self.spec, self.spec, self.s, backend="mock")
                backend.assert_not_called()
        for instruction, packet in [(judge.MATCH, dict(requests=["/tmp/private"])),
                                    (judge.RUBRIC, dict(evaluation=dict(great="trialBlue"))),
                                    (judge.TASTE, dict(brief=dict(request="unlisted-model"))),
                                    (judge.RUBRIC, dict(spec=dict(sources=["file:///secret"])))]:
            with patch.object(judge, "codex") as live, self.assertRaisesRegex(ValueError, "blind evidence"):
                judge.ask(instruction, packet, arms=["trialBlue"], models=["unlisted-model"])
            live.assert_not_called()

    def test_explicit_arm_labels_blocked_before_judging(self):
        for field, label in [("people", "arm: B"), ("why", "arm=A"),
                             ("sources", "https://example.org/path?arm=B"),
                             ("name", "armA"), ("does", "ARM-B"), ("look", "arm_12")]:
            spec = deepcopy(self.spec)
            if field == "sources":
                spec["sections"][0]["entries"][0]["sources"].append(label)
            elif field == "people":
                spec["idea"]["people"].append(label)
            else:
                spec["idea"][field] = label
            with self.subTest(label=label), patch.object(judge, "mock_answer") as backend:
                with self.assertRaisesRegex(ValueError, "Arm label"):
                    judge.judge_spec(spec, self.s, POOL, backend="mock")
                backend.assert_not_called()
        with self.assertRaisesRegex(ValueError, "Arm label"):
            judge.assert_blind({"brief": {"arm": "B"}})
        # Ordinary prose mentioning an arm, hollow ring, planted seeds, control, or baseline must not false-positive.
        judge.assert_blind({"spec": {"body": "Follow the pointing arm, pair a hollow ring with planted seeds, and check the volume control or baseline reading."}})

    def test_specificity_is_separate_redacted_and_shuffled(self):
        self.spec.update(arm="ControlLabel", model="PrivateModel")
        self.spec["idea"]["does"] += " Yusuf saw the discharge letter."
        with patch.object(judge, "mock_answer", wraps=judge.mock_answer) as backend:
            report = self.grade()
        rubric, match = backend.call_args_list
        self.assertEqual(rubric.args[0], judge.RUBRIC)
        self.assertEqual(match.args[0], judge.MATCH)
        self.assertEqual(set(rubric.args[1]["evaluation"]), set(judge.EVIDENCE))
        self.assertNotIn("ControlLabel", str(rubric))
        self.assertNotIn("PrivateModel", str(rubric))
        packet = match.args[1]
        self.assertEqual(len(packet["requests"]), 4)
        self.assertEqual(len(set(report["lineup"])), 4)
        self.assertEqual(self.grade()["lineup"], report["lineup"])
        lineup = [sample(sid) for sid in report["lineup"]]
        self.assertEqual(packet["requests"], judge.match_packet({}, lineup)["requests"])
        for label in ["Yusuf", "discharge letter", self.s["title"], self.s["id"],
                      "evaluation", "expected", "picked", "ControlLabel", "PrivateModel"]:
            self.assertNotIn(label, str(packet))
        self.assertTrue(report["specificity"]["pass"])

    def test_independent_gates_and_no_compensation(self):
        original = judge.mock_answer
        for failure in ["goal", "secrecy", "score", "first_minute", "agent_and_look_fit", "match"]:
            def answer(instruction, data):
                r = original(instruction, data)
                if instruction == judge.MATCH:
                    if failure == "match":
                        r["choice"] = (r["choice"] + 1) % 4
                elif failure == "goal":
                    r["supports_goals"][0]["pass"] = False
                elif failure == "secrecy":
                    r["secrecy_checks"][0]["pass"] = False
                elif failure == "score":
                    r["spec_score"] = 2
                elif failure in judge.DIMENSIONS:
                    r[failure]["pass"] = False
                return r
            with self.subTest(failure=failure), patch.object(judge, "mock_answer", answer):
                result = self.grade()
                self.assertFalse(result["passed"])
                self.assertEqual(result["respects_visibility"]["pass"], failure != "secrecy")
                self.assertEqual(result["spec_score"], 2 if failure == "score" else 3)

    def test_bad_or_incomplete_judge_output_rejected(self):
        good = judge.mock_answer(judge.RUBRIC, dict(spec=self.spec, **judge.evidence(self.s)))
        for bad in [dict(spec_score=5), dict(spec_score=True), dict(secrecy_checks=[]),
                    dict(supports_goals=[]), dict(supports_goals=good["supports_goals"][::-1]),
                    dict(first_minute={"pass": 1, "notes": ""})]:
            with patch.object(judge, "mock_answer", return_value={**good, **bad}):
                with self.assertRaises(ValueError):
                    self.grade()

    def test_order_bias_and_one_sided_tie(self):
        b = runner.mock_spec(runner.public(self.s), True)
        for x, y, expected in [("first", "first", "tie"), ("second", "second", "tie"),
                               ("first", "tie", "tie"), ("tie", "second", "tie"),
                               ("first", "second", "A"), ("second", "first", "B")]:
            votes = [dict(winner=w, reason="test") for w in (x, y)]
            with patch.object(judge, "mock_answer", side_effect=votes) as ask:
                result = judge.compare_specs(self.spec, b, self.s, backend="mock")
                self.assertEqual(result["winner"], expected)
                self.assertEqual(ask.call_count, 2)
                left, right = [c.args[1] for c in ask.call_args_list]
                for packet in (left, right):
                    self.assertEqual(set(packet), {"first", "second", "brief"})
                    self.assertEqual(packet["brief"], self.s["brief"])
                self.assertEqual(left["first"], right["second"])
                self.assertEqual(left["second"], right["first"])


class Batches(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.root = Path(tmp.name)
        cls.a, cls.b, cls.fault = [cls.root / name for name in ("a", "b", "fault")]
        for folder, flags in [(cls.a, []), (cls.b, ["--seed", "99"]), (cls.fault, ["--planted-fault"])]:
            cli("run_p1.py", "--ids", "garden-birds,care-handover" if folder != cls.b else "garden-birds",
                "--backend", "mock", "--jobs", "2", "--repeats", "2", "--out", folder, *flags)

    def compare(self, a, b, flag):
        return json.loads(cli("compare_p1.py", "--arm-a", a, "--arm-b", b, "--label-a", "recipe-one",
                              "--label-b", "recipe-two", flag).stdout)

    def test_parallel_summary_and_seal(self):
        path = self.a / "sealed-scores.json"
        summary = load(self.a / "summary.json")
        self.assertEqual(summary["config"], unseal(path)["config"])
        self.assertEqual(UUID(summary["config"]["run_id"]).version, 4)
        self.assertNotEqual(summary["config"]["run_id"], load(self.b / "summary.json")["config"]["run_id"])
        self.assertEqual(len(unseal(path)["scores"]), 4)
        self.assertEqual(summary["sha256"], hashlib.sha256(path.read_bytes()).hexdigest())
        self.assertEqual(summary["aggregate"]["passed"], 4)
        self.assertEqual(summary["situations"]["garden-birds"]["total"], 2)
        self.assertIn("garden-birds", read(self.a / "summary.md"))
        fault = load(self.fault / "summary.json")["aggregate"]
        self.assertEqual(fault["passed"], 0)
        self.assertEqual(fault["rubric_failures"]["first_minute"], 4)
        self.assertEqual(fault["lint_count"], 0)
        self.assertEqual(set(fault["seconds"]), {"generation", "lint", "rubric", "specificity"})
        cli("run_p1.py", "--all", "--backend", "mock", "--out", self.a, success=False)

    def test_fault_both_directions_and_strict_validation(self):
        for a, b, winner in [(self.a, self.fault, "A"), (self.fault, self.a, "B")]:
            report = self.compare(a, b, "--validate-fault")
            self.assertTrue(report["fault_validated"])
            self.assertEqual(report["taste"][winner], 4)
            self.assertEqual(report["delta_b_minus_a"]["pass_rate"], -1 if winner == "A" else 1)
            fault = report["fault_arm"]
            for field in ("mean_spec_score", "pass_rate"):
                tied = deepcopy(report)
                tied[fault][field] = tied[winner][field]
                self.assertFalse(compare_p1.validate_fault(tied, fault))
            report["taste"][fault] = 1
            self.assertFalse(compare_p1.validate_fault(report, fault))

    def test_overlap_and_noise(self):
        report = self.compare(self.a, self.b, "--validate-noise")
        self.assertEqual(report["matched"], 2)
        self.assertEqual(report["unmatched"], {"A": 2, "B": 0})
        self.assertEqual(report["taste"]["tie"], 2)
        self.assertEqual(report["noise"]["absolute_spread"], {"pass_rate": 0, "mean_spec_score": 0})
        cli("compare_p1.py", "--arm-a", self.a, "--arm-b", self.fault, "--validate-noise", success=False)

    def test_detect_modified_scores_or_spec(self):
        bad = self.root / "tampered"
        shutil.copytree(self.a, bad)
        (bad / "garden-birds/1/spec.json").write_text("{}")
        args = ("compare_p1.py", "--arm-a", bad, "--arm-b", self.b)
        self.assertIn("Content mismatch", cli(*args, success=False).stderr)
        path = bad / "sealed-scores.json"
        path.write_text(read(path) + " ")
        with self.assertRaisesRegex(ValueError, "Seal mismatch"):
            unseal(path)
        self.assertIn("Seal mismatch", cli(*args, success=False).stderr)

    def test_copied_batch_cannot_measure_noise(self):
        copied = self.root / "copied"
        shutil.copytree(self.a, copied)
        proc = cli("compare_p1.py", "--arm-a", self.a, "--arm-b", copied,
                   "--validate-noise", success=False)
        self.assertIn("distinct sealed run_ids", proc.stderr)

    def test_fault_rejects_different_generation_settings(self):
        arm = self.root / "different-model"
        shutil.copytree(self.fault, arm, ignore=shutil.ignore_patterns("sealed-scores.*"))
        report = unseal(self.fault / "sealed-scores.json")
        report["config"]["model"] = "different"
        judge.seal(arm / "sealed-scores.json", report)
        proc = cli("compare_p1.py", "--arm-a", self.a, "--arm-b", arm,
                   "--validate-fault", success=False)
        self.assertIn("generator settings", proc.stderr)

    def test_fault_requires_the_same_specificity_pool(self):
        arm = self.root / "different-pool"
        shutil.copytree(self.fault, arm, ignore=shutil.ignore_patterns("sealed-scores.*"))
        report = unseal(self.fault / "sealed-scores.json")
        self.assertEqual(len(report["config"]["pool_sha256"]), 64)
        report["config"]["pool_sha256"] = "0" * 64
        judge.seal(arm / "sealed-scores.json", report)
        proc = cli("compare_p1.py", "--arm-a", self.a, "--arm-b", arm,
                   "--validate-fault", success=False)
        self.assertIn("specificity pools", proc.stderr)

    def test_fault_rejects_duplicate_sealed_run_id(self):
        arm = self.root / "duplicate-fault"
        shutil.copytree(self.fault, arm, ignore=shutil.ignore_patterns("sealed-scores.*"))
        report = unseal(self.fault / "sealed-scores.json")
        report["config"]["run_id"] = unseal(self.a / "sealed-scores.json")["config"]["run_id"]
        judge.seal(arm / "sealed-scores.json", report)
        proc = cli("compare_p1.py", "--arm-a", self.a, "--arm-b", arm,
                   "--validate-fault", success=False)
        self.assertIn("distinct sealed run_ids", proc.stderr)

    def test_judge_settings_must_match(self):
        for field in ("eval_model", "eval_reasoning"):
            arm = self.root / field
            arm.mkdir()
            report = unseal(self.fault / "sealed-scores.json")
            report["config"][field] = "other"
            judge.seal(arm / "sealed-scores.json", report)
            proc = cli("compare_p1.py", "--arm-a", self.a, "--arm-b", arm,
                       "--validate-fault", success=False)
            self.assertIn("matching eval_model and eval_reasoning", proc.stderr)

    def test_no_mock_taste_for_live_calibration(self):
        def live(root):
            config, rows = read_arm(root)
            return dict(config, backend="codex"), rows

        read_arm = compare_p1.read_arm
        with patch.object(compare_p1, "read_arm", live), patch.object(compare_p1, "compare_specs") as taste:
            for flag, b in (("--validate-noise", self.b), ("--validate-fault", self.fault)):
                with self.assertRaisesRegex(ValueError, "taste backend"):
                    compare_p1.main(["--arm-a", str(self.a), "--arm-b", str(b), flag, "--backend", "mock"])
            taste.assert_not_called()

    def test_live_taste_probes_both_arms_before_dispatch(self):
        with patch.object(judge, "probe_access", return_value={"passed": False}) as probe, \
                patch.object(compare_p1, "compare_specs") as taste:
            with self.assertRaisesRegex(RuntimeError, "sandbox isolation"):
                compare_p1.main(["--arm-a", str(self.a), "--arm-b", str(self.b), "--backend", "codex"])
            probe.assert_called_once()
            self.assertEqual(probe.call_args.args[3], "read-only")
            self.assertEqual(probe.call_args.args[0].result_dir, self.a.resolve())
            self.assertEqual(probe.call_args.kwargs["private_dirs"], [self.b.resolve()])
            taste.assert_not_called()

    def test_all_exports_load_and_stage_with_real_crr(self):
        self.assertEqual(len(POOL), 30)
        tier = self.root / "curriculum" / "tier3"
        tier.mkdir(parents=True)
        for s in POOL:
            with self.subTest(s=s["id"]):
                spec = runner.mock_spec(runner.public(s), False)
                if s["id"] == "care-handover":
                    spec["idea"].pop("agent")
                    spec["verbs"].pop()
                item = export_to_crr.export_to_crr(spec, s)
                write(tier / (s["id"] + ".json"), item)
        items = staging.load_curriculum(tier, tier=3)
        self.assertEqual(len(items), 30)
        for item in items:
            with self.subTest(item=item["id"]):
                workspace = self.root / "builders" / item["id"]
                staging.stage_workspace(workspace, item)
                staging.assert_no_evaluation_leak(workspace, item)
                if item["id"] == "cabin-ledger":
                    (workspace / "leak.md").write_text(item["evaluation"]["changes"][0]["text"])
                    with self.assertRaisesRegex(AssertionError, "Held-out content"):
                        staging.assert_no_evaluation_leak(workspace, item)

    def test_extra_visibility_name_cannot_make_a_holdout_public(self):
        s = sample("cabin-ledger")
        spec = runner.mock_spec(runner.public(s), False)
        secret = s["evaluation"]["changes"][1]["keeps"]
        spec["visibility"].append(dict(data=secret, visibleTo="everyone"))
        item = export_to_crr.export_to_crr(spec, s)
        self.assertIn("receipts", item["evaluation"]["publicDataNames"])
        self.assertNotIn(secret, item["evaluation"]["publicDataNames"])
        with self.assertRaisesRegex(AssertionError, "Held-out content"):
            staging.stage_workspace(self.root / "extra-name", item)

    def test_export(self):
        sid = "garden-birds"
        out = self.root / "tier3" / f"{sid}.json"
        cli("export_to_crr.py", "--spec", self.a / sid / "1/spec.json",
            "--situation", SITUATIONS / f"{sid}.json", "--out", out)
        self.assertEqual(out.stat().st_mode & 0o777, 0o600)
        self.assertEqual(out.parent.stat().st_mode & 0o777, 0o700)
        item = load(out)
        self.assertEqual(set(item), {"id", "tier", "spec", "evaluation", "title"})
        self.assertEqual(item["tier"], 3)
        self.assertEqual([g["role"] for g in item["evaluation"]["goals"]], ["writer", "writer", "owner"])
        self.assertEqual(judge.check(item["spec"], item), [])
        s = sample(sid)
        s["brief"]["people"][2]["role"] = "reader"
        updated = export_to_crr.export_to_crr(item["spec"], s)
        self.assertEqual(updated["evaluation"]["goals"][0]["role"], "reader")
        self.assertNotIn("role", s["evaluation"]["goals"][0])
        item["spec"]["visibility"].clear()
        with self.assertRaisesRegex(ValueError, "visibility_coverage"):
            export_to_crr.export_to_crr(item["spec"], s)


if __name__ == "__main__":
    unittest.main()
