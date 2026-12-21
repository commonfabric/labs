"""Check that a comparison preserves matched settings and distinct verdicts."""
from pathlib import Path
import tempfile
import unittest

from compare import compare, markdown
from staging import write


class ComparisonTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)

    def run_dir(self, model, name="tally", gap=False, missing=False, opening=None, roles=None, **kwargs):
        path = self.base / model
        attempt = path / name / "1"
        attempt.mkdir(parents=True)
        failures = ["unverified_host_behavior"] if gap else []
        report = dict(id=name, repeat=1, tier=1, model=model, evaluator=True,
                      eval_model="judge", eval_reasoning="medium", reasoning="high",
                      prompt="prompt.md", examples="full", seed=42, max_builder_iters=3,
                      passed=not gap, failures=failures, evolution=[],
                      requirements=dict(changes=[], liveUpgrade=None, inspectModelRequests=False),
                      builder_iterations=[dict(failed_gates=["compiler"], builder_seconds=1,
                                               compiler_rules=["D16"]),
                                          dict(failed_gates=[], builder_seconds=2, compiler_rules=[])],
                      phases=dict(iter1_builder=dict(tokens_used=100), builder=dict(tokens_used=200),
                                  compiler=dict(passed=True),
                                  eval_test=dict(failures=failures, tests=[dict(passed=True)])))
        report.update(kwargs)
        write(attempt / "report.json", report)
        item = dict(id=name, repeat="1", render_status="verified", visual_status="verified",
                    interaction_status="verified")
        if roles:
            item.update(roles)
        if opening:
            item.update(first_open_config=opening, first_open_status="failed")
        write(path / "browser_smoke_summary.json", dict(items=[] if missing else [item]))
        return path

    def test_distinguishes_initial_attempt_repairs_and_unverified_behavior(self):
        result = compare([self.run_dir("a"), self.run_dir("b", gap=True), self.run_dir("c", missing=True)])
        a, b, c = (result["models"][key][0] for key in "abc")
        self.assertFalse(a["first"])
        self.assertTrue(a["final"] and a["combined"])
        self.assertEqual(a["builder_tokens"], 300)
        self.assertEqual(a["rules"], ["D16"])
        self.assertTrue(b["suite"])
        self.assertFalse(b["native"] or b["combined"])
        self.assertTrue(c["native"])
        self.assertFalse(c["combined"])
        self.assertEqual(c["interaction"], "infra")
        self.assertIn("unverified_host_behavior", markdown(result))

    def test_comparison_requires_matching_first_open_checks_and_records(self):
        config = dict(visible=["Flour"], collections={"stock": [{"name": "Flour", "grams": 500}]})
        a, b = self.run_dir("a", opening=config), self.run_dir("b", opening=config)
        self.assertIn("first open failed", markdown(compare([a, b])))
        config["collections"]["stock"][0]["grams"] = 100
        for other in (self.run_dir("c"), self.run_dir("d", opening=config)):
            with self.assertRaisesRegex(ValueError, "first-open"):
                compare([a, other])

    def test_compiler_rejection_skips_first_open_and_retains_the_fixture(self):
        config = dict(visible=["Bread"])
        a = self.run_dir("a", opening=config, phases=dict(compiler=dict(passed=False)),
                         passed=False, failures=["compiler"])
        b = self.run_dir("b", opening=config)
        row = compare([a, b])["models"]["a"][0]
        self.assertEqual(row["first_open_config"], config)
        self.assertIsNone(row["first_open"])
        self.assertEqual(row["failures"], ["compiler"])

    def test_matches_role_configuration_and_preserves_application_evidence(self):
        config = {"team": ["owner", "Pat"], "guest": "Jo"}

        def setup(status):
            return dict(principal_inputs=config, principal_inputs_status=status)

        a = self.run_dir("a", roles=setup("applied"))
        b = self.run_dir("b", roles=setup("not_applicable"))
        c = self.run_dir("c", roles=dict(principal_inputs=config))
        d = self.run_dir("d", roles=dict(principal_inputs=config),
                         phases=dict(compiler=dict(passed=False)), passed=False, failures=["compiler"])
        result = compare([a, b, c, d])
        rows = [result["models"][key][0] for key in "abcd"]
        self.assertEqual([r["principal_inputs_status"] for r in rows],
                         ["applied", "not_applicable", "infra", None])
        self.assertTrue(all(r["principal_inputs"] == config for r in rows))
        self.assertEqual([r["combined"] for r in rows], [True, True, False, False])
        self.assertIn("principal inputs infra", markdown(result))
        self.assertEqual(rows[-1]["failures"], ["compiler"])
        config["team"].reverse()
        for other in (self.run_dir("e", roles=setup("applied")), self.run_dir("f")):
            with self.assertRaisesRegex(ValueError, "principal inputs"):
                compare([a, other])

    def test_suite_can_pass_without_the_required_evidence(self):
        required = dict(changes=[dict(expect="state")], liveUpgrade=None, inspectModelRequests=True)
        a = self.run_dir("a", requirements=required)
        b = self.run_dir("b", requirements=required, gap=True)
        result = compare([a, b])
        for model in "ab":
            row, = result["models"][model]
            self.assertTrue(row["suite"])
            self.assertFalse(row["native"] or row["combined"])
            self.assertIn("unverified_evolution", row["failures"])
            self.assertIn("unverified_model_requests", row["failures"])
        self.assertIn("unverified_host_behavior", markdown(result))
        for other in (self.run_dir("c"), self.run_dir("d", requirements=None),
                      self.run_dir("e", requirements=dict(required, changes=[dict(expect="nothing")]))):
            with self.assertRaisesRegex(ValueError, "requirements"):
                compare([a, other])

    def test_rejects_unmatched_attempts_and_conditions(self):
        a = self.run_dir("a")
        for other in (a, self.run_dir("b", seed=5), self.run_dir("c", name="other"),
                      self.run_dir("d", evolution_mode="replay_only"), self.run_dir("e", evaluator=False),
                      self.run_dir("f", evolution=[{}]), self.run_dir("g", requirements=dict(
                          changes=[], inspectModelRequests=False, liveUpgrade=""))):
            with self.subTest(other=other), self.assertRaises(ValueError):
                compare([a, other])
