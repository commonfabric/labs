"""Join browser results to the right repeat while retaining native failures."""
import json
import re
import unittest
from unittest.mock import patch

import browser_smoke
import gates
import run_crr as runner


class EvaluationSummaryTests(unittest.TestCase):
    def setUp(self):
        self.args = runner.options(["--visual-judge"])
        self.report = dict(id="tally", tier=1, repeat=1, passed=True, failures=[], guests=[],
                           phases={"compiler": {"passed": True, "seconds": 1}})
        self.good = dict(id="tally", repeat="1", render_status="verified",
                         interaction_status="verified", visual_status="verified")

    def test_unrun_changes_are_gaps_regardless_of_notes_or_browser_success(self):
        required = dict(changes=[dict(expect="source")], liveUpgrade="Check stored rows",
                        inspectModelRequests=False)
        for failures in ([], ["unverified_native_assertion"], ["goal_fail"]):
            r = dict(self.report, evaluator=True, requirements=required, failures=failures, evolution=[])
            runner.finish_report(r)
            summary = runner.evaluation_summary([r], runner.options(["--no-run-evolution"]),
                                                dict(items=[self.good]))
            self.assertEqual(summary["evolution_status"], {"disabled": 1})
            self.assertEqual(summary["passed"], 0)
            self.assertEqual(summary["native_passed"], 0)
            self.assertEqual(set(r["failures"]), set(failures) |
                             {"unverified_evolution", "unverified_live_upgrade"})
            self.assertIn("Required change sequences disabled", runner.markdown(summary))
        r.update(evolution_mode="replay_only", evolution=[dict(passed=False)])
        runner.finish_report(r)
        self.assertEqual(r["evolution_status"], "incomplete")
        builder = dict(self.report, evaluator=False)
        runner.finish_report(builder)
        self.assertTrue(builder["passed"])

    def test_only_completed_runner_checks_can_close_evidence_gaps(self):
        for phase, key in (("live_upgrade", "liveUpgrade"), ("model_requests", "inspectModelRequests")):
            live = phase == "live_upgrade"
            required = dict(changes=[dict(expect="source")] if live else [],
                            liveUpgrade="Check stored rows" if live else None,
                            inspectModelRequests=not live)
            for status, expected in (("verified", []), ("failed", [phase + "_fail"]),
                                     ("unverified", ["unverified_" + phase]),
                                     ("infra", ["infra", "unverified_" + phase])):
                with self.subTest(phase=phase, status=status):
                    phases = dict(self.report["phases"])
                    phases["eval_test"] = dict(seconds=0, notes={key: {"status": "verified"}})
                    r = dict(self.report, evaluator=True, phases=phases, requirements=required,
                             evolution_mode="replay_and_live", evolution=[dict(passed=True)] if live else [])
                    runner.finish_report(r)
                    self.assertEqual(r["failures"], ["unverified_" + phase])
                    r["failures"] = []
                    phases[phase] = dict(status=status, passed=status == "verified",
                                         infra=status == "infra", seconds=0)
                    runner.finish_report(r)
                    self.assertEqual(r["failures"], expected)
                    self.assertEqual(r["passed"], not expected)
                    summary = runner.evaluation_summary([r], self.args)
                    self.assertEqual(summary["evidence"], {phase: {status: 1}})
                    r["failures"].append("goal_fail")
                    runner.finish_report(r)
                    self.assertIn("goal_fail", r["failures"])
                    self.assertFalse(r["passed"])

    def test_evolution_summary_distinguishes_mixed_batches(self):
        args = runner.options(["--run-evolution"])
        live = dict(self.report, evolution_mode="replay_and_live")
        replay = dict(self.report, evolution_mode="replay_only", id="another")
        for reports, mode in [([live], "replay_and_live"), ([replay], "replay_only"),
                              ([live, replay], "mixed")]:
            self.assertEqual(runner.evaluation_summary(reports, args)["evolution_mode"], mode)

    def test_every_selected_check_has_to_pass(self):
        for field in ("render_status", "first_open_status", "interaction_status", "visual_status"):
            for verdict in ("failed", "unverified", "infra"):
                with self.subTest(field=field, verdict=verdict):
                    smoke = dict(items=[dict(self.good, **{field: verdict})])
                    summary = runner.evaluation_summary([self.report], self.args, smoke)
                    self.assertEqual(summary["passed"], 0)
                    self.assertEqual(summary["native_passed"], 1)
                    self.assertEqual(summary["failures"]["browser_" + verdict], 1)
                    self.assertEqual(summary["tiers"]["1"]["passed"], 0)
                    self.assertEqual(summary["specs"]["tally"]["passed"], 0)
                    self.assertIn(verdict, runner.markdown(summary))
                    self.assertTrue(self.report["passed"])

    def test_missing_principal_setup_is_infra_even_when_the_browser_checks_pass(self):
        item = dict(self.good, principal_inputs={"panel": ["owner", "Lee"], "guest": "Jo"})
        combined, = runner.include_browser([self.report], dict(items=[item]), visual=True)
        self.assertEqual(combined["browser_status"], "infra")
        self.assertEqual(combined["failures"], ["browser_infra"])
        self.assertTrue(combined["native_passed"])
        self.assertFalse(combined["passed"])

    def test_matching_is_by_spec_and_repeat_and_native_gaps_still_count(self):
        second = dict(self.report, repeat=2, passed=False, failures=["unverified_host_behavior"])
        smoke = dict(items=[dict(self.good, repeat="2"), self.good])
        summary = runner.evaluation_summary([self.report, second], self.args, smoke)
        self.assertEqual(summary["passed"], 1)
        self.assertEqual(summary["browser_verdicts"], {"verified": 2})
        self.assertEqual(summary["verdicts"][1]["failures"], ["unverified_host_behavior"])
        with self.assertRaises(ValueError):
            runner.include_browser([self.report], smoke, visual=True)
        with self.assertRaises(ValueError):
            runner.include_browser([self.report], dict(items=[self.good] * 2), visual=True)

    def test_missing_results_cannot_pass_and_rejected_builds_stay_separate(self):
        rejected = dict(self.report, repeat=2, passed=False, phases={}, failures=["compiler"])
        summary = runner.evaluation_summary([self.report, rejected], self.args, dict(items=[]))
        self.assertEqual(summary["passed"], 0)
        self.assertEqual(summary["browser_verdicts"], {"infra": 1, "skipped": 1})
        self.assertEqual(summary["failures"]["compiler"], 1)
        self.assertEqual(summary["failures"]["browser_infra"], 1)

    def test_incomplete_first_open_record_is_infrastructure(self):
        for extra in ({}, {"first_open_status": None}, {"first_open_status": "unknown"}):
            item = dict(self.good, first_open_config={"visible": ["Bread"]}, **extra)
            result, = runner.include_browser([self.report], dict(items=[item]), visual=True)
            self.assertEqual(result["browser_status"], "infra")
            self.assertFalse(result["passed"])

    def test_an_unrequested_visual_check_is_optional(self):
        smoke = dict(items=[dict(self.good, visual_status=None)])
        args = runner.options(["--browser-smoke"])
        self.assertEqual(runner.evaluation_summary([self.report], args, smoke)["passed"], 1)
        self.assertEqual(runner.evaluation_summary([self.report], self.args, smoke)["passed"], 0)

    def test_only_independent_browser_evaluators_get_the_probe_request(self):
        tools = dict(CF_BIN="cf", COMPILER_BIN="compiler")
        for flags, prompt, requested in [
            ([], "eval_prompt.md", False),
            (["--prepare-browser"], "prompt.md", False),
            (["--browser-smoke"], "repair_prompt.md", False),
            (["--visual-judge"], "evolution_prompt.md", False),
            (["--prepare-browser"], "eval_prompt.md", True),
            (["--browser-smoke"], "eval_prompt.md", True),
            (["--visual-judge"], "eval_prompt.md", True),
        ]:
            probe = dict(passed=True)
            reply = dict(passed=True, stderr="\ntokens used\n3,456\n")
            with (
                self.subTest(flags=flags, prompt=prompt),
                patch.object(runner, "probe_access", return_value=probe),
                patch.object(gates, "execute", return_value=reply) as call,
            ):
                options = runner.options(flags)
                result = runner.agent(options, tools, runner.HERE, prompt)
                self.assertIn("--no-subagents", call.call_args.args[0])
                prompt_text = call.call_args.kwargs["prompt"]
                self.assertEqual("browserProbe" in prompt_text, requested)
                self.assertEqual(result["tokens_used"], 3456)
                if requested:
                    native = runner.read(runner.HERE / prompt)
                    self.assertIn(native, prompt_text)
                    self.check_probe_examples(prompt_text)

    def check_probe_examples(self, prompt):
        examples = re.findall(r"```json\s+(.*?)```", prompt, re.S)
        probes = [json.loads(e) for e in examples if '"browserProbe"' in e]
        self.assertTrue(probes)
        for notes in probes:
            self.assertIsInstance(notes["unexpressible"], list)
            self.assertIsInstance(notes["nativeFellBackToGuest"], bool)
            report = {"phases": {"eval_test": {"notes": notes}}}
            self.assertEqual(browser_smoke.validated_probe(report),
                             {"probe": notes["browserProbe"]})
