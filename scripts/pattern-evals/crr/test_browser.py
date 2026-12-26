"""Offline tests for the compiled-row browser checks and visual judge."""

from contextlib import nullcontext
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread
import unittest
from unittest.mock import patch

import browser_smoke as browser
import runner_process
import visual_judge as judge


HOLDER = Path(__file__).parents[3] / "runtime/core/server/src/guest-frame.html"


def probe(**overrides):
    return dict({"goal": "Add a tray",
                 "steps": [{"action": "click", "name": "Count"}],
                 "expect": {"text": "One ready"}}, **overrides)


def report(plan):
    return {"phases": {"eval_test": {"notes": {"browserProbe": plan}}}}


class BrowserChecks(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.item = self.root / "trays" / "1"
        self.item.mkdir(parents=True)

    def test_server_requires_the_advertised_address_and_drains_until_exit(self):
        address = "Compiled-row server listening on 127.0.0.1:3001"
        command = [sys.executable, "-c",
                   f"import sys; print({address!r}, file=sys.stderr); sys.stderr.write('log\\n' * 100000)"]
        with runner_process.service(command, address):
            pass
        with self.assertRaisesRegex(RuntimeError, "127.0.0.1:3002"):
            with runner_process.service(command, address.replace("3001", "3002")):
                self.fail("Unexpected listening address")

    def test_startup_failure_includes_only_recent_diagnostics(self):
        error = "Unable to open the deployment"
        command = [sys.executable, "-c",
                   f"import sys; sys.stderr.write('old message\\n' + 'detail\\n' * 8 + {error!r})"]
        with self.assertRaisesRegex(RuntimeError, error) as caught:
            with runner_process.service(command, "ready"):
                self.fail("Missing readiness notification")
        self.assertNotIn("old message", str(caught.exception))

    def test_cleanup_releases_a_worker_pipe_after_the_leader_exits(self):
        worker = "import signal; print('ready', flush=True); signal.pause()"
        leader = f"import subprocess, sys; subprocess.Popen([sys.executable, '-c', {worker!r}])"
        with subprocess.Popen([sys.executable, "-c", leader], start_new_session=True,
                              stdout=subprocess.PIPE) as child:
            try:
                self.assertEqual(child.stdout.readline(), b"ready\n")
                self.assertEqual(child.wait(), 0)
            finally:
                runner_process.stop_group(child)
            self.assertEqual(child.stdout.read(), b"")

    def test_stuck_deployment_stops_the_batch(self):
        items = [dict(key="one"), dict(key="two")]
        replies = ['{"did":"owner"}', "", TimeoutError("stuck deploy")]
        with patch.object(runner_process, "service", return_value=nullcontext()), \
                patch.object(browser, "run_cli", side_effect=replies) as run:
            with self.assertRaisesRegex(TimeoutError, "stuck deploy"):
                browser.browser_batch(items, "cf", self.root, {})
            self.assertEqual([call.args[0][1] for call in run.call_args_list], ["keygen", "init", "create"])

    def test_stuck_service_is_not_ready(self):
        # A zero runner budget exercises cancellation without a real delay.
        command = [sys.executable, "-c", "import signal; signal.pause()"]
        with patch.object(runner_process, "RUNNER_SECONDS", 0), self.assertRaises(TimeoutError):
            with runner_process.service(command, "ready"):
                self.fail("Missing readiness notification")

    def test_stuck_driver_preserves_completed_items(self):
        for item in (self.item, self.root / "other" / "1"):
            (item / "pattern").mkdir(parents=True)
            (item / "pattern/main.tsx").write_text("export default {}")
            (item / "report.json").write_text(json.dumps(report(probe())))

        def stuck(*args):
            record = dict(status="verified", interaction=dict(status="verified", reason="new_visible_outcome"))
            (self.item / "browser_smoke.json").write_text(json.dumps(record))
            raise TimeoutError("stuck driver")

        with patch.object(browser, "browser_batch", side_effect=stuck):
            summary, _ = browser.run_browser_smoke(self.root)
        self.assertEqual({item["id"]: item["status"] for item in summary["items"]},
                         {"trays": "verified", "other": "infra"})

    def test_runtime_defaults_follow_the_selected_checkout(self):
        (self.item / "pattern").mkdir()
        (self.item / "pattern/main.tsx").write_text("export default {}")
        (self.item / "report.json").write_text(json.dumps(report(probe())))
        labs = self.root / "other"
        target = labs / "runtime/core/target"
        with patch.object(browser, "browser_batch") as run:
            browser.run_browser_smoke(self.root, labs_dir=labs)
        self.assertEqual(run.call_args.args[1:3], (target / "debug/cf", target / "row-assets"))

    def test_only_empty_default_user_role_rosters_receive_the_owner(self):
        (self.item / "main.tsx").write_text("""
            import type { State } from "./state.ts";
            export default pattern((s: PatternState<State>) => ({}));
        """)
        (self.item / "state.ts").write_text("""
            type Team = readonly [UserRole<'caregivers'>, UserRole<"mentors">];
            // UserRole<"followers">
            type State = {
              caregivers: Default<Principal[], []>;
              mentors: Default<Array<Principal>, []>;
              followers: Default<Principal[], []>;
              visitors: Default<Principal[], []>;
              names: Default<string[], []>;
              journal: Confidential<Default<string, "">, Team>;
            };
        """)
        self.assertEqual(browser.infer_input_bindings(self.item, "owner", "Team"), {
            "caregivers": ["owner"], "mentors": ["owner"],
        })

    def test_nested_records_do_not_hide_or_supply_principal_inputs(self):
        named = "export default pattern((s: PatternState<Desk>) => ({}));"
        for start, end in (("type Desk = {", "};" + named), ("interface Desk {", "}" + named),
                           ("const entry = pattern<{", "}>(() => ({}));")):
            with self.subTest(start=start):
                (self.item / "main.tsx").write_text(start + """
                  tools: Default<Tool[], [
                    { name: "Drill"; detail: { owner: Principal } },
                    { name: "Brace }"; label: 'it{em' }
                  ]>;
                  // An unmatched } in a comment.
                  nested: { /* } */ hidden: Principal; };
                  participants: Principal[];
                """ + end)
                shapes = {}
                bindings = browser.infer_input_bindings(self.item, "owner", "Desk", principal_shapes=shapes)
                self.assertEqual(bindings, {"participants": ["owner"]})
                self.assertEqual(shapes, {"participants": "Principal[]"})

    def test_scalar_roles_get_distinct_identities_in_declaration_order(self):
        (self.item / "main.tsx").write_text("""
            type Helper = { author: Principal };
            const helper = pattern((s: PatternState<Helper>) => ({}));
            type State = {
              team: Principal[]; west: Principal; east: Principal;
              label: Default<string, "Hidden; extra: Principal; text">;
              reserve?: Principal; /* ignored: Principal; */ referee: Principal,
              substitute: Principal | undefined; // hidden: Principal;
              records: Default<{ name: string; author: Principal }[], []>;
            };
            export default pattern((s: PatternState<State>) => ({}));
        """)
        (self.item / "main.test.tsx").write_text("type State = { unexpected: Principal };")
        keys = []

        def keygen(args):
            executable, command, key = args
            self.assertEqual((executable, command), ("pinned-cf", "keygen"))
            key.write_text("fixture")
            keys.append(key)
            return json.dumps({"did": f"role-{len(keys)}"})

        with patch.object(browser, "run_cli", side_effect=keygen):
            got = browser.infer_input_bindings(self.item, "owner", "Team", cf_bin="pinned-cf")
        self.assertEqual(got, {
            "team": ["owner"], "west": "owner", "east": "role-1", "referee": "role-2",
        })
        self.assertEqual(len(keys), 2)
        self.assertTrue(all(not key.exists() for key in keys))

    def test_accepts_only_bounded_named_actions_and_an_explicit_outcome(self):
        valid = probe(steps=[
            {"action": "fill", "name": "Item", "value": "Tray"},
            {"action": "select", "name": "Group", "value": "green"},
            {"action": "click", "name": "Add", "guest": True},
        ], expect={"button": "Remove tray", "guest": True})
        self.assertEqual(browser.validated_probe(report(valid)), {"probe": valid})
        self.assertEqual(browser.validated_probe({}), {"probeError": "missing_probe"})
        for invalid in (None, {}, probe(steps=[]), probe(steps=valid["steps"] * 3),
                        probe(steps=[{"action": "script", "name": "foo"}]),
                        probe(steps=[{"action": "click", "name": "Add", "selector": "#submit"}]),
                        probe(steps=[{"action": "fill", "name": "Text"}]),
                        probe(expect={"text": "One", "button": "One"}),
                        probe(expect={"guest": "false", "text": "One"})):
            with self.subTest(plan=invalid):
                self.assertEqual(browser.validated_probe(report(invalid)), {"probeError": "invalid_probe"})

    def test_initial_browser_check_uses_the_initial_guest_contract(self):
        pattern = self.item / "pattern"
        pattern.mkdir()
        (pattern / "main.tsx").write_text("export default {}")
        for initial, later in (("native", "native-with-guest"), ("native-with-guest", "native")):
            data = dict(report(probe()), guests=[dict(phase="compiler", actual=initial),
                                                dict(phase="step3_compiler", actual=later)])
            (self.item / "report.json").write_text(json.dumps(data))
            item, = browser.discover_items(self.root)
            self.assertEqual(item["expect_guest"], initial == "native-with-guest")

    def test_counts_missing_builds_and_does_not_use_stale_screenshots_on_infra(self):
        for path in (self.item / "pattern", self.item / "work/builder/pattern"):
            path.mkdir(parents=True)
            (path / "main.tsx").write_text("export default {}")
        (self.item / "report.json").write_text(json.dumps(report(probe())))
        (self.item / "desktop.png").write_bytes(b"stale")
        (self.item / "mobile.png").write_bytes(b"stale")
        second = self.item.parent / "2"
        second.mkdir()
        (second / "report.json").write_text('{"phases":{"compiler":{"passed":false}}}')
        curriculum = self.root / "task.json"
        curriculum.write_text(json.dumps(dict(id="trays", title="Trays", spec=dict(idea={}),
                                              evaluation={"goals": ["private"]})))
        items = browser.discover_items(self.root, curriculum)
        self.assertEqual(len(items), 2)
        self.assertEqual(items[0]["spec"], {"id": "trays", "title": "Trays", "idea": {}})
        with patch.object(browser, "browser_batch", side_effect=RuntimeError("no browser")), \
                patch.object(judge, "judge_item") as run:
            summary, gallery = browser.run_browser_smoke(
                self.root, do_visual_judge=True, curriculum_dir=curriculum)
            run.assert_not_called()
        self.assertEqual((summary["infra"], summary["unverified"], summary["verified"]), (1, 1, 0))
        self.assertNotIn("<img", gallery.read_text())

    def test_large_run_splits_at_the_compile_quota_and_keeps_batch_errors_separate(self):
        for repeat in range(1, 32):
            item = self.item.parent / str(repeat)
            (item / "pattern").mkdir(parents=True)
            (item / "pattern/main.tsx").write_text("export default {}")
            (item / "report.json").write_text(json.dumps(report(probe())))
        with patch.object(browser, "browser_batch", side_effect=[RuntimeError("first"), None]) as run:
            browser.run_browser_smoke(self.root)
        self.assertEqual([len(call.args[0]) for call in run.call_args_list], [30, 1])
        for call, expected in zip(run.call_args_list, ["first", "No result from browser runner"]):
            path = call.args[0][0]["item_dir"] / "browser_smoke.json"
            self.assertEqual(json.loads(path.read_text())["exception"], expected)

    def test_interaction_and_visual_verdicts_are_independent(self):
        smoke = dict(status="verified", passed=True, interaction=dict(status="unverified"))
        entry = dict(id="trays", repeat="1", smoke=smoke, visual_judge=None)
        self.assertEqual(browser.summarize_item(entry, False)["status"], "unverified")
        smoke["interaction"]["status"] = "verified"
        self.assertEqual(browser.summarize_item(entry, False)["status"], "verified")
        self.assertEqual(browser.summarize_item(entry, True)["status"], "unverified")
        entry["visual_judge"] = dict(infra=True, passed=False)
        self.assertEqual(browser.summarize_item(entry, True)["status"], "infra")
        entry["visual_judge"] = dict(infra=False, passed=False)
        self.assertEqual(browser.summarize_item(entry, True)["status"], "failed")
        entry["visual_judge"] = dict(infra=False, passed=True)
        smoke["interaction"]["status"] = "failed"
        self.assertEqual(browser.summarize_item(entry, True)["status"], "failed")

    def test_invalid_grade_is_infra_and_low_scores_veto_a_pass(self):
        grade = {"scores": dict.fromkeys(judge.AXES, 4), "pass": True,
                 "summary": "Clear", "strengths": [], "defects": []}
        self.assertTrue(judge.parse_grade(json.dumps(grade))["passed"])
        for invalid in ("false", None, 1):
            with self.assertRaises(ValueError):
                judge.parse_grade(json.dumps({**grade, "pass": invalid}))
        for invalid in (True, 3.5, "4", 0, 6):
            grade["scores"]["layout_fit"] = invalid
            with self.assertRaises(ValueError):
                judge.parse_grade(json.dumps(grade))
        grade["scores"]["layout_fit"] = 2
        self.assertFalse(judge.parse_grade(json.dumps(grade))["passed"])

    def test_visual_judge_only_receives_public_spec_initial_metrics_and_two_images(self):
        for name in ("desktop.png", "mobile.png", "report.json"):
            (self.item / name).write_bytes(b"example")
        spec = dict(id="trays", title="Trays", idea={"does": "Count", "notes": "SECRET"},
                    evaluation={"goals": ["SECRET"]})
        smoke = {"interaction": "SECRET", "errors": ["SECRET"], "desktop": {
            "horizontalOverflowPx": 8, "mainTextSample": "SECRET",
            "guestFrames": [{"textSample": "SECRET"}]}}

        def inspect(cmd, *, cwd, input, env, **options):
            self.assertEqual({path.name for path in cwd.iterdir()}, {"desktop.png", "mobile.png", "schema.json"})
            self.assertEqual(cmd[cmd.index("--output-schema") + 1], "schema.json")
            self.assertEqual(json.loads((cwd / "schema.json").read_text()), judge.GRADE)
            (cwd / cmd[cmd.index("-o") + 1]).write_text(json.dumps({
                "scores": dict.fromkeys(judge.AXES, 4), "pass": True, "summary": "Good",
                "strengths": [], "defects": [],
            }))
            self.assertNotIn("SECRET", input)
            self.assertIn("Count", input)
            self.assertIn("horizontalOverflowPx", input)
            self.assertNotIn(str(self.item), " ".join(cmd) + input)
            self.assertIn("--no-subagents", cmd)
            self.assertIn("--ignore-user-config", cmd)
            self.assertIn('default_permissions="crr"', cmd)
            self.assertNotIn("CF_BIN", env)
            return subprocess.CompletedProcess(cmd, 0, stdout="{}", stderr="tokens used\n1,234\n")

        with patch("run_crr.probe_access", return_value={"passed": False}), \
                patch.object(runner_process, "run") as run:
            result = judge.judge_item(self.item, spec=spec, smoke=smoke)
            self.assertTrue(result["infra"])
            run.assert_not_called()
        with patch("run_crr.probe_access", return_value={"passed": True}), \
                patch.object(runner_process, "run", side_effect=TimeoutError("stuck judge")):
            result = judge.judge_item(self.item, spec=spec, smoke=smoke)
            self.assertTrue(result["infra"])
            self.assertEqual(json.loads((self.item / "visual_judge.json").read_text())["error"], "stuck judge")
        with patch("run_crr.probe_access", return_value={"passed": True}), \
                patch.object(runner_process, "run", side_effect=inspect) as run:
            result = judge.judge_item(self.item, spec=spec, smoke=smoke)
            self.assertTrue(result["passed"])
            self.assertEqual(result["tokens_used"], 1234)
            run.assert_called_once()

    def test_deploy_does_not_retry_with_a_different_instance(self):
        item = dict(pattern_dir=self.item, title="Trays")
        replies = ['{"address":"space"}', '{"lineage":"version"}', RuntimeError("unavailable")]
        with patch.object(browser, "infer_input_bindings", return_value={"title": "Trays"}), \
                patch.object(browser, "run_cli", side_effect=replies) as call:
            with self.assertRaisesRegex(RuntimeError, "unavailable"):
                browser.deploy("cf", "server", "owner", "journal", "did", item)
            self.assertEqual(call.call_count, 3)

    def run_chrome_cases(self, markup, plans, *, visible=None, expect_guest=False, holder=False):
        if not shutil.which("deno") or not (
                Path("/Applications/Google Chrome.app").exists() or shutil.which("google-chrome")):
            self.skipTest("Needs local Chrome and Deno")
        # A local fixture exercises the browser protocol without a compiler,
        # a model or a connection to any deployed space.
        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                if holder and self.path == "/.guest":
                    self.send_header("Content-Security-Policy", "sandbox allow-scripts")
                    self.end_headers()
                    self.wfile.write(HOLDER.read_bytes())
                    return
                self.end_headers()
                self.wfile.write(b"""
                <dialog class="row-auth" open>
                  <input aria-label="Identity key file" type=file onchange="this.parentNode.remove()">
                </dialog>
                """)
                self.wfile.write(markup)

        with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            thread = Thread(target=server.serve_forever, daemon=True)
            thread.start()
            origin = f"http://127.0.0.1:{server.server_port}"
            key = self.root / "identity.key"
            key.write_text("fixture")
            results = {}
            items = []
            for case, plan in plans.items():
                output = self.root / case
                output.mkdir()
                items.append(dict(id=case, label=case, url=f"{origin}/{case}",
                                  outDir=str(output), probe=plan, visible=visible, expectGuest=expect_guest))
            try:
                browser.run_chrome(self.root, origin, key, items, results)
            finally:
                server.shutdown()
                thread.join()
        return results

    def test_chrome_checks_full_initial_text_at_each_width_before_clicks(self):
        markup = b"""
            <style>@media (max-width: 500px) { .wide { display: none } }</style>
            <div class="row-shell"><main><cf-theme>
              <p></p><p>Linseed</p><p class="wide">Salt Lines</p>
              <button>Harbor Glass</button><span>Mystery</span>
              <cf-button style="display:inline-block">Winter Tracks</cf-button><span>Nature</span>
              <button class="wide">Old Map</button><span>History</span>
              <button hidden>Missing Volume</button><span>Biography</span>
              <button onclick="this.textContent='One ready'">Count</button>
            </cf-theme></main></div>
            <script>
              document.querySelector("p").textContent = "Bakery ".repeat(50) + "NIGHT FERRY";
              window.commonfabric = {viewSettled: async () => {}};
            </script>
        """
        expected = ["Night Ferry", "Lin", "Salt Lines", "One ready", "Harbor Glass",
                    "Winter Tracks", "Old Map", "Missing Volume"]
        result = self.run_chrome_cases(markup, {"list": probe()}, visible=expected)["list"]
        self.assertNotIn("NIGHT FERRY", result["desktop"]["mainTextSample"])
        self.assertEqual(result["desktop"]["missingText"], ["Lin", "One ready", "Missing Volume"])
        self.assertEqual(result["mobile"]["missingText"],
                         ["Lin", "Salt Lines", "One ready", "Old Map", "Missing Volume"])

    def test_chrome_requires_a_new_visible_outcome_and_rejects_policy_errors(self):
        markup = b"""
            <div class="row-shell"><main><cf-theme>
              <button>Count</button>
              <output>Zero ready</output>
            </cf-theme></main></div>
            <script>
              if (location.pathname === "/refused") {
                document.querySelector("main").replaceChildren();
                document.body.insertAdjacentHTML("beforeend", "<p>Pattern subscription refused</p>");
              } else {
                window.commonfabric = {viewSettled: async () => {}};
                document.querySelector("main").insertAdjacentHTML("beforeend", "<p>Notes</p>");
              }
              document.querySelector("button")?.addEventListener("click", () => {
                if (location.pathname !== "/inert")
                  document.querySelector("output").textContent = "One ready";
                if (location.pathname === "/policy")
                  document.querySelector("main").insertAdjacentHTML(
                    "afterbegin", "<p role=alert>This action is not allowed by the space's policy.</p>"
                  );
                if (location.pathname === "/notice")
                  document.body.insertAdjacentHTML(
                    "beforeend", "<div class=cf-notices><p role=alert>This action is not allowed by the space's policy.</p></div>"
                  );
              });
            </script>
        """
        plans = {case: probe() for case in ("visible", "policy", "notice", "inert", "refused")}
        plans.update(existing=probe(expect={"text": "Zero ready"}), missing=None,
                     wrong=probe(steps=[{"action": "click", "name": "Count all"}]))
        results = self.run_chrome_cases(markup, plans)
        self.assertEqual({k: r["interaction"]["status"] for k, r in results.items()},
                         dict(visible="verified", existing="unverified", policy="failed", notice="failed",
                              inert="failed", missing="unverified", refused="unverified", wrong="unverified"))
        self.assertEqual(results["refused"]["status"], "failed")
        self.assertEqual(results["refused"]["pageErrors"], [])
        self.assertIn("desktop_shell_error:Pattern subscription refused", results["refused"]["errors"])
        self.assertIn("mobile_shell_error:Pattern subscription refused", results["refused"]["errors"])
        self.assertEqual(results["existing"]["interaction"]["completed"], 0)
        self.assertIn("policy", results["policy"]["interaction"]["reason"])
        self.assertIn("policy", results["notice"]["interaction"]["reason"])
        self.assertEqual(results["missing"]["interaction"]["completed"], 0)

    def test_chrome_fills_only_exact_unambiguous_component_fields(self):
        markup = b"""
            <div class="row-shell"><main><cf-theme>
              <cf-input role="textbox" aria-label="Visitor name"></cf-input>
              <cf-textarea role="textbox" aria-label="Notes"></cf-textarea>
              <input aria-label="Code">
              <output>Waiting</output>
            </cf-theme></main></div>
            <script>
              window.commonfabric = {viewSettled: async () => {}};
              function editor(host, tag) {
                const shadow = document.querySelector(host).attachShadow({mode: "open"});
                return shadow.appendChild(document.createElement(tag));
              }
              const visitor = editor("cf-input", "input");
              visitor.placeholder = "Full name";
              const notes = editor("cf-textarea", "textarea");
              const code = document.querySelector("main input");
              code.onchange = () => {
                document.querySelector("output").textContent = [visitor.value, notes.value, code.value].join("/");
              };
              if (location.pathname === "/duplicate")
                document.querySelector("main").insertAdjacentHTML("beforeend", '<input aria-label="Visitor name">');
            </script>
        """
        plan = probe(steps=[
            {"action": "fill", "name": "Visitor name", "value": "Ada"},
            {"action": "fill", "name": "Notes", "value": "Morning"},
            {"action": "fill", "name": "Code", "value": "32"},
        ], expect={"text": "Ada/Morning/32"})
        partial = probe(steps=[{"action": "fill", "name": "Visitor", "value": "Ada"}])
        cases = self.run_chrome_cases(markup, dict(fields=plan, duplicate=plan, partial=partial))
        self.assertEqual(cases["fields"]["interaction"]["status"], "verified")
        for name in ("partial", "duplicate"):
            self.assertEqual(cases[name]["interaction"]["status"], "unverified")
            self.assertEqual(cases[name]["interaction"]["completed"], 0)

    def test_chrome_selects_by_native_value_or_exact_component_option_label(self):
        markup = b"""
            <div class="row-shell"><main><cf-theme>
              <cf-select role="combobox" aria-label="Bench"></cf-select>
              <select aria-label="Rack"><option>None</option><option value="n">North</option></select>
              <output>Waiting</output>
            </cf-theme></main></div>
            <script>
              window.commonfabric = {viewSettled: async () => {}};
              const shadow = document.querySelector("cf-select").attachShadow({mode: "open"});
              shadow.innerHTML = '<select><option value="0">West</option><option value="1">East</option></select>';
              const bench = shadow.querySelector("select");
              if (location.pathname === "/duplicate") bench.add(new Option("East", "2"));
              const rack = document.querySelector("main select");
              rack.onchange = () => {
                document.querySelector("output").textContent = bench.value + "/" + rack.value;
              };
            </script>
        """
        steps = [{"action": "select", "name": "Bench", "value": "East"},
                 {"action": "select", "name": "Rack", "value": "n"}]
        plan = probe(steps=steps, expect={"text": "1/n"})
        results = self.run_chrome_cases(markup, dict(exact=plan, duplicate=plan))
        self.assertEqual(results["exact"]["interaction"]["status"], "verified")
        self.assertEqual(results["duplicate"]["interaction"]["completed"], 0)

    def test_guest_trigger_needs_a_native_click_and_a_matching_outcome(self):
        visible = probe(guestAfterClick="visible", expect=dict(text="One ready", guest=True))
        transient = probe(guestAfterClick="transient")
        for valid in (visible, transient):
            self.assertEqual(browser.validated_probe(report(valid)), {"probe": valid})
        for invalid in (probe(guestAfterClick=True), probe(guestAfterClick="visible"),
                        dict(visible, guestAfterClick="transient"),
                        dict(transient, steps=[dict(action="fill", name="Focus", value="New")]),
                        dict(transient, steps=[dict(action="click", name="Run", guest=True)])):
            self.assertEqual(browser.validated_probe(report(invalid)), {"probeError": "invalid_probe"})

    def test_chrome_requires_the_declared_guest_lifecycle_and_a_new_outcome(self):
        markup = b"""
            <div class="row-shell"><main><cf-theme>
              <button>Count</button><p></p>
            </cf-theme></main></div>
            <script>
              const main = document.querySelector("main");
              const mode = location.pathname;
              const ready = () => document.querySelector("p").textContent = "One ready";
              let done;
              let requested = false;
              window.commonfabric = {viewSettled: async () => {
                if (requested) {
                  requested = false;
                  requestAnimationFrame(() => requestAnimationFrame(mount));
                }
                await done;
              }};
              function mount() {
                if (mode === "/missing") return ready();
                const host = document.createElement("cf-iframe");
                host.style = "display:block;width:260px;height:" + (mode === "/small" ? 1 : 150) + "px";
                const frame = document.createElement("iframe");
                done = new Promise(resolve => {
                  frame.onload = () => {
                    if (["/transient", "/delayed", "/wrong"].includes(mode)) host.remove();
                    if (mode !== "/wrong") ready();
                    resolve();
                  };
                });
                frame.srcdoc = "<p>One ready</p>";
                host.append(frame);
                main.append(host);
              }
              if (mode === "/early") mount();
              document.querySelector("button").onclick = () => {
                if (mode === "/delayed") requested = true;
                else mount();
              };
            </script>
        """
        visible = probe(guestAfterClick="visible", expect=dict(text="One ready", guest=True))
        transient = probe(guestAfterClick="transient")
        cases = dict(visible=visible, transient=transient, early=visible, missing=transient,
                     small=visible, stays=transient, ordinary=probe(), wrong=transient, delayed=transient)
        rows = self.run_chrome_cases(markup, cases, expect_guest=True)
        for mode in ("visible", "transient", "delayed"):
            row = rows[mode]
            self.assertEqual(row["status"], "verified", row)
            self.assertEqual(row["interaction"]["status"], "verified", row["interaction"])
            self.assertEqual(row["interaction"]["guestMount"],
                             dict(attached=1, loaded=1, detached=int(mode != "visible")))
            self.assertEqual(row["desktop"]["guestFrames"], [])
            self.assertEqual(row["mobile"]["guestFrames"], [])
        self.assertEqual(rows["wrong"]["interaction"]["reason"], "expected_outcome_missing")
        self.assertEqual(rows["wrong"]["interaction"]["guestMount"]["detached"], 1)
        self.assertIn("desktop_missing_guest_frame", rows["ordinary"]["errors"])
        self.assertIn("guest_before_trigger", rows["early"]["errors"])
        self.assertEqual(rows["missing"]["interaction"]["reason"], "guest_mount_not_observed")
        self.assertEqual(rows["stays"]["interaction"]["reason"], "guest_did_not_close")
        self.assertIn("collapsed_guest_frame", rows["small"]["interaction"]["reason"])

    def test_chrome_verifies_a_guest_reply_after_the_host_settles(self):
        markup = b"""
            <div class="row-shell"><main><cf-theme>
              <cf-iframe style="display:block;width:260px;height:150px">
                <iframe sandbox="allow-scripts"></iframe>
              </cf-iframe>
            </cf-theme></main></div>
            <script>
              window.commonfabric = {viewSettled: async () => {}};
              const iframe = document.querySelector("iframe");
              iframe.onload = () => {
                const {port1,port2} = new MessageChannel();
                port1.onmessage = () => port1.postMessage({kind:"reply"});
                iframe.contentWindow.postMessage({kind:"guest-port"},"*",[port2]);
              };
              iframe.srcdoc = `<button>Load</button><main>Starting</main><script>
                addEventListener("message", ({ports:[port]}) => {
                  port.onmessage = () => document.querySelector("main").textContent = "Tray ready";
                  document.querySelector("button").onclick = () => port.postMessage({kind:"load"});
                });
              <\\/script>`;
            </script>
        """
        plan = probe(steps=[dict(action="click", name="Load", guest=True)],
                     expect=dict(text="Tray ready", guest=True))
        result = self.run_chrome_cases(markup, dict(guest=plan))["guest"]
        self.assertEqual(result["status"], "verified", result)
        for size in ("desktop", "mobile"):
            self.assertIn("Starting", result[size]["guestFrames"][0]["textSample"])
        self.assertEqual(result["interaction"]["status"], "verified", result)

    def test_chrome_reaches_a_guest_inside_the_server_holder_document(self):
        markup = b"""
            <div class="row-shell"><main><cf-theme>
              <button>Open</button>
              <cf-iframe style="display:block;width:260px;height:150px">
                <iframe sandbox="allow-scripts" src="/.guest"></iframe>
              </cf-iframe>
            </cf-theme></main></div>
            <script>
              window.commonfabric = {viewSettled: async () => {}};
              const host = document.querySelector("cf-iframe");
              const iframe = document.querySelector("iframe");
              iframe.onload = () => iframe.contentWindow.postMessage({
                kind: "guest-document", sandbox: "allow-scripts", allow: "",
                title: "Tray", scheme: "light",
                srcdoc: `<button>Load</button><main>Starting</main><script>
                  document.querySelector("button").onclick = () =>
                    document.querySelector("main").textContent = "Tray ready";
                <\\/script>`,
              }, "*", [new MessageChannel().port2]);
              if (location.pathname === "/opened") {
                host.remove();
                document.querySelector("button").onclick = () =>
                  document.querySelector("cf-theme").append(host);
              }
            </script>
        """
        inside = probe(steps=[dict(action="click", name="Load", guest=True)],
                       expect=dict(text="Tray ready", guest=True))
        opened = probe(guestAfterClick="visible",
                       steps=[dict(action="click", name="Open")],
                       expect=dict(text="Starting", guest=True))
        rows = self.run_chrome_cases(markup, dict(inside=inside, opened=opened), holder=True)
        for row in rows.values():
            self.assertEqual(row["status"], "verified", row)
            self.assertEqual(row["interaction"]["status"], "verified", row["interaction"])
        for size in ("desktop", "mobile"):
            self.assertIn("Starting", rows["inside"][size]["guestFrames"][0]["textSample"])

    def test_chrome_distinguishes_a_painted_guest_from_an_empty_frame(self):
        markup = b"""
            <div class="row-shell"><main><cf-theme>
              <cf-iframe style="display:block;width:260px;height:150px"><iframe></iframe></cf-iframe>
            </cf-theme></main></div>
            <script>
              window.commonfabric = {viewSettled: async () => {}};
              document.querySelector("iframe").srcdoc = location.pathname === "/painted"
                ? "<style>body{height:100px;background:conic-gradient(red,blue)}</style><body></body>"
                : location.pathname === "/wrapper"
                ? "<div style='height:50px;background:linear-gradient(red,blue)'></div>"
                : "<div hidden style='height:50px;background:linear-gradient(red,blue)'></div>";
            </script>
        """
        results = self.run_chrome_cases(markup, dict(painted=None, wrapper=None, empty=None))
        self.assertEqual(results["wrapper"]["status"], "verified", results["wrapper"]["errors"])
        self.assertEqual(results["painted"]["status"], "verified", results["painted"]["errors"])
        self.assertIn("desktop_empty_guest_frame", results["empty"]["errors"])
