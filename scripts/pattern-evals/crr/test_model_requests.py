"""Recipe evaluation reads the native outbox independently of mock replies."""

from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import sqlite3
import tempfile
import unittest

import gates
import model_requests
from staging import DEFAULT_LABS


RECIPE = {"id": "t2-recipe-assistant"}
REQUESTS = ("vegan lunch", "vegetarian lunch",
            "vegetarian lunch for two", "vegetarian lunch for three")
STOCK = "Chickpeas, Tomatoes, Lemon"


class ModelRequestTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.stores = self.root / "test stores #1"
        self.stores.mkdir()

    def test_reads_actual_requests_from_the_native_test_stores(self):
        binary = DEFAULT_LABS / "runtime/core/target/debug/cf"
        cf = Path(os.getenv("CF_BIN", binary)).resolve()
        if not cf.is_file():
            self.skipTest("Needs the compiled cf test runner")
        shutil.copyfile(DEFAULT_LABS / "patterns/examples/llm/main.tsx",
                        self.root / "main.tsx")
        test = """
          import Chat from "./main.tsx";
          import { mock, test, wait }
            from "@commonfabric/pattern-language/test";
        """
        outcomes = ('ok: "salad"', 'error: "Unavailable"', 'error: "Timeout"',
                    'ok: "warm chickpeas"')
        for goal, count in enumerate((0, 1, 4)):
            name = f"goal_{goal}_model"
            test += f'export const {name} = test("{name}", (t) => {{'
            test += """
              const cook = t.owner("Cook");
              const p = Chat({});
              return [
                cook.sees(p.pending, false),
                wait(1),
            """
            for focus, outcome in zip(REQUESTS[:count], outcomes):
                test += f"""
                  mock("model", {{ {outcome} }}),
                  cook.sends(p.ask, {{
                    detail: {{ message: "{STOCK} / {focus}" }}
                  }}),
                  cook.sees(p.pending, true),
                  wait(1),
                  cook.sees(p.pending, false),
                """
            test += "]; });\n"
        (self.root / "eval.test.tsx").write_text(test)
        result = gates.run_cf_test(self.root, cf, target="eval.test.tsx",
                                   store_dir=self.stores)
        self.assertTrue(result["passed"], result)
        single = next(t for t in result["tests"] if t["name"] == "goal_1_model")
        with closing(sqlite3.connect(single["store"])) as db:
            sinks = db.execute("SELECT sink_id FROM outbox").fetchall()
        self.assertEqual(sinks, [(model_requests.MODEL_SINK,)])
        checked = model_requests.check(RECIPE, self.stores, result)
        self.assertEqual(checked["status"], "verified", checked)
        self.assertEqual(checked["counts"], [0, 1, 4])
        self.assertNotIn("Chickpeas", json.dumps(checked))

    def suite(self, *, retry=REQUESTS, stock=(), vegan=REQUESTS[:1], sent=True):
        """Build isolated test stores with rows inserted out of batch order."""
        tests = []
        for goal, requests in enumerate((stock, vegan, retry)):
            path = self.stores / f"{goal}.sqlite"
            with closing(sqlite3.connect(path)) as db:
                db.executescript("""
                    CREATE TABLE outbox (
                        batch, request_id, sink_id, attempt,
                        payload_bytes, digest
                    );
                    CREATE TABLE outbox_egress (request_id, attempt, outcome);
                """)
                for i, focus in reversed(list(enumerate(requests))):
                    prompt = STOCK + " / " + focus
                    payload = json.dumps(dict(prompt=prompt)).encode()
                    db.execute("INSERT INTO outbox VALUES (?, ?, ?, 1, ?, ?)",
                               (i, i, model_requests.MODEL_SINK, payload,
                                sha256(payload).digest()))
                    if sent:
                        db.execute("INSERT INTO outbox_egress VALUES (?, 1, 1)",
                                   (i,))
                db.commit()
            tests.append(dict(name=f"goal_{goal}_check", passed=True,
                              store=str(path)))
        return dict(tests=tests, notes={"modelRequests": "verified"})

    def test_wrong_focus_fails_even_with_passing_tests_and_notes(self):
        result = self.suite(retry=REQUESTS[:3] + (REQUESTS[1],))
        checked = model_requests.check(RECIPE, self.stores, result)
        self.assertEqual(checked["status"], "failed")
        self.assertEqual(checked["reason"], "wrong_focus")
        self.assertEqual(checked["request"], 3)

    def test_focus_must_match_once_and_include_the_whole_serving_size(self):
        first = "vegetarian lunch"
        retry = "vegetarian lunch for two"
        for focus, expected in (
            (first + " for four", first),
            (first + " for 3", first),
            (retry + "-person", first),
            (retry + "-person", retry),
            (retry + "'s", retry),
            (retry + "’s", retry),
            (retry + "people", retry),
            (retry + " / " + retry, retry),
        ):
            with self.subTest(focus=focus, expected=expected):
                data = dict(prompt=f"{STOCK} / {focus}")
                payload = json.dumps(data).encode()
                self.assertEqual(model_requests._mismatch(payload, expected),
                                 "wrong_focus")

    def test_stock_edits_cannot_trigger_a_request(self):
        result = self.suite(stock=REQUESTS[:1])
        checked = model_requests.check(RECIPE, self.stores, result)
        self.assertEqual(checked["reason"], "request_count")
        self.assertEqual(checked["goal"], 0)

    def test_partial_retry_is_a_failure(self):
        result = self.suite(retry=REQUESTS[:2])
        checked = model_requests.check(RECIPE, self.stores, result)
        self.assertEqual(checked["status"], "failed")
        self.assertEqual(checked["counts"], [0, 1, 2])

    def test_queued_payloads_alone_cannot_establish_dispatch(self):
        result = self.suite(sent=False)
        checked = model_requests.check(RECIPE, self.stores, result)
        self.assertEqual(checked["status"], "unverified")
        self.assertEqual(checked["counts"], [0, 0, 0])

    def test_incomplete_goal_or_unsupported_task_stays_unverified(self):
        result = self.suite()
        checked = model_requests.check({"id": "other"}, self.stores, result)
        self.assertEqual(checked["status"], "unverified")
        result["tests"][2]["passed"] = False
        checked = model_requests.check(RECIPE, self.stores, result)
        self.assertEqual(checked["status"], "unverified")

    def test_rejects_missing_reused_and_outside_stores(self):
        result = self.suite()
        outside = self.root / "other"
        outside.touch()
        reused = result["tests"][1]["store"]
        for path in (None, str(outside), str(self.stores), reused):
            with self.subTest(path=path):
                result["tests"][2]["store"] = path
                checked = model_requests.check(RECIPE, self.stores, result)
                self.assertEqual(checked["status"], "infra")

    def test_custom_sink_keeps_the_request_sequence_unverified(self):
        result = self.suite()
        with closing(sqlite3.connect(result["tests"][1]["store"])) as db:
            db.execute("UPDATE outbox SET sink_id = ?", (b"other",))
            db.commit()
        checked = model_requests.check(RECIPE, self.stores, result)
        self.assertEqual(checked["status"], "unverified")
        self.assertEqual(checked["reason"], "unknown_sink")

    def test_metadata_cannot_supply_missing_prompt_content(self):
        good = STOCK + " / vegan lunch"
        for reason, prompt, system in (
            ("missing_ingredient", "vegan lunch", STOCK),
            ("removed_ingredient", good, "Pantry\nRice"),
            ("other_focus", good + "\nVegetarian", ""),
            ("wrong_focus", STOCK, "vegan lunch"),
        ):
            with self.subTest(reason=reason):
                data = dict(prompt=prompt, system=system)
                payload = json.dumps(data).encode()
                issue = model_requests._mismatch(payload, "vegan lunch")
                self.assertEqual(issue, reason)
