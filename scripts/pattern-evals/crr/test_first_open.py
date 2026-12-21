"""Check the separation between installation fixtures, first render and interaction."""

import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import browser_smoke as browser
import first_open
import run_crr


class FirstOpenTests(unittest.TestCase):
    def setUp(self):
        self.config = dict(visible=["Flour"], collections={"ingredients": [{"name": "Flour"}]})
        self.lock = dict(
            exports=dict(active={"input:entry#default.ingredients": 7}),
            relations=dict(active={"entry#default.ingredients": 21}),
            fields={"20": {"active": {"name": 45}}, "21": {"active": {"name": 47}}},
        )

    def test_only_empty_inferred_inputs_receive_records_with_their_own_field_ids(self):
        inputs = {"ingredients": [], "members": ["owner"]}
        first_open.supply(self.config, inputs, {"lock": json.dumps(self.lock)})
        self.assertEqual(inputs, {"ingredients": [{"47": "Flour"}], "members": ["owner"]})
        for bindings in ({}, {"ingredients": [{"47": "Rye"}]}):
            before = bindings.copy()
            first_open.supply(self.config, bindings, {})
            self.assertEqual(bindings, before)

    def test_mismatched_and_ambiguous_schemas_do_not_guess_from_field_names(self):
        self.lock["fields"]["21"]["active"]["cost"] = 48
        with self.assertRaisesRegex(ValueError, "installed fields"):
            first_open.supply(self.config, {"ingredients": []}, {"lock": json.dumps(self.lock)})
        self.lock["exports"]["active"]["input:entry#other.ingredients"] = 8
        with self.assertRaisesRegex(ValueError, "identify"):
            first_open.supply(self.config, {"ingredients": []}, {"lock": json.dumps(self.lock)})

    def test_rejects_empty_checks_and_inconsistent_record_shapes(self):
        for config in ({}, {"visible": [" "]}, {"visible": ["!"]}, {"visible": ["Flour"], "collections": {
                "ingredients": [{"name": "Flour"}, {"title": "Rye"}]}}):
            with self.subTest(config=config), self.assertRaises(ValueError):
                first_open.validate(config)

    def test_defaulted_lists_are_reference_arrays_and_do_not_accept_record_bindings(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            for kind in ("Default<Food[], []>", "Confidential<Default<Array<Food>, []>, Team>",
                         "Default<Food[], [{ name: 'Salt' }]>"):
                (root / "main.tsx").write_text("type Input = { ingredients: " + kind + " };")
                bindings = browser.infer_input_bindings(root, "owner", "Menu")
                first_open.supply(self.config, bindings, {})
                self.assertEqual(bindings, {})

    def test_a_ledger_without_its_catalog_keeps_its_pattern_owned_state(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "main.tsx").write_text(
                "type State = { participants: Principal[]; loans: Confidential<Default<Loan[], []>, Team> };")
            config = dict(collections={"tools": [{"name": "Drill"}], "loans": [{"tool": "Drill"}]})
            bindings = browser.infer_input_bindings(root, "owner", "Register")
            first_open.supply(config, bindings, {})
            self.assertEqual(bindings, {"participants": ["owner"]})
            required = {"tools": []}
            first_open.supply(config, required, {})
            self.assertEqual(required, {"tools": []})

    def test_missing_evidence_is_distinct_from_absent_content(self):
        self.assertEqual(first_open.verdict(dict(status="failed")), "unverified")
        self.assertEqual(first_open.verdict(dict(status="verified", desktop={"missingText": []})), "infra")
        self.assertEqual(first_open.verdict(dict(status="verified", desktop={"missingText": []},
                                                 mobile={"missingText": []})), "verified")

    def test_empty_mobile_shelf_fails_even_when_the_probe_and_render_pass(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            item = root / "menu/1"
            (item / "pattern").mkdir(parents=True)
            (item / "pattern/main.tsx").write_text("export default {}")
            spec = root / "menu.json"
            spec.write_text(json.dumps(dict(id="menu", title="Menu", spec={},
                                            evaluation=dict(firstOpen=self.config))))

            def capture(items, cf_bin, assets, results):
                self.assertEqual(items[0]["opening"], self.config)
                self.assertNotIn("firstOpen", items[0]["spec"])
                results["menu::1"] = dict(status="verified", desktop=dict(missingText=[]),
                                          mobile=dict(missingText=["Flour"]),
                                          interaction=dict(status="verified", reason="new_visible_outcome"))

            with patch.object(browser, "browser_batch", side_effect=capture):
                summary, gallery = browser.run_browser_smoke(root, curriculum_dir=spec)
            self.assertIn("First open failed", gallery.read_text())
            self.assertEqual(summary["items"][0]["render_status"], "verified")
            self.assertEqual(summary["items"][0]["first_open_status"], "failed")
            self.assertEqual(summary["failed"], 1)
            report = dict(id="menu", repeat=1, passed=True, failures=[], phases={"compiler": {"passed": True}})
            combined, = run_crr.include_browser([report], summary, visual=False)
            self.assertTrue(combined["native_passed"])
            self.assertFalse(combined["passed"])
