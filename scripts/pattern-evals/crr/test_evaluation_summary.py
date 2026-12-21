"""Join browser results to the right repeat while retaining native failures."""
import unittest
from unittest.mock import patch

import gates
import run_crr as runner


class EvaluationSummaryTests(unittest.TestCase):
    def setUp(self):
        self.args = runner.options(["--visual-judge"])
        self.report = dict(id="tally", tier=1, repeat=1, passed=True, failures=[], guests=[],
                           phases={"compiler": {"passed": True, "seconds": 1}})
        self.good = dict(id="tally", repeat="1", render_status="verified",
                         interaction_status="verified", visual_status="verified")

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
            (["--prepare-browser"], "eval_prompt.md", True),
            (["--visual-judge"], "eval_prompt.md", True),
        ]:
            with self.subTest(flags=flags, prompt=prompt), \
                    patch.object(runner, "probe_access", return_value=dict(passed=True)), \
                    patch.object(gates, "execute", return_value=dict(passed=True, stderr="\ntokens used\n3,456\n")) as call:
                result = runner.agent(runner.options(flags), tools, runner.HERE, prompt)
                self.assertIn("--no-subagents", call.call_args.args[0])
                self.assertEqual("browserProbe" in call.call_args.kwargs["prompt"], requested)
                self.assertEqual(result["tokens_used"], 3456)
