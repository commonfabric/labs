"""Compiled-row runner contracts with local tools and no model calls."""
import contextlib
import io
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

import gates
import run_crr as runner
import staging as st
import upgrade_check

LABS = st.DEFAULT_LABS
DEBUG = LABS / "runtime/core/target/debug"
CF = Path(os.environ.get("CF_BIN", DEBUG / "cf")).resolve()
COMPILER = Path(os.environ.get("COMPILER_BIN", DEBUG / "commonfabric-compiler")).resolve()
COUNTER = LABS / "patterns/examples/counter"
NOTES = dict(unexpressible=[], nativeFellBackToGuest=False)



def fixture():
    return dict(id="small", title="Small", tier=1, spec=dict(
        idea=dict(name="Count", does="Count one", why="See the total",
                  scenario="Count visits", people=["Ada"], agent="", look=""),
        verbs=[dict(name="Add", does="Count a visitor")],
        sections=[dict(title="Visits", entries=[dict(title="Start", body="Zero", sources=[])])]),
        evaluation=dict(goals=[dict(who="Ada", role="owner", tries="Add a visitor",
                                    succeedsWhen="SECRET_GOAL_ASSERTION")],
                        surface="native", notes="HIDDEN_NOTES_FOR_JUDGE", primitives=["handler"]))


def report(kind, tests, diagnostics=None):
    return json.dumps(dict(kind=kind, tests=tests, diagnostics=diagnostics or [], seed=42))


