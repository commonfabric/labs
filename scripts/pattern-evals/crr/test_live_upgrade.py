import copy
import json
from pathlib import Path
from subprocess import CompletedProcess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import live_upgrade
from staging import CURRICULUM, DEFAULT_LABS


def mapping():
    return {
        "lend": dict(verb="lendTool", payload=dict(name="$borrower", code="$tool", date="$due")),
        "return": dict(verb="takeReturn", payload=dict(id="$tool")),
        "shelf": dict(verb="setShelf", payload=dict(id="$tool", label="$code")),
        "note": dict(verb="returnWithNote", payload=dict(id="$tool", message="$note")),
    }


def local_trial(root, versions=()):
    replies = [{"did": "first"}, {"did": "second"}, {"deployment": "space"}]
    with patch.object(live_upgrade.Trial, "run", side_effect=replies):
        return live_upgrade.Trial(root, "cf", root, {}, versions, mapping(), dict(installs=[]))


def register(*, code="", noted=False):
    rows = [
        "T1 · Drill\nShelf []\nOn the shelf",
        f"T2 · Level\nShelf [{code}]\nOn loan",
        "T3 · Jigsaw\nShelf []\n" + ("On the shelf" if noted else "On loan"),
        "T4 · Sander\nShelf []\nOn the shelf",
        "T5 · Wrench\nShelf []\nOn the shelf",
        "T1 · Returned: Lin · due 2027-06-09\nNote []",
        "T2 · Current loan: Mei · due 2027-06-14\nNote []",
        "T3 · " + ("Returned" if noted else "Current loan") + ": Owen · due 2027-06-11\nNote [" +
        (live_upgrade.NOTE if noted else "") + "]",
    ]
    return dict(rows=rows, text="\n".join(rows))


def replace(view, old, new):
    rows = [row.replace(old, new) for row in view["rows"]]
    return dict(rows=rows, text="\n".join(rows))


