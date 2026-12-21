"""Offline checks for the evidence used to score and publish a round."""
import tempfile
import unittest
from pathlib import Path

import common
import prompts
import seal
import spec_check


class Evidence(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)

    def test_bad_input_does_not_claim_a_destination(self):
        path = self.root / "input.json"
        with self.assertRaises(ValueError):
            common.write(path, float("nan"))
        common.write(path, {})
        with self.assertRaises(FileExistsError):
            common.write(path, {})

    def test_fingerprint_rejects_symlinks_to_files_and_directories(self):
        tree = self.root / "pattern"
        tree.mkdir()
        data = self.root / "input.json"
        common.write(data, {})
        common.fingerprint(tree, data)
        for target in (data, self.root):
            link = tree / "link"
            link.symlink_to(target)
            with self.assertRaisesRegex(ValueError, "Symlink"):
                common.fingerprint(tree, data)
            link.unlink()

    def test_round_two_requires_a_bound_diagnosis(self):
        scores = {"round": 2}
        seal.seal(seal.score_path(2, self.root), scores)
        seal.seal(self.root / "sealed-diagnosis-round-2.json", {})
        with self.assertRaisesRegex(ValueError, "does not bind"):
            seal.verify(2, self.root)

    def test_invalid_evaluation_reports_a_path(self):
        for ev, path in [(None, "evaluation"), ({"goals": [{"succeedsWhen": 7}]},
                                               "evaluation.goals[0].succeedsWhen")]:
            issues = spec_check.check({}, {"evaluation": ev})
            self.assertIn(path, [issue["path"] for issue in issues])

    def test_sections_only_skips_unrelated_evaluation_fields(self):
        spec = {"sections": [{"title": "List", "entries": [
            {"title": "Item", "body": "One", "sources": []}]}]}
        for item in ({}, {"evaluation": "bad"}, {"evaluation": {"goals": 5}}):
            self.assertEqual(spec_check.check(spec, item, sections_only=True), [])
            self.assertTrue(any(i["path"].startswith("evaluation") for i in spec_check.check(spec, item)))

    def test_sections_only_keeps_valid_holdouts_alongside_malformed_goals(self):
        secret = "Two hidden checks both succeed"
        spec = {"sections": [{"title": "List", "entries": [
            {"title": "Item", "body": secret, "sources": []}]}]}
        item = {"evaluation": {"goals": [{"succeedsWhen": 5}, {"succeedsWhen": secret}]}}
        issues = spec_check.check(spec, item, sections_only=True)
        self.assertEqual([issue["code"] for issue in issues], ["goal_leak"])
        self.assertEqual(issues[0]["path"], "sections[0].entries[0].body")

    def test_schema_matches_the_comparison_and_rating_scales(self):
        taste = prompts.SCHEMAS[prompts.TASTE]["properties"]
        self.assertEqual(taste["winner"]["enum"], ["first", "second", "tie"])
        rating = prompts.SCHEMAS[prompts.RATING]["properties"]
        self.assertEqual(rating["use"]["enum"], ["yes", "maybe", "no"])
        for key in ("idea", "build"):
            self.assertEqual(rating[key]["enum"], [1, 2, 3, 4])