class Temporary(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.item = fixture()
        self.path = self.root / "tier1/small.json"
        self.path.parent.mkdir()
        st.write(self.path, self.item)


class Tier3Tests(Temporary):
    def test_tier_filter_selects_exactly_six_items(self):
        args = runner.options(["--labs", str(LABS), "--tier", "3"])
        items = st.load_curriculum(args.curriculum, tier=args.tier)
        self.assertEqual([item["id"] for item in items], [
            "t3-allergy-potluck", "t3-band-setlist", "t3-care-handover",
            "t3-garden-birds", "t3-hiring-panel", "t3-night-sky",
        ])
        self.assertEqual(sum(item["evaluation"]["surface"] == "native" for item in items), 3)
        for item in items:
            self.assertEqual(item["tier"], 3)
            self.assertEqual(item["evaluation"]["tier"], 3)

    def test_tier_three_specs_pass_checks_and_keep_evaluation_private(self):
        for item in st.load_curriculum(LABS / st.CURRICULUM, tier=3):
            with self.subTest(item=item["id"]):
                self.assertEqual(st.check(item["spec"], item), [])
                workspace = self.root / item["id"]
                st.stage_workspace(workspace, item, LABS)
                st.assert_no_evaluation_leak(workspace, item)


class DiverseTests(Temporary):
    def test_model_curricula_require_outgoing_request_evidence(self):
        for directory in (LABS / st.CURRICULUM, st.HERE / "diverse-specs", st.HERE / "diverse-specs-v2"):
            for item in st.load_curriculum(directory):
                if "generateText" in item["evaluation"]["primitives"]:
                    self.assertTrue(runner.requirements(item)["inspectModelRequests"], item["id"])
                    self.assertTrue(runner.evaluation_input(item, [])["inspectModelRequests"])

    def test_specialized_checks_only_apply_to_their_complete_task(self):
        directory = LABS / st.CURRICULUM
        recipe, = st.load_curriculum(directory, item_id="t2-recipe-assistant")
        schedule = runner.evaluation_input(recipe, [])["recipeRequests"]
        self.assertEqual([len(goal) for goal in schedule], [0, 1, 4])
        recipe["evaluation"]["goals"].pop()
        self.assertNotIn("recipeRequests", runner.evaluation_input(recipe, []))
        inventory, = st.load_curriculum(directory, item_id="t2-inventory-evolution")
        changes = inventory["evaluation"]["changes"]
        for i in range(len(changes)):
            self.assertNotIn("mapInventoryVerbs", runner.evaluation_input(inventory, changes[:i]))
        self.assertTrue(runner.evaluation_input(inventory, changes)["mapInventoryVerbs"])
        inventory["evaluation"]["liveUpgrade"] = "A different task"
        self.assertNotIn("mapInventoryVerbs", runner.evaluation_input(inventory, changes))

    def test_alternate_curriculum_selects_checks_by_requirements(self):
        for name, phase in [("t2-inventory-evolution", "live_upgrade"),
                            ("t2-recipe-assistant", "model_requests")]:
            path = self.root / (name + ".json")
            item = st.load(LABS / st.CURRICULUM / "tier2" / path.name)
            item["title"] = "Another title"
            item["evaluation"]["notes"] = "Custom context"
            path.write_text(json.dumps(item))
            args = runner.options(["--labs", str(self.root), "--curriculum", str(path),
                                   "--with-evaluator", "--run-evolution"])
            selected, = st.load_curriculum(args.curriculum)
            data = runner.evaluation_input(selected, selected["evaluation"]["changes"])
            self.assertIn("recipeRequests" if phase == "model_requests" else "mapInventoryVerbs", data)
            selected["evaluation"]["goals"].pop()
            report = runner.Attempt(args, {}, selected, 1, self.root, self.root).report
            runner.finish_report(report)
            self.assertEqual(report["phases"][phase]["reason"], "unsupported_requirements")
            self.assertIn("unverified_" + phase, report["failures"])

    def test_live_check_receives_only_the_three_compiled_revisions_after_replay(self):
        item, = st.load_curriculum(LABS / st.CURRICULUM, item_id="t2-inventory-evolution")
        options = runner.options(["--with-evaluator", "--run-evolution", "--existing-pattern", str(COUNTER)])
        attempt = runner.Attempt(options, {"CF_BIN": "cf"}, item, 1, self.root / "work", self.root)
        phases = attempt.report["phases"]

        def compiled(pattern):
            attempt.plan = "initial"
            (pattern / "root.lock").write_text("initial")
            return True

        def replay(pattern, step, change):
            attempt.history.append(change)
            n = step["step"]
            if change["expect"] == "source":
                attempt.plan = f"plan{n}"
            step["passed"] = True
            phases[f"step{n}_eval_test"] = dict(notes=dict(liveUpgrade={"revision": n}))
            current = attempt.work / f"step{n}_pattern"
            shutil.copytree(pattern, current)
            (current / "root.lock").write_text(attempt.plan)
            (current / "main.tsx").write_text(f"step {n}")
            return current

        with patch.object(attempt, "gates", compiled), patch.object(attempt, "evaluate"), \
                patch.object(attempt, "evolve", replay), patch.object(runner.live_upgrade, "check") as check:
            check.return_value = dict(passed=False, status="failed", infra=False, seconds=1)
            attempt.run()
        check.assert_called_once()
        _, _, selected, revisions, adapter = check.call_args.args
        self.assertEqual(selected, item)
        self.assertEqual(adapter, {"revision": 5})
        self.assertEqual([p.name for p in self.root.glob("revision_*")], ["revision_2"])
        self.assertEqual((self.root / "revision_2/root.lock").read_text(), "plan3")
        self.assertEqual((self.root / "revision_2/main.tsx").read_text(), "step 3")
        self.assertEqual((self.root / "evolved/main.tsx").read_text(), "step 5")
        self.assertEqual([(path.name, plan) for path, plan in revisions],
                         [("pattern", "initial"), ("step3_pattern", "plan3"), ("step5_pattern", "plan5")])
        runner.finish_report(attempt.report)
        self.assertEqual(attempt.report["failures"], ["live_upgrade_fail"])

    def test_wild_suite_passes_checks_and_keeps_evaluation_private(self):
        items = st.load_curriculum(st.HERE / "diverse-specs", tier=3)
        self.assertEqual([item["id"] for item in items], [
            "d1-battleship", "d2-fair-share", "d3-cozy-poll", "d4-habit-streaks",
            "d5-meal-shopping", "d6-cursor-board", "d7-topic-board", "d8-reward-wheel",
        ])
        for item in items:
            with self.subTest(item=item["id"]):
                self.assertEqual(st.check(item["spec"], item), [])
                idea, ev = item["spec"]["idea"], item["evaluation"]
                self.assertNotIn("agent", idea)
                self.assertEqual(ev["tier"], 3)
                guest = item["id"] in {"d1-battleship", "d6-cursor-board", "d8-reward-wheel"}
                self.assertEqual(ev["surface"], "native-with-guest" if guest else "native")
                self.assertEqual("look" in idea, guest)
                self.assertEqual("guest" in ev["primitives"], guest)
                for key in ("notes", "brings", "great", "goals"):
                    self.assertTrue(ev[key])
                for goal in ev["goals"]:
                    self.assertIn(goal["role"], ("reader", "writer", "owner"))
                    self.assertIn(goal["who"], idea["people"])
                    self.assertTrue(goal["tries"] and goal["succeedsWhen"])
                workspace = self.root / item["id"]
                st.stage_workspace(workspace, item, LABS, examples="minimal")
                st.assert_no_evaluation_leak(workspace, item)


class StagingTests(Temporary):
    def setUp(self):
        super().setUp()
        self.labs = self.root / "labs"
        for guide in st.GUIDES.values():
            self.make(guide, "State changes in a plain evaluation.")
        for directory, names in st.EXAMPLES.items():
            for name in names:
                self.make(f"patterns/{directory}/{name}", "export const a = 1")
        self.make("patterns/examples/counter/hidden.json", "SECRET_GOAL_ASSERTION")
        self.builder = self.root / "builder"

    def make(self, rel, text):
        path = self.labs / rel
        path.parent.mkdir(exist_ok=True, parents=True)
        path.write_text(text)

    def test_filters_single_file_and_optional_fields(self):
        second = self.root / "nested/tier2/other.json"
        second.parent.mkdir(parents=True)
        st.write(second, dict(self.item, tier=2, id="another"))
        self.assertEqual([x["id"] for x in st.load_curriculum(self.root)], ["another", "small"])
        self.assertEqual(st.load_curriculum(self.root, 2)[0]["id"], "another")
        self.assertEqual(st.load_curriculum(self.root, item_id="small"), st.load_curriculum(self.path))
        self.assertEqual(st.load_curriculum(self.path)[0]["evaluation"]["changes"], [])
        with self.assertRaises(ValueError):
            st.load_curriculum(self.path, tier=2)

    def test_spec_checker_and_skip(self):
        wrong = self.root / "wrong.json"
        st.write(wrong, dict(self.item, spec={}))
        with self.assertRaisesRegex(ValueError, "missing"):
            st.load_curriculum(wrong)
        self.assertEqual(st.load_curriculum(wrong, skip_spec_check=True)[0]["spec"], {})

    def test_only_public_spec_and_allowlisted_readonly_docs(self):
        st.stage_workspace(self.builder, self.item, self.labs)
        self.assertEqual(st.load(self.builder / "spec.json"),
                         dict(self.item["spec"], id="small", title="Small"))
        for rel in st.files(self.builder):
            path = self.builder / rel
            self.assertFalse(path.stat().st_mode & 0o222)
            self.assertNotIn("SECRET_GOAL_ASSERTION", st.read(path))
            self.assertNotIn("HIDDEN_NOTES", st.read(path))
            self.assertNotEqual(path.name, "hidden.json")
        self.assertEqual(len(list(st.files(self.builder))), 25)
        presence = self.builder / "docs/examples/examples/presence-status"
        self.assertEqual(sorted(st.files(presence)), [Path("main.test.tsx"), Path("main.tsx")])
        guest = self.builder / "docs/examples/examples/guest-counter"
        self.assertEqual(
            sorted(st.files(guest)),
            [Path("contract.ts"), Path("guest.ts"), Path("index.html"), Path("main.test.tsx"), Path("main.tsx")],
        )
        guest_list = self.builder / "docs/examples/examples/guest-list"
        self.assertEqual(
            sorted(st.files(guest_list)),
            [Path("contract.ts"), Path("guest.ts"), Path("index.html"), Path("main.test.tsx"), Path("main.tsx")],
        )
        with self.assertRaises(FileExistsError):
            st.stage_workspace(self.builder, self.item, self.labs)

    def test_minimal_stages_only_both_counters(self):
        st.stage_workspace(self.builder, self.item, self.labs, examples="minimal")
        self.assertEqual(set(st.files(self.builder / "docs/examples")), {
            Path("counter/main.tsx"), Path("counter/counter.test.tsx"),
            *(Path("examples/guest-counter") / name for name in
              ("main.tsx", "contract.ts", "guest.ts", "index.html", "main.test.tsx")),
        })

    def test_none_stages_only_guides_and_public_spec(self):
        st.stage_workspace(self.builder, self.item, self.labs, examples="none")
        self.assertFalse((self.builder / "docs/examples").exists())
        self.assertEqual(set(st.files(self.builder)), {
            Path("spec.json"), Path("docs/compiled.md"), Path("docs/pattern-language.md"),
            Path("docs/pattern-tests.md"),
        })

    def test_examples_option_applies_to_all_phases(self):
        self.assertEqual(runner.options([]).examples, "full")
        self.item["evaluation"]["changes"] = [{"from": "Ada", "text": "Add one", "expect": "state"}]
        path = self.root / "evolving.json"
        st.write(path, self.item)
        out = self.root / "out"
        with contextlib.redirect_stdout(io.StringIO()):
            runner.main(["--dry-run", "--keep-workspaces", "--labs", str(self.labs),
                         "--curriculum", str(path), "--examples", "none", "--out", str(out)])
        for phase in ("builder", "eval", "step1_agent", "step1_eval"):
            docs = out / "small/1/work" / phase / "docs"
            self.assertEqual(set(p.name for p in docs.iterdir()), set(st.GUIDES))

    def test_only_absent_presence_example_is_optional(self):
        example = self.labs / "patterns/examples/presence-status"
        (example / "main.test.tsx").unlink()
        with self.assertRaises(FileNotFoundError):
            st.stage_workspace(self.root / "partial", self.item, self.labs)
        shutil.rmtree(example)
        guest = self.labs / "patterns/examples/guest-counter"
        (guest / "guest.ts").unlink()
        with self.assertRaises(FileNotFoundError):
            st.stage_workspace(self.root / "partial-guest", self.item, self.labs)
        shutil.rmtree(guest)
        guest_list = self.labs / "patterns/examples/guest-list"
        (guest_list / "guest.ts").unlink()
        with self.assertRaises(FileNotFoundError):
            st.stage_workspace(self.root / "partial-guest-list", self.item, self.labs)
        shutil.rmtree(guest_list)
        st.stage_workspace(self.builder, self.item, self.labs)
        self.assertEqual(len(list(st.files(self.builder))), 13)

    def test_check_temp_dirs_ignored_by_leak_scan(self):
        st.stage_workspace(self.builder, self.item, self.labs)
        temp = self.builder / ".check.abc123"
        temp.mkdir()
        (temp / "root.lock").write_text('{"notes": "internal compiler temp"}')
        st.assert_no_evaluation_leak(self.builder, self.item)

    def test_private_keys_and_copied_values_rejected(self):
        st.stage_workspace(self.builder, self.item, self.labs)
        for field in st.PRIVATE:
            with self.subTest(key=field), self.assertRaises(AssertionError):
                (self.builder / "other.json").write_text(json.dumps([{"x": {field: None}}]))
                st.assert_no_evaluation_leak(self.builder, self.item)
        (self.builder / "other.json").unlink()
        for content in ("// SECRET_GOAL_ASSERTION", "mustNotSee: []", "HIDDEN_NOTES_FOR_JUDGE"):
            (self.builder / "extra.ts").write_text(content)
            with self.assertRaises(AssertionError):
                st.assert_no_evaluation_leak(self.builder, self.item)
        self.item["spec"]["idea"]["changes"] = []
        self.item["spec"]["unknown"] = "secret"
        self.item["spec"]["idea"]["unknown"] = "secret"
        self.item["evaluation"]["agent"] = "SECRET_AGENT_GUIDANCE"
        nested = self.root / "nested"
        st.stage_workspace(nested, self.item, self.labs)
        self.assertNotIn("secret", st.read(nested / "spec.json"))
        self.assertNotIn("changes", st.load(nested / "spec.json")["idea"])
        (nested / "source.ts").write_text("// SECRET_AGENT_GUIDANCE")
        with self.assertRaises(AssertionError):
            st.assert_no_evaluation_leak(nested, self.item)

    def test_links_and_previous_evaluation_excluded(self):
        src = self.root / "source"
        src.mkdir()
        for name in ("main.tsx", "main.test.tsx", "eval.test.tsx", "root.lock", "evaluation.json", "feedback.md"):
            (src / name).touch()
        self.assertNotIn(Path("feedback.md"), list(st.files(src, pattern=True)))
        st.copy_pattern(src, self.builder)
        self.assertEqual(sorted(p.name for p in self.builder.iterdir()), ["main.test.tsx", "main.tsx"])
        (src / "ev.ts").symlink_to(self.path)
        with self.assertRaises(ValueError):
            st.copy_pattern(src, self.builder)

    def test_repair_scan_distinguishes_source_fields_from_private_content(self):
        st.stage_workspace(self.builder, self.item, self.labs)
        source = self.builder / "main.tsx"
        source.write_text('type State = { changes: Default<Row[], []> }; const view = { notes: s.notes };')
        test = self.builder / "main.test.tsx"
        test.write_text('const expected = { notes: ["Rehearse"] };')
        (self.builder / "feedback.md").write_text(runner.repair_feedback(
            dict(passed=True), dict(passed=True), dict(passed=False, tests=[
                dict(name="saved copy stays fixed while draft changes", passed=False, failure=dict(step="sees"))])))
        st.assert_no_evaluation_leak(self.builder, self.item)
        feedback = self.builder / "feedback.md"
        feedback.write_text(source.read_text())
        st.assert_no_evaluation_leak(self.builder, self.item)
        feedback.write_text('{"notes": ["private"]}')
        with self.assertRaisesRegex(AssertionError, "Held-out key in feedback.md"):
            st.assert_no_evaluation_leak(self.builder, self.item)

    def test_typescript_allows_ordinary_keys_but_rejects_holdouts(self):
        st.stage_workspace(self.builder, self.item, self.labs)
        prose = self.item["evaluation"]["goals"][0]["succeedsWhen"]
        for filename in ("main.test.tsx", "helper.ts"):
            source = self.builder / filename
            source.write_text('const row = { notes: "hello", what: "x", surface: "wood" };\n'
                              'const data = { changes: [{ text: "edit" }], "notes": ["private"] };')
            st.assert_no_evaluation_leak(self.builder, self.item)
            for content in ('const x = { mustNotSee: [] };', '{"evaluation": {}}',
                            "const x = { succeedsWhen: true };", f"// {prose}",
                            'const x = { notes: ["HIDDEN_NOTES_FOR_JUDGE"] };'):
                source.write_text(content)
                with self.subTest(filename=filename, content=content), self.assertRaises(AssertionError):
                    st.assert_no_evaluation_leak(self.builder, self.item)
            source.unlink()

    def test_runner_requirements_are_private_and_validated(self):
        changes = [{"from": "Ada", "text": "Add a field.", "expect": "source"}]
        ev = self.item["evaluation"]
        ev.update(liveUpgrade="Check an existing counter after saving.", changes=changes)
        st.stage_workspace(self.builder, self.item, self.labs)
        copied = self.builder / "copied.ts"
        copied.write_text("const secret = {inspectModelRequests: true};")
        with self.assertRaises(AssertionError):
            st.assert_no_evaluation_leak(self.builder, self.item)
        copied.write_text(ev["liveUpgrade"])
        with self.assertRaises(AssertionError):
            st.assert_no_evaluation_leak(self.builder, self.item)
        for invalid in (dict(liveUpgrade=""), dict(liveUpgrade=True), dict(changes=[]),
                        dict(inspectModelRequests="true")):
            self.path.write_text(json.dumps(dict(self.item, evaluation=dict(ev, **invalid))))
            with self.assertRaises(ValueError):
                st.load_curriculum(self.path)

    def test_evolution_rechecks_holdouts_after_copy(self):
        args = runner.options(["--labs", str(self.labs)])
        change = {"from": "Ada", "text": "Count again", "expect": "state"}
        self.item["evaluation"]["changes"] = [change]
        work = self.root / "work"
        pattern = self.root / "pattern"
        pattern.mkdir()
        (pattern / "main.tsx").write_text("// SECRET_GOAL_ASSERTION")
        (pattern / "root.lock").write_text("{}")
        attempt = runner.Attempt(args, {}, self.item, 1, work, self.root)
        step = attempt.report["evolution"][0]
        with patch.object(runner, "agent") as invoke:
            attempt.evolve(pattern, step, change)
            invoke.assert_not_called()
        self.assertIn("Held-out content", step["error"])
        self.assertEqual(step["failures"], ["infra"])

    def test_dry_run_never_spawns(self):
        with patch.object(gates.runner_process, "run", side_effect=AssertionError), \
                patch.object(runner, "ThreadPoolExecutor", side_effect=AssertionError), \
                contextlib.redirect_stdout(io.StringIO()) as log:
            result = runner.main(["--dry-run", "--jobs", "4", "--labs", str(self.labs), "--curriculum", str(self.path),
                                  "--repeats", "2", "--out", str(self.root / "out"), "--keep-workspaces"])
        self.assertEqual(result, 0)
        for phrase in ("deno check", "--init-lock root.lock", "test --json --seed 42", "codex exec", "eval.test.tsx"):
            self.assertIn(phrase, log.getvalue())
        self.assertNotIn("SECRET_GOAL_ASSERTION", log.getvalue())
        self.assertTrue((self.root / "out/small/2/work/builder/spec.json").exists())

    def test_jobs_requires_positive_integer(self):
        self.assertEqual(runner.options([]).jobs, 1)
        for arg in ("0", "-1", "1.2"):
            with self.subTest(arg=arg), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                runner.options(["--jobs", arg])

    def test_jobs_isolate_attempts_and_preserve_summary_order(self):
        other = self.path.with_name("z.json")
        st.write(other, dict(self.item, id="another"))
        out = self.root / "out"
        first_three = threading.Barrier(3)
        fourth_started = threading.Event()

        def simulate(attempt):
            name, repeat = attempt.item["id"], attempt.report["repeat"]
            if (name, repeat) == ("small", 2):
                fourth_started.set()
            else:
                first_three.wait()
                # Force a later report to finish before the first one.
                if (name, repeat) == ("another", 1):
                    fourth_started.wait()
            self.assertEqual(attempt.args.probe, {"another": other, "small": self.path}[name])
            self.assertEqual(attempt.args.result_dir, out)
            self.assertEqual(attempt.work.parts[-2:], (name, str(repeat)))
            self.assertFalse(attempt.work.is_relative_to(out))
            attempt.work.mkdir(parents=True)
            attempt.report["guests"].append(dict(phase="compiler", **gates.guest_info(attempt.work, "native", False)))

        with patch.object(gates, "binaries", return_value={}), patch.object(runner.Attempt, "run", simulate), \
                contextlib.redirect_stdout(io.StringIO()):
            code = runner.main(["--curriculum", str(self.path.parent), "--out", str(out),
                                "--jobs", "3", "--repeats", "2", "--examples", "minimal"])
        summary = st.load(out / "summary.json")
        self.assertEqual(code, 0, summary)
        self.assertEqual(summary["examples"], "minimal")
        self.assertIn("Examples — `minimal`", st.read(out / "summary.md"))
        for guest in summary["guests"]:
            report_path = out / guest["id"] / str(guest["repeat"]) / "report.json"
            self.assertEqual(st.load(report_path)["examples"], "minimal")
        self.assertEqual([(g["id"], g["repeat"]) for g in summary["guests"]],
                         [("another", 1), ("another", 2), ("small", 1), ("small", 2)])

    def test_custom_prompt_and_evaluator_options(self):
        self.assertEqual(runner.options([]).max_builder_iters, 1)
        for arg in ("0", "-1", "1.2"):
            with self.subTest(arg=arg), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                runner.options(["--max-builder-iters", arg])
        custom = self.root / "eval_prompt.md"  # Basename must not choose the agent role.
        custom.write_text("Custom builder instructions")
        args = runner.options(["--prompt", str(custom), "--max-builder-iters", "3",
                               "--model", "build", "--reasoning", "low",
                               "--eval-model", "judge", "--eval-reasoning", "high"])
        self.assertEqual(args.max_builder_iters, 3)
        tools = dict(CF_BIN="cf", COMPILER_BIN="compiler")
        with patch.object(runner, "probe_access", return_value=dict(passed=True)), \
                patch.object(gates, "execute", return_value=dict(passed=True)) as execute:
            for prompt, model, effort in [(args.prompt, "build", "low"), ("repair_prompt.md", "build", "low"),
                                          ("eval_prompt.md", "judge", "high")]:
                runner.agent(args, tools, self.root, prompt)
                command = execute.call_args.args[0]
                self.assertEqual(command[command.index("--model") + 1], model)
                self.assertIn(f'model_reasoning_effort="{effort}"', command)
                self.assertEqual(execute.call_args.kwargs["prompt"], st.read(st.HERE / prompt))

    def test_repair_rescans_builder_before_invocation(self):
        args = runner.options(["--labs", str(self.labs), "--max-builder-iters", "2"])
        attempt = runner.Attempt(args, {}, self.item, 1, self.root, self.root / "result")
        st.stage_workspace(self.builder, self.item, self.labs)
        for name in runner.BUILDER_GATES:
            attempt.report["phases"][name] = dict(passed=False)
        attempt.report["phases"]["typecheck"]["stderr"] = "SECRET_GOAL_ASSERTION"
        with self.assertRaisesRegex(AssertionError, "Held-out content in feedback.md"):
            attempt.prepare_repair(self.builder, 1)

    def test_reject_output_under_labs_or_symlink(self):
        (self.root / "alias").symlink_to(self.labs)
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            runner.options(["--labs", str(self.labs), "--out", str(self.root / "alias/out")])
        self.assertFalse((self.labs / "out").exists())


class GateTests(Temporary):
    def test_agent_reports_the_first_login_failure_as_infrastructure(self):
        args = runner.options([])
        tools = dict(CF_BIN="cf", COMPILER_BIN="compiler")
        login = dict(passed=False, exit_code=1, stderr="Error: Not logged in")
        with patch.object(runner, "probe_access", return_value=dict(passed=True)), \
                patch.object(gates, "execute", return_value=login) as execute:
            result = runner.agent(args, tools, self.root, "prompt.md")
        execute.assert_called_once()
        self.assertEqual(result["stderr"], "Error: Not logged in")
        self.assertFalse(result["passed"])
        self.assertTrue(result["infra"])

    def test_repair_feedback_is_local_diagnostics_only(self):
        result = dict(passed=False, command=["private/path"], notes="HIDDEN_NOTES_FOR_JUDGE",
                      evaluation=self.item["evaluation"], guest=True)
        text = runner.repair_feedback(
            dict(result, error="Disallowed import", stderr="TS1234", stdout="type detail"),
            dict(result, diagnostics=[dict(rule="PLAN-61", message="append a row literal")]),
            dict(result, diagnostics=[dict(rule="TEST-1")], stderr="raw test output",
                 tests=[dict(name="unrelated", passed=True),
                        dict(name="counter", passed=False, failure=dict(step="sees", detail="wrong count"))]))
        for key in ("Disallowed import", "TS1234", "type detail", "PLAN-61", "TEST-1", "counter", "sees", "wrong count"):
            self.assertIn(key, text)
        for key in ("private/path", "HIDDEN", "evaluation", "SECRET", "guest", "raw test output", "unrelated"):
            self.assertNotIn(key, text)

    def test_multiline_compiler_diagnostics(self):
        errors = gates.parse_diagnostics("commonfabric-compiler: a:b.tsx:8:3 [LANG-1] invalid\n"
                                         "  more here\nx.ts:1:22 [FLOW-42] denied")
        self.assertEqual(errors[0], dict(file="a:b.tsx", line=8, column=3, rule="LANG-1",
                                         message="invalid\n  more here"))
        self.assertEqual(errors[1]["rule"], "FLOW-42")
        self.assertEqual(gates.parse_diagnostics("main.tsx:1:1 [Unresolved type] bad name")[0]["rule"],
                         "Unresolved type")
        self.assertEqual(gates.parse_diagnostics("other format"), [])
        self.assertEqual(gates.parse_diagnostics(""), [])
        unexpected = []
        notice = "notice: main.tsx:4:5 [CLIENT-50] The server confirms this event\n  before the view updates."
        self.assertEqual(gates.parse_diagnostics(notice, unexpected=unexpected), [])
        self.assertEqual(unexpected, [])
        self.assertEqual(gates.parse_diagnostics("a.ts:1:2 [LANG-1] invalid\n" + notice),
                         [dict(file="a.ts", line=1, column=2, rule="LANG-1", message="invalid")])

    def test_pass_failure_and_compile_reports(self):
        row = dict(name="goal_0_x", passed=True)
        self.assertTrue(gates.parse_cf_report(report("Passed", [row]), 0)["passed"])
        failure = dict(file="a.tsx", line=3, column=5, step="sees", detail="mismatch")
        got = gates.parse_cf_report(report("TestFailed", [dict(row, passed=False, failure=failure)]), 1)
        self.assertFalse(got["infra"])
        self.assertEqual(got["tests"][0]["failure"], failure)
        diag = dict(file="eval.test.tsx", rule="LIFE-78")
        got = gates.parse_cf_report(report("CompileFailed", [], [diag]), 2)
        self.assertFalse(got["infra"])
        self.assertEqual(got["diagnostics"], [diag])
        self.assertEqual(runner.eval_failures(got, {}, None), ["eval_compile_error"])

    def test_stuck_command_is_an_infrastructure_error(self):
        command = [sys.executable, "-c", "import signal; signal.pause()"]
        with patch.object(gates.runner_process, "RUNNER_SECONDS", 0):
            result = gates.execute(command, self.root)
        self.assertTrue(result["infra"])
        self.assertFalse(result["passed"])
        self.assertIsNone(result["exit_code"])
        self.assertIn("Evaluation runner stopped", result["error"])

    def test_infra_missing_crash_and_malformed(self):
        for code in (-9, 0, 1, 2, 101):
            self.assertTrue(gates.parse_cf_report("crash", code)["infra"])
        with patch.object(gates.runner_process, "run", side_effect=FileNotFoundError("cf")):
            got = gates.run_cf_test(self.root, "cf", target="main.test.tsx")
            self.assertTrue(got["infra"])
            self.assertEqual(runner.eval_failures(got, {}, None), ["infra"])
        self.assertTrue(gates.parse_cf_report(report("Passed", []), 0)["infra"])

    def test_cargo_targets_outside_checkout_and_wrapper_avoided(self):
        labs = self.root / "labs"
        wrapper = labs / "bin/cf"
        wrapper.parent.mkdir(parents=True)
        wrapper.write_text("#!/bin/sh\ncargo build --locked")
        target = self.root / "target"
        with patch.dict(os.environ, {}, clear=True), contextlib.redirect_stdout(io.StringIO()) as log:
            tools = gates.binaries(labs, target, dry=True)
        self.assertTrue(all(Path(v).is_relative_to(target) for v in tools.values()))
        self.assertIn("--target-dir " + str(target), log.getvalue())
        self.assertEqual(log.getvalue().count("cargo build --locked"), 2)

    def test_guest_in_import_with_type_parameter_and_fallback(self):
        (self.root / "main.tsx").write_text('import "./helpers.ts"; // guest()')
        helper = self.root / "helpers.ts"
        helper.write_text('const text = "guest(";')
        self.assertFalse(gates.detect_guest_usage(self.root))
        helper.write_text('import {guest as makeGuest} from "@commonfabric/pattern-language"; '
                          'const Pad = makeGuest<PadContract>({});')
        main = self.root / "main.tsx"
        main.write_text('// import "./helpers.ts";\nconst s = \'import "./helpers.ts"\'; obj.guest();')
        self.assertFalse(gates.detect_guest_usage(self.root))
        main.write_text('import "./helpers";')
        st.write(self.root / "guest_fallback.json", dict(usedGuest=True, reason="waves", languageGap=True))
        got = gates.guest_info(self.root, "native")
        self.assertEqual(got["actual"], "native-with-guest")
        self.assertTrue(got["mismatch"])
        self.assertTrue(got["guest_fallback"]["languageGap"])

    def test_guest_detection_follows_runtime_imports_without_dropping_browser_checks(self):
        main = self.root / "main.tsx"
        main.write_text('import "./stage.ts";')
        stage = self.root / "stage.ts"
        (self.root / "pad.ts").write_text(
            'import {guest} from "@commonfabric/pattern-language"; export const Pad = guest({});')
        stage.write_text('const load = () => import("./pad.ts");')
        inspection = gates.inspect_source(self.root)
        self.assertEqual(inspection["errors"], [])
        self.assertTrue(inspection["guest"])
        self.assertEqual(inspection["browser"], ["pad.ts"])
        for source in ('import type {Pad} from "./pad.ts";', 'export {type Pad} from "./pad.ts";',
                       'type Pad = typeof import("./pad.ts");', '/// <reference path="./pad.ts"/>'):
            with self.subTest(source=source):
                stage.write_text(source)
                self.assertFalse(gates.detect_guest_usage(self.root))

    def test_secrecy_and_goal_buckets_and_missing_pairs(self):
        evidence = dict(goals=[{}], mustNotSee=[{}])
        tests = [dict(name=name, passed=False, failure=dict(step="sees")) for name in ("goal_0_x", "secrecy_0_a", "secrecy_0_b")]
        got = gates.parse_cf_report(report("TestFailed", tests), 1)
        self.assertEqual(runner.eval_failures(got, evidence, NOTES), ["goal_fail", "secrecy_fail"])
        passed = [dict(name=t["name"], passed=True) for t in tests]
        got = gates.parse_cf_report(report("Passed", passed[:-1]), 0)
        self.assertEqual(runner.eval_failures(got, evidence, NOTES), ["eval_compile_error"])
        got = gates.parse_cf_report(report("Passed", passed), 0)
        self.assertEqual(runner.eval_failures(got, evidence, NOTES), [])
        self.assertEqual(runner.eval_failures(got, evidence, None), ["eval_compile_error"])

    def test_summary_counts_per_attempt_and_per_diagnostic(self):
        one = dict(id="a", repeat=1, tier=1, passed=False, failures=["compiler", "compiler"],
                   phases={"compiler": dict(seconds=1, diagnostics=[{"rule": "LANG-3"}] * 2)},
                   guests=[dict(actual="native-with-guest")])
        two = dict(one, repeat=2, passed=True, failures=[], phases={}, guests=[])
        summary = runner.summarize([one, two, dict(two, tier=2, id="b")])
        self.assertEqual(summary["tiers"]["1"]["rate"], .5)
        self.assertEqual(summary["specs"]["b"]["rate"], 1)
        self.assertEqual(summary["failures"]["compiler"], 1)
        self.assertEqual(summary["rules"], {"LANG-3": 2})
        self.assertEqual(summary["guests"][0]["id"], "a")

    def test_evolution_integrity_and_classification(self):
        before = {"main.tsx": b"a", "root.lock": b"x", "helper.ts": b"b"}
        for action in ("state", "nothing", "source"):
            decision = dict(action=action, summary="Ada increments once")
            change = dict(expect=action)
            after = dict(before)
            if action == "source":
                after["main.tsx"] = b"changed"
            self.assertEqual(runner.verify_change(change, decision, before, after),
                             "lock" if action == "source" else "check-lock")
            with self.assertRaises(ValueError):
                runner.verify_change(change, dict(decision, action="invalid"), before, after)
            with self.assertRaises(ValueError):
                runner.verify_change(change, decision, before, {**after, "root.lock": b"y"})
            if action != "source":
                with self.assertRaises(ValueError):
                    runner.verify_change(change, decision, before, {**after, "helper.ts": b"other"})
        self.assertFalse(runner.stable_ids(dict(lineage="a", fields={"1": {"active": {"v": 3}}}),
                                           dict(lineage="a", fields={"1": {"active": {"v": 4}}})))


    def test_reject_imports_before_deno(self):
        source = self.root / "main.tsx"
        source.write_text('/* import "http://fake"; */ const x = "import(whatever)";')
        (self.root / "guest.ts").write_text('import { connect } from "@commonfabric/pattern-language/guest"; void connect;')
        self.assertFalse(gates.inspect_source(self.root)["errors"])
        (self.root / "guest.ts").unlink()
        nested = self.root / "sub"
        nested.mkdir()
        for bad in ('import "node:path"', 'import "https://example.com/x.ts"', 'import "hash-wasm"',
                    'export * from "jsr:@std/fs"', 'import("npm:pkg")', 'import(variable)',
                    'import "../../outside.ts"', 'import "../%2e%2e/outside.ts"',
                    'type T = import("node:path").ParsedPath', '/// <reference types="npm:x"/>',
                    'const x = `text ${import("http://example.com")}`'):
            with self.subTest(source=bad), patch.object(gates, "execute", wraps=gates.execute) as run:
                (nested / "unused.ts").write_text(bad)
                result = gates.run_typecheck(self.root)
                self.assertIn("Disallowed import", result["error"])
                self.assertFalse(result["infra"])
                self.assertEqual([call.args[0][0] for call in run.call_args_list], ["node"])

    def test_only_browser_modules_reach_deno(self):
        (self.root / "main.tsx").write_text('import "./helper.ts";')
        (self.root / "helper.ts").write_text('const weight: number = "wrong";')
        (self.root / "main.test.tsx").write_text('import "./fixture.ts";')
        (self.root / "fixture.ts").write_text('const qty: number = "wrong";')
        with patch.object(gates, "execute", wraps=gates.execute) as run:
            check = gates.run_typecheck(self.root)
            self.assertTrue(check["passed"], check)
            self.assertEqual([call.args[0][0] for call in run.call_args_list], ["node"])
        browser = self.root / "display.mts"
        browser.write_text('import "./main.tsx";')
        self.assertIn("imports native module main.tsx", gates.run_typecheck(self.root)["error"])
        browser.write_text("export const count = 0;")
        self.assertEqual(gates.inspect_source(self.root)["browser"], ["display.mts"])

    def test_only_a_declared_guest_script_shares_its_sibling_contract(self):
        (self.root / "main.tsx").write_text('import "./ui/panel.ts";')
        ui = self.root / "ui"
        ui.mkdir()
        panel = ui / "panel.ts"
        source = ('import {guest as make} from "@commonfabric/pattern-language"; '
                  'import type {Contract} from "./contract.ts"; '
                  'export const Pad = make<Contract>({document:"./index.html", script:"./pad.js"});')
        (ui / "contract.ts").write_text("export interface Contract {}")
        (ui / "pad.ts").write_text('import type {Contract} from "./contract.ts";')
        (ui / "pad.js").write_text("// bundle")
        (ui / "index.html").write_text("<main></main>")
        panel.write_text(source)
        inspection = gates.inspect_source(self.root)
        self.assertEqual(inspection["errors"], [])
        self.assertEqual(inspection["browser"], ["ui/contract.ts", "ui/pad.js", "ui/pad.ts"])

        (ui / "pad.bundle").write_text("// classic script")
        panel.write_text(source.replace("./pad.js", "./pad.bundle"))
        self.assertEqual(gates.inspect_source(self.root)["errors"], [])

        (self.root / "pad.js").write_text("// different directory")
        (ui / "missing.js.ts").write_text("// module lookup would find this")
        for declaration in (
            source.replace("make<", "other<"),
            source.replace('"./pad.js"', "filename"),
            source.replace('"./pad.js"', '"./pad.js", script:"../pad.js"'),
            source.replace('"./pad.js"', '"./pad.js", ...files'),
            source.replace("./pad.js", "./missing.js"),
            source.replace("./pad.js", "./pad.ts"),
            source.replace("./pad.js", "../pad.js"),
        ):
            with self.subTest(declaration=declaration):
                panel.write_text(declaration)
                error = gates.run_typecheck(self.root)["error"]
                self.assertIn("imports native module ui/contract.ts", error)
                self.assertIn("beside the declared guest script", error)

        panel.write_text(source)
        (self.root / "main.tsx").write_text('import type {Contract} from "./ui/contract.ts"; '
                                           'const load = () => import("./ui/panel.ts");')
        self.assertIn("imports native module ui/contract.ts", gates.run_typecheck(self.root)["error"])

    def test_reference_directives_do_not_remove_workspace_coverage(self):
        (self.root / "main.tsx").write_text('/// <reference path="./details.ts"/>\n')
        (self.root / "details.ts").write_text('const count: number = "wrong";')
        self.assertEqual(gates.inspect_source(self.root)["browser"], ["details.ts"])

    def test_builder_helpers_are_not_reclassified_during_evaluation(self):
        (self.root / "main.tsx").write_text("export default 1;")
        (self.root / "fixture.ts").write_text('import "./main.tsx";')
        inspection = gates.inspect_source(self.root, evaluate=True)
        self.assertEqual(inspection["errors"], [])
        self.assertEqual(inspection["browser"], [])

    def test_network_and_artifact_errors_are_infra(self):
        failure = dict(passed=False, infra=False, exit_code=1, stderr="dns error: failed to lookup address")
        inspection = dict(guest=False, errors=[], browser=["guest.ts"])
        with patch.object(gates, "inspect_source", return_value=inspection), \
                patch.object(gates, "execute", return_value=failure) as execute:
            self.assertTrue(gates.run_typecheck(self.root)["infra"])
            self.assertEqual(execute.call_args.kwargs["env"]["DENO_NO_REMOTE"], "1")
        diagnostic = 'TS2322 [ERROR]: Type string is not assignable to number.\nconst x: number = "failed to fetch";'
        with patch.object(gates, "inspect_source", return_value=inspection), \
                patch.object(gates, "execute", return_value=dict(failure, infra=False, stderr=diagnostic)):
            self.assertFalse(gates.run_typecheck(self.root)["infra"])
        for msg in ["cannot publish manifest", "commonfabric-compiler: could not read root.lock"]:
            with patch.object(gates, "execute", return_value=dict(failure, infra=False, stderr=msg)):
                self.assertTrue(gates.run_compile(self.root, COMPILER)["infra"])

    def test_evaluator_structure(self):
        (self.root / "main.tsx").touch()
        helper = 'import {test} from "@commonfabric/pattern-language/test";\n'
        pattern = 'import Real from "./main.tsx";\n'
        def inspect(steps, head=pattern, app="Real", name="goal_0_count", evidence=None):
            body = (f'export const {name} = test("{name}", (t) => {{ const a=t.owner("Ada"); '
                    f'const c={app}({{}}); return [{steps}]; }});')
            (self.root / "eval.test.tsx").write_text(helper + head + body)
            return runner.validate_tests(gates.inspect_source(self.root, evaluate=True), evidence or {})

        observe = "a.sees(c.value, 1)"
        self.assertFalse(inspect(observe))
        self.assertTrue(inspect(observe, "// " + pattern))
        self.assertTrue(inspect(observe, app="Other"))
        self.assertTrue(inspect(observe, 'import "./main.tsx";\n'))
        for name in ("goal_0_count", "secrecy_0_a", "change_1_count", "keeps_1_0_count", "rehearsal_count"):
            self.assertTrue(inspect("", name=name))
        self.assertTrue(inspect(observe, app="Other", name="extra_count"))
        self.assertTrue(inspect('a.sends(c.increment, {}) /* a.sees(c.value, 1) */'))
        self.assertTrue(inspect('a.fills(field("a.sees("), "x")'))
        state = dict(evolution=[{"action": "state", "from": "Ada"}])
        self.assertTrue(inspect(observe, name="change_1_effect", evidence=state))
        self.assertFalse(inspect("a.sends(c.increment, {}), " + observe, name="change_1_effect", evidence=state))
        state["evolution"][0]["from"] = "Ben"
        self.assertTrue(inspect("a.sends(c.increment, {}), " + observe, name="change_1_effect", evidence=state))
        pair = dict(errors=[], tests=[dict(name=f"secrecy_0_{v}", body="same") for v in "ab"])
        self.assertTrue(runner.validate_tests(pair, dict(mustNotSee=[{}])))
        pair["tests"][1]["body"] = "different"
        self.assertFalse(runner.validate_tests(pair, dict(mustNotSee=[{}])))
        with self.assertRaises(runner.IncompatibleChange):
            runner.verify_change(dict(expect="state"), dict(action="state", summary="ok"), {}, {})

    def test_eval_setup_host_and_malformed_report(self):
        evidence = dict(goals=[{}])
        row = dict(name="goal_0_count", passed=True)
        self.assertTrue(gates.parse_cf_report(report("TestFailed", [row]), 1)["infra"])
        self.assertTrue(gates.parse_cf_report(report("CompileFailed", [row]), 2)["infra"])
        failed = dict(row, passed=False, failure=dict(step="setup", detail="cannot apply"))
        result = gates.parse_cf_report(report("TestFailed", [failed]), 1)
        self.assertEqual(runner.eval_failures(result, evidence, NOTES), ["eval_setup_error"])
        result = gates.parse_cf_report(report("Passed", [row]), 0)
        for gap in ["audio and waveform require a browser", dict(kind="host", index=0, reason="tap")]:
            notes = dict(NOTES, unexpressible=[gap])
            self.assertEqual(runner.eval_failures(result, evidence, notes), ["unverified_host_behavior"])
        invalid = dict(NOTES, unexpressible=["unknown gap"])
        self.assertEqual(runner.eval_failures(result, evidence, invalid), ["eval_compile_error"])
        result["tests"] = [dict(row, name=f"secrecy_0_{x}") for x in ("a", "variant2")]
        self.assertEqual(runner.eval_failures(result, dict(mustNotSee=[{}]), NOTES), ["eval_compile_error"])

    def test_evaluator_helpers_preserve_coverage_and_failure_buckets(self):
        initial = dict(goals=[{}, {}])
        evolution = dict(initial, evolution=[{}] * 4, keeps=["history"])
        goals = [dict(name=f"goal_{i}_check", passed=True) for i in range(2)]
        required = goals + [dict(name="change_4_event", passed=True), dict(name="keeps_4_0_history", passed=True)]
        helper = dict(name="rehearsal_edit_checked_out_level", passed=True)

        def failures(rows, evidence=evolution):
            passed = all(row["passed"] for row in rows)
            result = gates.parse_cf_report(report("Passed" if passed else "TestFailed", rows), 0 if passed else 1)
            return runner.eval_failures(result, evidence, NOTES)

        self.assertEqual(failures(required + [helper]), [])
        self.assertEqual(failures(goals + [dict(helper, name="extra_count")], initial), [])
        failed = dict(helper, passed=False, failure=dict(step="sees"))
        self.assertEqual(failures(required + [failed]), ["evolution_fail"])
        self.assertEqual(failures(goals + [failed], initial), ["goal_fail"])
        self.assertEqual(failures(required + [dict(failed, failure=dict(step="setup"))]), ["eval_setup_error"])
        self.assertEqual(failures(required[:-1] + [helper]), ["eval_compile_error"])
        for name in (helper["name"], "goal_99_bad", "secrecy_99_a", "change_99_bad", "keeps_99_0_bad",
                     "keeps_4_1_bad", "goal_0_", "secrecy_invalid"):
            with self.subTest(name=name):
                self.assertEqual(failures(required + [helper, dict(helper, name=name)]), ["eval_compile_error"])

    def test_native_gaps_require_valid_notes_and_test_structure(self):
        evidence = dict(goals=[{}])
        row = dict(name="goal_0_count", passed=True)
        native = dict(kind="native", index=0, reason="Cannot observe DOM order")
        notes = dict(NOTES, unexpressible=[native])
        result = gates.parse_cf_report(report("Passed", [row]), 0)
        self.assertEqual(runner.eval_failures(result, evidence, notes), ["unverified_native_assertion"])
        mixed = dict(NOTES, unexpressible=[native, dict(kind="host", index=0, reason="audio")])
        self.assertEqual(runner.eval_failures(result, evidence, mixed),
                         ["unverified_host_behavior", "unverified_native_assertion"])
        failed = dict(row, passed=False, failure=dict(step="sees"))
        self.assertEqual(runner.eval_failures(dict(result, tests=[failed]), evidence, notes),
                         ["goal_fail", "unverified_native_assertion"])
        for malformed in (None, {}, dict(notes, nativeFellBackToGuest=1), dict(notes, unexpressible=[None]),
                          dict(notes, unexpressible=[dict(native, index=-1)]),
                          dict(notes, unexpressible=[dict(native, reason=" ")]),
                          dict(notes, unexpressible=[dict(native, kind="unknown")])):
            self.assertEqual(runner.eval_failures(result, evidence, malformed), ["eval_compile_error"])
        for tests in ([], [row, row], [dict(row, name="rehearsal_shelf_code_during_loan")]):
            self.assertEqual(runner.eval_failures(dict(result, tests=tests), evidence, notes), ["eval_compile_error"])
        self.assertEqual(runner.eval_failures(dict(result, kind="CompileFailed"), evidence, notes),
                         ["eval_compile_error"])

    def test_upgrade_requires_the_expected_plan_and_a_checked_reply(self):
        reply = dict(status="checked", check=True, plan_hash="candidate", diagnostics=[])
        for code, response in [(0, None), (0, []),
                               (4, {**reply, "status": "rejected", "class": "incompatible"}),
                               (0, dict(reply, plan_hash="other")),
                               (0, dict(reply, check=False)),
                               (26, dict(reply, status="refused")),
                               (4, {**reply, "status": "rejected", "class": "invalid"})]:
            with self.subTest(code=code, response=response), self.assertRaises(RuntimeError):
                upgrade_check.verdict(code, response, "candidate")

    def test_upgrade_validates_diagnostics_before_scoring(self):
        ok = {"check": True, "plan_hash": "b", "status": "checked", "class": None, "diagnostics": []}
        error = dict(file="main.tsx", line=1, column=1, rule="migration-required",
                     code="migration-required", severity="Error", message="A migration is required")
        refused = {**ok, "status": "rejected", "class": "incompatible", "diagnostics": [error]}
        self.assertTrue(upgrade_check.verdict(0, ok, "b")["passed"])
        notice = dict(error, rule="CLIENT-50", code="CLIENT-50", severity="Notice")
        self.assertTrue(upgrade_check.verdict(0, dict(ok, diagnostics=[notice]), "b")["passed"])
        self.assertFalse(upgrade_check.verdict(4, refused, "b")["infra"])
        for code, reply, diagnostics in [(0, ok, None), (0, ok, [error]), (0, ok, [notice, None]),
                                         (4, refused, [error, None]), (4, refused, [{"rule": "upgrade"}]),
                                         (4, refused, [dict(error, column=False)]),
                                         (4, refused, [dict(error, code="other")])]:
            with self.subTest(diagnostics=diagnostics), self.assertRaises(RuntimeError):
                upgrade_check.verdict(code, dict(reply, diagnostics=diagnostics), "b")

    def test_upgrade_setup_failure_is_infrastructure(self):
        with patch.object(upgrade_check, "preview", side_effect=TimeoutError("server stalled")):
            result = upgrade_check.check(CF, self.root, self.root, "a", "b")
        self.assertEqual(result["error"], "server stalled")
        self.assertTrue(result["infra"])
        self.assertFalse(result["passed"])

    def test_step_verdict_is_local(self):
        attempt = runner.Attempt(runner.options([]), {}, self.item, 1, self.root, self.root)
        attempt.report["failures"].append("goal_fail")
        step = {}
        with patch.object(attempt, "apply_change", return_value=self.root):
            attempt.evolve(self.root, step, {})
        self.assertTrue(step["passed"])
        self.assertEqual(step["failures"], [])

    def test_probe_real_sandbox_and_env(self):
        tools = dict(CF_BIN=str(CF), COMPILER_BIN=str(COMPILER))
        root = self.root / "builder"
        st.stage_workspace(root, self.item)
        feedback = root / "feedback.md"
        feedback.write_text("diagnostics")
        feedback.chmod(0o444)
        args = runner.options([])
        args.result_dir = self.root / "results"
        args.result_dir.mkdir()
        args.probe = self.path
        with patch.dict(os.environ, {"HOLDOUT": "secret"}):
            env = runner.codex_env(root, tools)
        self.assertNotIn("HOLDOUT", env)
        allowed = env.copy()
        self.assertEqual(allowed.pop("DENO_NO_UPDATE_CHECK"), "1")
        self.assertEqual(allowed.pop("DENO_NO_REMOTE"), "1")
        cache = runner.deno_cache_dir()
        if cache.is_dir():
            self.assertEqual(allowed.pop("DENO_DIR"), str(cache))
        self.assertLessEqual(allowed.keys(), set(runner.CODEX_ENV))
        profile = runner.permissions(root, tools, "workspace-write")
        self.assertIn(f'"{feedback}"="read"', profile[-1])
        probe = runner.probe_access(args, root, profile, "workspace-write", env)
        self.assertTrue(probe["passed"], probe)
        self.assertIn(str(self.path), probe["command"])
        self.assertIn(str(args.result_dir), probe["command"])
        self.assertIn(str(self.root / "eval"), probe["command"])
        self.assertFalse(list(root.glob(".probe.*")))

    def test_mutating_lock_probe_is_rejected(self):
        attempt = runner.Attempt(runner.options([]), {"COMPILER_BIN": "compiler"}, self.item, 1,
                                 self.root, self.root)
        lock = self.root / "root.lock"
        lock.write_text("original")
        def mutate(*args, **kwargs):
            lock.write_text("changed")
            return dict(passed=True, infra=False)
        with patch.object(gates, "run_compile", mutate), self.assertRaises(runner.IncompatibleChange):
            attempt.check_lock(self.root, "probe", precheck=True)


class RealToolTests(Temporary):
    def run_builder(self, simulate, *options):
        out = self.root / "out"
        with patch.object(runner, "agent", simulate), contextlib.redirect_stdout(io.StringIO()):
            code = runner.main(["--curriculum", str(self.path), "--out", str(out),
                                "--keep-workspaces", "--max-builder-iters", "3", *options])
        folder = out / "small/1"
        data = st.load(folder / "report.json")
        self.assertEqual(code, int(not data["passed"]))
        return data, st.load(out / "summary.json"), folder

    def write_bad_append(self, root):
        source = st.read(COUNTER / "main.tsx").replace(
            "type Input = {", "type Input = { items: Default<{ n: number }[], []>,").replace(
            "s.value = s.value + 1;", "s.items.push({ n: 1 }, { n: 2 });")
        (root / "main.tsx").write_text(source)
        shutil.copyfile(COUNTER / "counter.test.tsx", root / "main.test.tsx")

    def test_repair_real_compiler_and_evaluate_only_final_sources(self):
        prompts = []
        baseline = st.HERE / "prompt_baseline.md"

        def simulate(args, tools, root, prompt):
            prompts.append(prompt)
            if prompt == baseline:
                self.write_bad_append(root)
                (root / "remove.ts").write_text('import "node:path";')
                (root / "root.lock").write_text("stale")
            elif prompt == "repair_prompt.md":
                feedback = root / "feedback.md"
                text = st.read(feedback)
                self.assertEqual(feedback.stat().st_mode & 0o777, 0o444)
                self.assertIn("PLAN-61", text)
                self.assertIn("Disallowed import", text)
                self.assertIn("builder_test", text)
                for token in ("SECRET_GOAL_ASSERTION", "HIDDEN_NOTES_FOR_JUDGE", "evaluation", "surface",
                              "guest_fallback", "private agent output"):
                    self.assertNotIn(token, text)
                st.assert_no_evaluation_leak(root, self.item)
                (root / "remove.ts").unlink()
                shutil.copyfile(COUNTER / "main.tsx", root / "main.tsx")
            else:
                self.assertEqual(prompt, "eval_prompt.md")
                self.assertFalse((root / "feedback.md").exists())
                self.assertEqual(st.read(root / "main.tsx"), st.read(COUNTER / "main.tsx"))
                (root / "eval.test.tsx").write_text(
                    'import {test} from "@commonfabric/pattern-language/test";\nimport C from "./main.tsx";\n'
                    'export const goal_0_count = test("goal_0_count", (t) => { const a=t.owner("Ada"); '
                    'const c=C({}); return [a.sends(c.increment, {}), a.sees(c.value, 1)]; });')
                st.write(root / "eval_notes.json", NOTES)
            return dict(passed=True, seconds=2, stdout="private agent output")

        data, summary, folder = self.run_builder(simulate, "--prompt", str(baseline))
        self.assertEqual(prompts, [baseline, "repair_prompt.md", "eval_prompt.md"], data)
        self.assertTrue(data["passed"], data)
        self.assertEqual(data["failures"], [])
        first, last = data["builder_iterations"]
        self.assertEqual(first["failed_gates"], list(runner.BUILDER_GATES))
        self.assertEqual(first["compiler_rules"], ["PLAN-61"])
        self.assertEqual(last, dict(iter=2, builder_seconds=2, typecheck_passed=True, compiler_passed=True,
                                    builder_test_passed=True, compiler_rules=[], failed_gates=[]))
        self.assertEqual(summary["prompt"], str(baseline))
        self.assertEqual(summary["max_builder_iters"], 3)
        self.assertEqual(summary["first_shot_gates_passed"], 0)
        self.assertEqual(summary["final_gates_passed"], 1)
        self.assertEqual(summary["repaired_runs"], 1)
        self.assertEqual(summary["avg_builder_iters"], 2)
        self.assertEqual(summary["diagnostic_recovery"], {"PLAN-61": dict(hit=1, recovered=1)})
        self.assertEqual(summary["failures"]["compiler"], 0)
        self.assertIn("unverified_native_assertion", st.read(self.root / "out/summary.md"))
        work = folder / "work"
        self.assertTrue((work / "pattern_iter_1/remove.ts").exists())
        self.assertFalse((work / "pattern_iter_1/root.lock").exists())
        saved = runner.snapshot(folder / "pattern")
        self.assertEqual(set(saved), {"main.tsx", "main.test.tsx", "root.lock"})
        self.assertEqual(saved, runner.snapshot(work / "pattern_iter_2"))
        self.assertEqual(saved, runner.snapshot(work / "pattern"))
        replay = gates.run_compile(folder / "pattern", COMPILER, "check-lock")
        self.assertEqual(replay["planHash"], data["phases"]["compiler"]["planHash"])

    def test_repair_exhaustion_replaces_feedback_and_deduplicates_rules(self):
        turns = []

        def simulate(args, tools, root, prompt):
            turns.append(prompt)
            self.assertLessEqual(len(turns), 3)
            if len(turns) == 1:
                self.write_bad_append(root)
                (root / "bad.ts").write_text('import "node:path";')
            else:
                feedback = root / "feedback.md"
                self.assertEqual(feedback.stat().st_mode & 0o777, 0o444)
                self.assertEqual("node:path" in st.read(feedback), len(turns) == 2)
                (root / "bad.ts").unlink(missing_ok=True)
            return dict(passed=True, seconds=1)

        data, summary, folder = self.run_builder(simulate)
        self.assertEqual(turns, ["prompt.md", "repair_prompt.md", "repair_prompt.md"], data)
        self.assertEqual(len(data["builder_iterations"]), 3)
        self.assertEqual(data["failures"], ["builder_test", "compiler"])
        self.assertFalse((folder / "pattern/root.lock").exists())
        self.assertEqual(summary["avg_builder_iters"], 3)
        self.assertEqual(summary["repaired_runs"], 0)
        self.assertEqual(summary["diagnostic_recovery"], {"PLAN-61": dict(hit=1, recovered=0)})

    def test_builder_infra_prevents_repair(self):
        def simulate(args, tools, root, prompt):
            return dict(passed=False, infra=True, seconds=1)

        data, summary, _ = self.run_builder(simulate)
        self.assertEqual(data["failures"], ["infra"])
        self.assertEqual(summary["avg_builder_iters"], 1)
        self.assertEqual(summary["final_gates_passed"], 0)

    def test_presence_example_passes_first_shot(self):
        def simulate(args, tools, root, prompt):
            self.assertEqual(prompt, "prompt.md")
            example = root / "docs/examples/examples/presence-status"
            for name in ("main.tsx", "main.test.tsx"):
                self.assertEqual((example / name).read_bytes(),
                                 (LABS / "patterns/examples/presence-status" / name).read_bytes())
                shutil.copyfile(example / name, root / name)
            return dict(passed=True, seconds=1)

        data, summary, folder = self.run_builder(simulate, "--skip-evaluator")
        self.assertTrue(data["passed"], data)
        self.assertEqual(summary["first_shot_gates_passed"], 1)
        self.assertEqual(summary["final_gates_passed"], 1)
        self.assertEqual(summary["repaired_runs"], 0)
        self.assertEqual(summary["avg_builder_iters"], 1)
        self.assertFalse((folder / "work/builder/feedback.md").exists())

    def test_frozen_guest_parity_with_labs_workspace(self):
        workspace = self.root / "workspace"
        workspace.mkdir()
        gates.mirror_workspace(LABS, workspace)
        (workspace / "reference.ts").write_text(
            'import {checkGroup} from "./tasks/typecheck.ts";\n'
            'const r = await checkGroup("patterns", Deno.args, false);\n'
            'console.error(r.output); Deno.exit(r.success ? 0 : 1);')
        root = self.root / "pattern"
        shutil.copytree(LABS / "patterns/examples/guest-counter", root)
        browser = [root / name for name in ("contract.ts", "guest.js", "guest.ts")]
        for extra in ("", 'const x: number = "wrong";', 'const x = <button style={false}>Click</button>;'):
            with self.subTest(extra=extra):
                (root / "extra.tsx").write_text(extra)
                reference = gates.execute(gates.offline(
                    ["deno", "run", "--cached-only", "--frozen=true", "--node-modules-dir=none",
                     "-A", "reference.ts", *browser, root / "extra.tsx"]), workspace,
                    env=dict(os.environ, DENO_NO_UPDATE_CHECK="1", DENO_NO_REMOTE="1"))
                result = gates.run_typecheck(root)
                self.assertEqual(reference["passed"], not extra, reference)
                self.assertEqual(result["passed"], reference["passed"], result)
                self.assertFalse(result["infra"])
                self.assertEqual([Path(arg).name for arg in result["command"] if arg.startswith(str(root))],
                                 ["contract.ts", "extra.tsx", "guest.js", "guest.ts"])
                if extra:
                    for r in [reference, result]:
                        self.assertIn("TS2322", r["stderr"])
                self.assertIn("--frozen=true", result["command"])
                self.assertIn("--cached-only", result["command"])
        self.assertEqual((LABS / "deno.lock").read_bytes(), (workspace / "deno.lock").read_bytes())

    def test_renamed_guest_bundle_keeps_its_contract_in_the_offline_check(self):
        root = self.root / "pattern"
        shutil.copytree(LABS / "patterns/examples/guest-counter", root)
        for ext in ("js", "ts"):
            (root / f"guest.{ext}").rename(root / f"pad.{ext}")
        main = root / "main.tsx"
        main.write_text(main.read_text().replace("./guest.js", "./pad.js"))
        result = gates.run_typecheck(root)
        self.assertTrue(result["passed"], result)
        self.assertEqual([Path(arg).name for arg in result["command"] if arg.startswith(str(root))],
                         ["contract.ts", "pad.js", "pad.ts"])
        (root / "pad.ts").write_text('import "./main.tsx";')
        self.assertIn("imports native module main.tsx", gates.run_typecheck(root)["error"])

    def test_nested_builder_tests(self):
        root = self.root / "counter"
        shutil.copytree(COUNTER, root)
        (root / "tests").mkdir()
        test = root / "counter.test.tsx"
        (root / "tests/nested.test.tsx").write_text(st.read(test).replace("./main.tsx", "../main.tsx"))
        test.unlink()
        result = gates.run_cf_test(root, CF)
        self.assertTrue(result["passed"], result)
        self.assertIn("--root", result["command"])

    def test_real_guest_assets_survive_staging(self):
        builder = self.root / "builder"
        st.stage_workspace(builder, self.item)
        (builder / "main.tsx").write_text("""
import { guest, handler, pattern, UI, type Default } from "@commonfabric/pattern-language";
import type { Contract } from "./contract.ts";
interface State { count:Default<number,0> }
const Board=guest<Contract>({document:"./index.html",script:"./guest.js",assets:"./assets",grants:["gamepad"]});
const increment=handler<{by:number},State>((e,s)=>{s.count=s.count+e.by;});
export default pattern<State,{}>((s)=>({[UI]:<Board count={s.count} onIncrement={increment(s)} self title="Board"/>}));
""")
        (builder / "contract.ts").write_text(
            "export interface Contract { inputs:{count:number};verbs:{increment:{by:number}};self:{} }")
        (builder / "index.html").write_text("<main></main>")
        (builder / "guest.js").write_text("// pad")
        (builder / "assets").mkdir()
        for ext in "png jpg jpeg webp gif svg wasm wav mp3 ogg woff woff2 ttf otf txt glsl mp4 bin".split():
            (builder / f"assets/pad.{ext}").write_bytes(b"\x89PNG\r\n\x1a\n")
        st.write(builder / "assets/metadata.json", dict(pad=1))
        for name in ("eval_notes.json", "change_action.json", "evaluation.json", "root.lock"):
            (builder / name).touch()
        src = builder
        for name in ["pattern", "eval", "suite", "evolution", "saved"]:
            dest = self.root / name
            st.copy_pattern(src, dest, tests=False)
            self.assertEqual(runner.snapshot(dest / "assets"), runner.snapshot(builder / "assets"))
            for rel in ["main.tsx", "index.html", "guest.js"]:
                self.assertEqual((dest / rel).read_bytes(), (builder / rel).read_bytes())
            self.assertEqual({p.name for p in dest.iterdir()},
                             {"main.tsx", "contract.ts", "index.html", "guest.js", "assets"})
            src = dest
        compiled = gates.run_compile(src, COMPILER)
        self.assertTrue(compiled["passed"], compiled)


    def test_counter_real_typecheck_compile_and_native_tests(self):
        root = self.root / "counter"
        shutil.copytree(COUNTER, root)
        lock = (LABS / "deno.lock").read_bytes()
        result = gates.run_typecheck(root)
        self.assertTrue(result["passed"], result)
        self.assertEqual(result["command"], [])
        self.assertEqual((LABS / "deno.lock").read_bytes(), lock)
        result = gates.run_compile(root, COMPILER)
        self.assertTrue(result["passed"], result)
        self.assertTrue((root / "root.lock").is_file())
        result = gates.run_cf_test(root, CF)
        self.assertTrue(result["passed"], result)
        self.assertEqual(len(result["tests"]), 3)
        self.assertEqual(result["seed"], 42)
        (root / "wrong.ts").write_text('const value: number = "wrong";')
        result = gates.run_typecheck(root)
        self.assertFalse(result["passed"])
        self.assertFalse(result["infra"])

    def test_real_eval_compile_error_and_failed_step(self):
        app = self.root / "suite"
        shutil.copytree(COUNTER, app)
        test = app / "eval.test.tsx"
        test.write_text("oops")
        failed = gates.run_cf_test(app, CF, target=test.name)
        self.assertEqual(failed["exit_code"], 2)
        self.assertEqual(runner.eval_failures(failed, {}, None), ["eval_compile_error"])
        test.write_text('import { test } from "@commonfabric/pattern-language/test";\n'
                        'import C from "./main.tsx";\n'
                        'export const goal_0_count = test("goal_0_count", (t) => {\n'
                        'const a=t.owner("Ada"); const c=C({}); return [a.sees(c.value, 2)]; });')
        failed = gates.run_cf_test(app, CF, target=test.name)
        self.assertEqual(failed["exit_code"], 1)
        self.assertIn("stated 2", failed["tests"][0]["failure"]["detail"])
        self.assertEqual(runner.eval_failures(failed, self.item["evaluation"], NOTES), ["goal_fail"])

    def test_existing_mode_no_agent_or_input_mutation(self):
        original = runner.snapshot(COUNTER)
        out = self.root / "result"
        with patch.object(runner, "agent", side_effect=AssertionError), contextlib.redirect_stdout(io.StringIO()):
            code = runner.main(["--curriculum", str(self.path), "--out", str(out),
                                "--existing-pattern", str(COUNTER)])
        self.assertEqual(code, 0)
        self.assertEqual(original, runner.snapshot(COUNTER))
        data = st.load(out / "small/1/report.json")
        self.assertEqual(set(data["phases"]), {"compiler", "typecheck", "builder_test"})
        self.assertFalse(data["evaluator"])
        self.assertTrue((out / "summary.md").is_file())

    def scripted_run(self, fault=None, *, live=False):
        ev = self.item["evaluation"]
        item = st.load(LABS / st.CURRICULUM / "tier2/t2-inventory-evolution.json")
        self.assertEqual([s["step"] for s in runner.evolution_steps(item) if s["requires_new_declarations"]], [3, 5])
        inventory = item["evaluation"]
        actions = [c["expect"] for c in inventory["changes"]]
        ev["notes"] = inventory["notes"]
        if live:
            ev["liveUpgrade"] = inventory["liveUpgrade"]
        requests = ["Increment the counter.", "Increment it again.", "Add a bonus field.",
                    "A concert is announced.", "Add a second field."]
        ev["changes"] = [dict(expect=action, text=text, requires_new_declarations=action == "source",
                              **{"from": "Ada"},
                              keeps=f"The total stays at {min(i, 2)} after request {i}.")
                         for i, (action, text) in enumerate(zip(actions, requests), 1)]
        path = self.root / "changes.json"
        st.write(path, self.item)
        out = self.root / "out"
        seen = []

        def simulate(args, tools, root, prompt):
            if prompt == "prompt.md":
                self.assertFalse((root / "evaluation.json").exists())
                shutil.copyfile(COUNTER / "main.tsx", root / "main.tsx")
                shutil.copyfile(COUNTER / "counter.test.tsx", root / "main.test.tsx")
            elif prompt == "evolution_prompt.md":
                change = st.load(root / "change.json")
                self.assertEqual(change, {"from": "Ada", "text": requests[len(seen)]})
                self.assertFalse((root / "evaluation.json").exists())
                action = actions[len(seen)]
                seen.append(action)
                if fault == "json" and len(seen) == 2:
                    (root / "change_action.json").write_text("{")
                    return dict(passed=True, seconds=0)
                summary = {"state": "Ada sends increment({})", "source": "Added a new field",
                           "nothing": "Unrelated to counting"}[action]
                st.write(root / "change_action.json", dict(action=action, summary=summary))
                if action == "source":
                    main = root / "main.tsx"
                    field = "bonus" if len(seen) == 3 else "second"
                    source = st.read(main).replace("type Input = {", "type Input = { " + field +
                                                   ": Default<number, 0>,").replace(
                        "value: s.value,", f"value: s.value, {field}: s.{field},")
                    if fault == "incompatible" and len(seen) == 5:
                        source = source.replace("bonus: Default<number, 0>", 'bonus: Default<string, "">')
                    if fault == "trivial":
                        source = st.read(main) + "\n// no functional change\n"
                    elif fault == "compiler":
                        source = "invalid"
                    main.write_text(source)
            else:
                data = st.load(root / "evaluation.json")
                self.assertNotIn("changes", data)
                self.assertNotIn("liveUpgrade", data)
                step = len(seen)
                send = "a.sends(c.increment, {}), "
                cases = {"goal_0_count": send + "a.sees(c.value, 1)"}
                if step:
                    self.assertEqual(len(data["evolution"]), step)
                    history = send * min(step, 2)
                    target = {3: "bonus", 5: "second"}.get(step)
                    effect = f"a.sees(c.{target}, 0)" if target else f"a.sees(c.value, {min(step, 2)})"
                    cases[f"change_{step}_effect"] = history + effect
                    cases[f"keeps_{step}_0_count"] = "a.sees(c.value, 0), " + history + f"a.sees(c.value, {min(step, 2)})"
                # A hostile evaluator edit must never reach the executed implementation.
                (root / "main.tsx").write_text("broken!")
                body = 'import { test } from "@commonfabric/pattern-language/test";\nimport C from "./main.tsx";\n'
                for name, steps in cases.items():
                    body += f'export const {name} = test("{name}", (t) => {{\n'
                    body += 'const a = t.owner("Ada"); const c = C({}); return [' + steps + ']; });\n'
                (root / "eval.test.tsx").write_text(body)
                st.write(root / "eval_notes.json", NOTES)
            return dict(passed=True, seconds=0)

        with patch.object(runner, "agent", simulate), contextlib.redirect_stdout(io.StringIO()):
            result = runner.main(["--curriculum", str(path), "--out", str(out)])
        folder = out / "small/1"
        record = st.load(folder / "report.json")
        self.assertEqual(record["evolution_mode"], "replay_only")
        self.assertEqual(result, int(bool(fault or live)), record)
        self.assertEqual(st.load(out / "summary.json")["passed"], int(not (fault or live)))
        return record, folder

    def test_omitting_changes_does_not_turn_a_clean_initial_suite_into_a_pass(self):
        self.item["evaluation"]["changes"] = [
            {"from": "Ada", "text": "Count a visit.", "expect": "state"}]
        self.path.write_text(json.dumps(self.item))

        def simulate(args, tools, root, prompt):
            if prompt == "prompt.md":
                shutil.copyfile(COUNTER / "main.tsx", root / "main.tsx")
                shutil.copyfile(COUNTER / "counter.test.tsx", root / "main.test.tsx")
            else:
                self.assertEqual(prompt, "eval_prompt.md")
                self.assertNotIn("changes", st.load(root / "evaluation.json"))
                (root / "eval.test.tsx").write_text(
                    'import { test } from "@commonfabric/pattern-language/test";\n'
                    'import C from "./main.tsx";\n'
                    'export const goal_0_count = test("goal_0_count", (t) => {'
                    'const a = t.owner("Ada"); const c = C({}); return ['
                    'a.sends(c.increment, {}), a.sees(c.value, 1)]; });\n')
                st.write(root / "eval_notes.json", NOTES)
            return dict(passed=True, seconds=0)

        record, summary, _ = self.run_builder(simulate, "--no-run-evolution")
        self.assertTrue(record["phases"].get("eval_test", {}).get("passed"), record)
        self.assertEqual(record["failures"], ["unverified_evolution"])
        self.assertEqual(summary["evolution_status"], {"disabled": 1})
        self.assertEqual(summary["passed"], 0)

    def test_successful_previews_and_replay_leave_live_migration_unverified(self):
        record, _ = self.scripted_run(live=True)
        self.assertEqual(record["evolution_status"], "replayed")
        self.assertEqual(record["failures"], ["unverified_live_upgrade"])
        self.assertTrue(all(record["phases"][f"step{i}_upgrade"]["passed"] for i in (3, 5)))

    def test_scripted_agents_real_lock_replay_and_keeps(self):
        record, folder = self.scripted_run()
        phases = record["phases"]
        self.assertEqual([s["status"] for s in record["evolution"]], ["passed"] * 5)
        self.assertEqual([k for k in phases if k.endswith("_upgrade")],
                         ["step3_upgrade", "step5_upgrade"])
        for i in (3, 5):
            self.assertTrue(phases[f"step{i}_upgrade"]["passed"])
            probe = phases[f"step{i}_precheck"]
            self.assertFalse(probe["passed"])
            self.assertEqual([d["rule"] for d in probe["diagnostics"]], ["PLAN-11"])
            self.assertTrue(probe["lock_unchanged"])
            self.assertTrue(phases[f"step{i}_recheck"]["passed"])
            step = record["evolution"][i-1]
            self.assertGreater(step["added_declarations"], 0)
            self.assertTrue(step["lock_changed"])
        for i in range(1, 6):
            mode = "--lock" if i in (3, 5) else "--check-lock"
            self.assertIn(mode, phases[f"step{i}_compiler"]["command"])
            self.assertTrue(phases[f"step{i}_eval_test"]["passed"])
        old, new = [st.load(folder / name / "root.lock") for name in ("pattern", "evolved")]
        self.assertNotEqual(old, new)
        self.assertTrue(runner.stable_ids(old, new))

    def test_upgrade_rejects_type_change_even_with_stable_ids(self):
        record, folder = self.scripted_run("incompatible")
        phases = record["phases"]
        self.assertTrue(phases["step5_builder_test"]["passed"])
        self.assertTrue(phases["step5_recheck"]["passed"])
        self.assertEqual(record["failures"], ["evolution_fail", "unverified_evolution"])
        self.assertEqual(phases["step5_upgrade"]["diagnostics"][0]["rule"], "upgrade")
        self.assertNotIn("step5_eval_test", phases)
        self.assertIn("bonus: Default<number, 0>", st.read(folder / "evolved/main.tsx"))

    def test_trivial_edit_stops_mid_sequence(self):
        record, folder = self.scripted_run("trivial")
        self.assertEqual([s["status"] for s in record["evolution"]],
                         ["passed", "passed", "failed", "skipped", "skipped"])
        self.assertEqual(record["evolution"][2]["failures"], ["evolution_fail"])
        self.assertFalse(record["evolution"][2]["lock_changed"])
        self.assertIn("PLAN-11", record["evolution"][2]["error"])
        self.assertEqual(runner.snapshot(folder / "pattern"), runner.snapshot(folder / "evolved"))

    def test_malformed_step_json_is_infra(self):
        record, _ = self.scripted_run("json")
        self.assertEqual(record["failures"], ["infra", "unverified_evolution"])
        self.assertEqual([s["status"] for s in record["evolution"]],
                         ["passed", "failed", "skipped", "skipped", "skipped"])

    def test_non_lock_diagnostic_stops_precheck(self):
        record, _ = self.scripted_run("compiler")
        self.assertIn("compiler", record["evolution"][2]["failures"])
        self.assertNotIn("step3_compiler", record["phases"])
        self.assertNotEqual(record["phases"]["step3_precheck"]["diagnostics"][0]["rule"], "PLAN-11")


class GuestBundleAndSmokeTests(Temporary):
    def test_guest_deno_json_staged_readonly_and_excluded_from_pattern_copy(self):
        builder = self.root / "builder"
        st.stage_workspace(builder, self.item, LABS, examples="minimal")
        deno_json = builder / "deno.json"
        self.assertTrue(deno_json.is_file())
        self.assertFalse(deno_json.stat().st_mode & 0o222)
        imports = st.load(deno_json)["imports"]
        self.assertIn("@commonfabric/pattern-language/guest", imports)
        self.assertIn("@commonfabric/js-values/deep-equal", imports)
        dest = self.root / "copied"
        dest.mkdir()
        st.copy_pattern(builder, dest)
        self.assertFalse((dest / "deno.json").exists())

    def test_infer_input_bindings_resolves_imported_state_interface(self):
        import browser_smoke
        pdir = self.root / "pat"
        pdir.mkdir()
        (pdir / "data.ts").write_text(
            "export interface State {\n"
            "  elske: Principal;\n"
            "  title: string;\n"
            "  count: Default<number, 0>;\n"
            "  selected?: string;\n"
            "  notes: Default<string[], []>;\n"
            "}\n",
            encoding="utf-8",
        )
        (pdir / "main.tsx").write_text(
            "import { type State } from './data.ts';\n"
            "export default pattern((s: PatternState<State>) => ({}));\n",
            encoding="utf-8",
        )
        got = browser_smoke.infer_input_bindings(pdir, "did:peer:owner", "My Title")
        self.assertEqual(got, {"elske": "did:peer:owner", "title": "My Title"})

    def test_render_gallery_writes_html_with_badges_and_judge(self):
        import browser_smoke
        item_dir = self.root / "demo/1"
        item_dir.mkdir(parents=True)
        (item_dir / "desktop.png").write_bytes(b"png")
        (item_dir / "mobile.png").write_bytes(b"png")
        gallery = self.root / "gallery.html"
        browser_smoke.render_gallery(self.root, [dict(
            id="demo", repeat="1", label="demo (run 1)", title="Demo Pattern",
            item_dir=item_dir, report={"passed": True, "failures": []}, spec=None,
            smoke={"passed": True, "errors": [], "warnings": [], "desktop": {"mainRect": {"width": 1024, "height": 780}}, "mobile": {}},
            visual_judge={"passed": True, "infra": False, "scores": {"visual_craft": 4, "layout_fit": 4, "spec_fidelity_ui": 4, "shareability": 4},
                          "summary": "Clean layout", "strengths": ["Crisp art"], "defects": []},
        )], gallery)
        html_text = gallery.read_text("utf-8")
        self.assertIn("Demo Pattern", html_text)
        self.assertIn("Smoke: PASS", html_text)
        self.assertIn("share=4/5", html_text)
        self.assertIn("demo/1/desktop.png", html_text)


if __name__ == "__main__":
    unittest.main()
