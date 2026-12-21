"""Check curriculum principal bindings at the local browser installation boundary."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import browser_smoke as browser
import principal_inputs


class PrincipalInputTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.source = self.root / "meeting/1/pattern/main.tsx"
        self.source.parent.mkdir(parents=True)
        self.source.write_text("type State = { guest: Principal; group: Principal[] };")
        self.config = dict(group=["owner", "Rob", "Lee", "Pat"], guest="Joy")
        self.exports = {"input:entry#default.guest": 1, "input:entry#default.group": 2}
        self.keys = []
        self.calls = []

    def cli(self, args):
        self.calls.append(args[1])
        self.assertEqual(args[0], "pinned-cf")
        if args[1] == "keygen":
            self.keys.append(args[2])
            args[2].write_text("disposable")
            return json.dumps(dict(did=f"person-{len(self.keys)}"))
        if args[1] == "create":
            return '{"address": "space"}'
        if args[1] == "save":
            lock = json.dumps(dict(exports=dict(active=self.exports)))
            return json.dumps(dict(lineage="version", lock=lock))
        self.assertEqual(args[1], "instantiate")
        self.bindings = json.loads(args[args.index("--bindings") + 1])
        return '{"instance": "example"}'

    def deploy(self, item):
        with patch.object(browser, "run_cli", side_effect=self.cli):
            browser.deploy("pinned-cf", "ws", "key", "journal", "creator", item)

    def test_trusted_roles_use_disposable_keys_and_survive_the_browser_report(self):
        curriculum = self.root / "meeting.json"
        curriculum.write_text(json.dumps(dict(id="meeting", title="Meeting", spec={},
                                              evaluation=dict(principalInputs=self.config))))
        (self.source.parent.parent / "spec.json").write_text(curriculum.read_text())
        self.assertIsNone(browser.discover_items(self.root)[0]["principal_inputs"])

        def capture(items, cf_bin, assets, results):
            item, = items
            self.assertNotIn("principalInputs", item["spec"])
            self.deploy(item)
            interaction = dict(status="verified", reason="new_visible_outcome")
            results[item["key"]] = dict(status="verified", interaction=interaction)

        with patch.object(browser, "browser_batch", side_effect=capture):
            summary, _ = browser.run_browser_smoke(self.root, curriculum_dir=curriculum)
        self.assertEqual(self.calls, ["create", "save"] + ["keygen"] * 4 + ["instantiate"])
        self.assertTrue(all(not key.exists() for key in self.keys))
        self.assertEqual(self.bindings, dict(group=["creator", "person-1", "person-2", "person-3"],
                                             guest="person-4"))
        smoke = json.loads((self.source.parent.parent / "browser_smoke.json").read_text())
        for row in (smoke, summary["items"][0]):
            self.assertEqual(row["principal_inputs"], self.config)
            self.assertEqual(row["principal_inputs_status"], "applied")
        self.assertEqual(smoke["bindings"], self.bindings)

    def test_no_entry_inputs_keeps_the_patterns_own_state(self):
        self.exports = {"input:entry#default.title": 1}
        self.source.write_text("type State = { title: string };")
        item = dict(pattern_dir=self.source.parent, title="Meeting", principal_inputs=self.config)
        self.deploy(item)
        self.assertEqual(item["principal_inputs_status"], "not_applicable")
        self.assertEqual(self.bindings, {"title": "Meeting"})
        self.assertEqual(self.keys, [])

    def test_only_a_complete_unambiguous_group_can_be_instantiated(self):
        item = dict(pattern_dir=self.source.parent, title="Meeting", principal_inputs=self.config)
        for fields in ({}, {"input:entry#default.group": 1},
                       {**self.exports, "input:entry#second.group": 3},
                       {"input:entry#default.group": 1, "input:entry#other.guest": 2}):
            self.exports = fields
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                self.deploy(item)
        self.exports = {"input:entry#default.guest": 1, "input:entry#default.group": 2}
        for decl in ("group: string[]; guest: Principal", "group: Principal[]; guest: string",
                     "group: Default<Principal[], []>; guest: Principal",
                     "group: Principal[]; guest?: Principal"):
            self.source.write_text("type State = { " + decl + " };")
            with self.subTest(decl=decl), self.assertRaises(ValueError):
                self.deploy(item)
        self.assertNotIn("instantiate", self.calls)
        self.assertEqual(self.keys, [])

    def test_extra_principals_cannot_inherit_the_owner_by_declaration_order(self):
        self.exports["input:entry#default.extra"] = 3
        group = "guest: Principal; group: Principal[];"
        for fields in ("extra: Principal; " + group, group + " extra: Principal;",
                       group + " extra: Principal[];",
                       group + " extra: Default<Principal[], []>;"):
            self.source.write_text("type State = { " + fields + ' }; type Role = UserRole<"extra">;')
            item = dict(pattern_dir=self.source.parent, title="Meeting", principal_inputs=self.config)
            with self.subTest(fields=fields), self.assertRaisesRegex(ValueError, "Unassigned.*extra"):
                self.deploy(item)
        self.assertNotIn("instantiate", self.calls)
        self.assertTrue(all(not key.exists() for key in self.keys))

    def test_ambiguous_slots_and_reused_identifiers_fail_closed(self):
        for config in ({}, {"group": []}, {"group": ["owner", "owner"]},
                       {"guest": "Jo"}, {"group": ["owner", "Lee"], "guest": "Lee"},
                       {"group": ["owner", 1]}):
            with self.subTest(config=config), self.assertRaises(ValueError):
                principal_inputs.validate(config)
        item = dict(pattern_dir=self.source.parent, title="Meeting", principal_inputs=self.config)
        for identities in (["creator"], ["other", "other"]):
            with patch.object(browser, "fresh_principal", side_effect=identities), self.assertRaises(RuntimeError):
                self.deploy(item)
        self.assertNotIn("instantiate", self.calls)