class LiveUpgradeTests(unittest.TestCase):
    def test_mapping_can_only_name_exports_and_rename_payload_keys(self):
        values = mapping()
        self.assertEqual(live_upgrade.commands(values), values)
        for bad in ("../lend", "lend/other", "--key", "lend?query", [], None):
            values["lend"]["verb"] = bad
            with self.assertRaises(live_upgrade.Unverified):
                live_upgrade.commands(values)
        for updates in (dict(name="$tool"), dict(name="Lin"), dict(extra="$code"),
                        dict(code=None), dict(code=["$tool"])):
            values = mapping()
            values["lend"]["payload"].update(updates)
            with self.assertRaises(live_upgrade.Unverified):
                live_upgrade.commands(values)

    def test_changed_curriculum_or_missing_revision_cannot_start_a_deployment(self):
        item = json.loads((DEFAULT_LABS / CURRICULUM / "tier2/t2-inventory-evolution.json").read_text())
        changed = copy.deepcopy(item)
        changed["evaluation"]["changes"].reverse()
        revisions = [(Path(str(n)), str(n)) for n in range(3)]
        with patch.object(live_upgrade, "Trial") as trial:
            for task, plans, adapter in ((changed, revisions, mapping()), (item, revisions[:-1], mapping()),
                                         (item, revisions, dict(passed=True)), (item, revisions, None)):
                result = live_upgrade.check(Path("cf"), Path(), task, plans, adapter)
                self.assertEqual(result["status"], "unverified")
                self.assertFalse(result["passed"])
            trial.assert_not_called()

    def test_missing_or_ambiguous_records_leave_the_register_unverified(self):
        for old, new in (("Returned", "Not returned"), ("On loan", "Available / On loan"),
                         ("On loan", "Available\nOn loan"), ("On the shelf", "Not available"),
                         ("Drill", "Level"), ("T1 · Returned", "T4 · Returned"),
                         ("Mei", "Lin"), ("Owen", "Owen Owen"),
                         ("2027-06-11", "Friday"), ("2027-06-11", "2027-06-09 or 2027-06-11"),
                         ("Shelf []", "Shelf []\nShelf [A1]"), ("Note []", "")):
            with self.subTest(old=old, new=new):
                view = replace(register(), old, new)
                with self.assertRaises(live_upgrade.Unverified):
                    live_upgrade.verify_register(view, revision=3, returned=True, lent=True)

    def test_recognized_wrong_register_values_fail_the_live_check(self):
        state = dict(revision=3, returned=True, lent=True)
        live_upgrade.verify_register(register(), **state)
        for old, new in (("2027-06-11", "2027-06-09"), ("2027-06-14", "June 11, 2027"),
                         ("On loan", "Available"), ("On the shelf", "Checked out"),
                         ("Current loan", "Returned"), ("Returned", "Current loan"),
                         ("Shelf []", "Shelf [A1]"), ("Note []", "Note [stale]")):
            with self.subTest(old=old, new=new):
                view = replace(register(), old, new)
                with self.assertRaises(live_upgrade.Failed):
                    live_upgrade.verify_register(view, **state)

    def test_code_and_note_belong_only_to_the_rehearsal_and_the_right_records(self):
        view = register(code="B7", noted=True)
        state = dict(revision=3, returned=True, lent=True)
        live_upgrade.verify_register(view, code=True, noted=True, **state)
        with self.assertRaises(live_upgrade.Failed):
            live_upgrade.verify_register(view, **state)
        for first, second in ((0, 1), (5, 7)):
            rows = view["rows"].copy()
            a, av = rows[first].rsplit("[", 1)
            b, bv = rows[second].rsplit("[", 1)
            rows[first], rows[second] = a + "[" + bv, b + "[" + av
            with self.assertRaises(live_upgrade.Failed):
                live_upgrade.verify_register(dict(rows=rows, text="\n".join(rows)),
                                             code=True, noted=True, **state)

    def test_stalled_capture_identifies_the_checkpoint(self):
        with TemporaryDirectory() as tmp:
            trial = local_trial(Path(tmp))
            trial.ws = "ws://127.0.0.1"
            trial.instance = "/register"
            with patch.object(live_upgrade.runner_process, "run", side_effect=TimeoutError("stalled")):
                with self.assertRaisesRegex(RuntimeError, "after-shelf"):
                    trial.observe("after-shelf")

    def test_only_a_handler_refusal_establishes_the_duplicate_was_refused(self):
        with patch.object(live_upgrade.runner_process, "run") as run:
            def result(code, category, status):
                run.return_value = CompletedProcess([], code, json.dumps({"class": category, "status": status}))

            result(0, None, "committed")
            trial = local_trial(Path())
            with self.assertRaises(live_upgrade.Failed):
                trial.run("cf", "call", refused=True)
            result(24, "admission", "refused")
            with self.assertRaises(live_upgrade.Unverified):
                trial.run("cf", "call", refused=True)
            result(24, "handler", "refused")
            self.assertEqual(trial.run("cf", "call", refused=True)["status"], "refused")

    def test_rehearsal_must_install_the_exact_checked_plan_with_the_reconciled_lock(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            lock = {"lineage": "original"}
            (root / "root.lock").write_text(json.dumps(lock))
            versions = [(root, "first"), (root, "second")]
            trial = local_trial(root, versions)
            trial.space = "/space"
            trial.name = "copy"
            trial.ws = "ws://127.0.0.1"
            reply = dict(status="committed", revision=2, lineage="original", plan_hash="second")
            for changed in (dict(revision=1), dict(lineage="different"), dict(plan_hash="first")):
                with patch.object(trial, "cli", side_effect=[{}, dict(reply, **changed)]):
                    with self.assertRaises(RuntimeError):
                        trial.save(2)
            self.assertEqual(trial.data["installs"], [])
            with patch.object(trial, "cli", side_effect=[{}, reply]):
                trial.save(2)
            self.assertEqual(trial.data["installs"], [dict(deployment="copy", plan="second", revision=2)])
