import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch


SPEC = importlib.util.spec_from_file_location("results", Path(__file__).with_name("results.py"))
results = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(results)

TARGETS = results.targets()
REVISION = "a" * 40
MAIN_REVISION = "b" * 40


def observation(counts):
    samples = [float(index) / 100 for index in range(300)]
    return {
        "count": len(samples),
        "samples": samples,
        "medianMs": 1.495,
        "p95Ms": 2.84,
        "counts": {name: 0 for name in counts},
        "scope": "Unit-test fixture",
        "endpoint": "Unit-test endpoint",
        "hardware": "Unit-test machine",
        "naiveCheck": True,
    }


def fixture():
    floors = {
        name: observation(results.required_floor_counts(name))
        for name in results.required_floors(TARGETS)
    }
    for name, count in {"F6": 1, "F7": 1, "F8": 2, "F21": 1}.items():
        floors[name]["counts"]["syncs"] = count
    controls = {}
    for name, target in TARGETS.items():
        if target.absence_reason is None:
            controls[name] = observation(results.required_target_counts(target)) | {
                "mainRevision": MAIN_REVISION, "rawEvidence": "fixture", "dirty": False,
            }
    return floors, controls


def report(floors, controls, figures, *, sqlite_vectors="vec0", check_targets=False):
    return results.report(
        floors, controls, figures, TARGETS,
        sqlite_vectors=sqlite_vectors, check_targets=check_targets,
    )


class ResultsTest(unittest.TestCase):
    def test_all_spec_rows_appear_and_counts_are_rendered(self):
        floors, controls = fixture()
        results.validate_floors(floors, TARGETS)
        rows, misses = report(floors, controls, {})
        self.assertEqual(len(rows), 38)
        self.assertFalse(misses)
        self.assertIn("wireBytes=0", rows[0][7])
        self.assertIn("No counterpart", rows[-1][6])

    def test_new_target_requires_an_explicit_mapping(self):
        with tempfile.TemporaryDirectory() as directory:
            spec = Path(directory) / "targets.md"
            text = results.SPEC.read_text()
            spec.write_text(text.replace(
                "## Server targets",
                "| Unmapped target | Start to end | 1 ms | 2 ms |\n\n## Server targets",
            ))
            with self.assertRaisesRegex(ValueError, "Floor mappings missing.*Unmapped target"):
                results.targets(spec)

    def test_missing_live_plan_mapping_fails_even_for_known_mixed_kind_target(self):
        label = next(label for label, target in TARGETS.items() if target.category == "Mixed-kind targets")
        with tempfile.TemporaryDirectory() as directory:
            plan = Path(directory) / "plan.md"
            plan.write_text("\n".join(
                line for line in results.PLAN.read_text().splitlines() if f"| {label} |" not in line
            ))
            with self.assertRaisesRegex(ValueError, "Floor mappings missing"):
                results.targets(plan=plan)

    def test_missing_floor_evidence_fails_before_output(self):
        floors, _ = fixture()
        del floors["F15c"]
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "floors.json"
            path.write_text(json.dumps([record | {"floor": key} for key, record in floors.items()]))
            with contextlib.redirect_stdout(io.StringIO()) as report:
                with contextlib.redirect_stderr(io.StringIO()) as error:
                    self.assertEqual(results.main([
                        "--floor", str(path), "--expected-main-revision", MAIN_REVISION,
                    ]), 1)
            self.assertEqual(report.getvalue(), "")
            self.assertIn("T-TGT-1: Missing floors: F15c", error.getvalue())

    def test_counterpart_cannot_be_omitted_or_waived_where_one_exists(self):
        floors, controls = fixture()
        for category in ("End-to-end targets", "Server targets"):
            label = next(name for name in controls if TARGETS[name].category == category)
            waiver = {"noCounterpart": True, "reason": "fixture", "source": "fixture"}
            without_control = {name: value for name, value in controls.items() if name != label}
            for records in (without_control, controls | {label: waiver}):
                with self.subTest(category=category, waived=label in records):
                    with self.assertRaisesRegex(ValueError, "missing required control"):
                        report(floors, records, {})

    def test_listed_server_waiver_requires_a_sourced_reason(self):
        floors, controls = fixture()
        label = "Read a parked view that has not changed"
        rows, _ = report(floors, controls, {})
        row = next(row for row in rows if row[0] == label)
        self.assertIn("M0.3", row[6])
        controls[label] = {"noCounterpart": True, "reason": " ", "source": "M0.3"}
        with self.assertRaisesRegex(ValueError, "needs a reason and source"):
            report(floors, controls, {})

    def test_searched_field_writes_require_index_write_counts(self):
        floors, controls = fixture()
        writes = (
            "The same window of a maintained text search, after a commit that changes a searched field in a class the view reads",
            "One event that writes a searched field of about 200 words and the row's vector, through the durable commit",
        )
        for label in writes:
            with self.subTest(label=label):
                counts = results.required_target_counts(TARGETS[label])
                figure = observation(counts - {"indexEntriesWritten"})
                with self.assertRaisesRegex(ValueError, "engine: missing counts indexEntriesWritten"):
                    report(floors, controls, {label: figure})
                figure["counts"]["indexEntriesWritten"] = 1
                report(floors, controls, {label: figure})

    def test_durable_batch_requires_both_transactions_and_syncs(self):
        label = (
            "A burst of 100 concurrent events aimed at one pattern, until all are "
            "durably settled, with no commit rolled back for a conflict"
        )
        floors, controls = fixture()
        engine = observation(
            results.CONTROL_COUNTS | results.DURABLE_COUNTS | {"transactions"}
        )
        for source, record in (("control", controls[label]), ("engine", engine)):
            record["counts"].update(transactions=1, syncs=1)
            for missing in ("transactions", "syncs"):
                with self.subTest(source=source, missing=missing):
                    del record["counts"][missing]
                    with self.assertRaisesRegex(
                        ValueError, f"{source}: missing counts {missing}",
                    ):
                        report(floors, controls, {label: engine})
                    record["counts"][missing] = 1
        report(floors, controls, {label: engine})

    def test_publication_requires_controls_from_the_pinned_main_commit(self):
        floors, controls = fixture()
        with tempfile.TemporaryDirectory() as directory:
            floor_path = Path(directory) / "floors.json"
            control_path = Path(directory) / "controls.json"
            floor_path.write_text(json.dumps([
                record | {"floor": key, "revision": REVISION, "dirty": False}
                for key, record in floors.items()
            ]))
            args = ["--floor", str(floor_path), "--control", str(control_path)]
            for pin, recorded, known_commit, expected in (
                (None, MAIN_REVISION, True, "Publication requires --expected-main-revision"),
                ("0" * 40, "0" * 40, False, "Publication requires --expected-main-revision"),
                ("c" * 40, "c" * 40, False, "must name a local Git commit"),
                (MAIN_REVISION, "0" * 40, True, "invalid measurement mainRevision"),
                (MAIN_REVISION, "c" * 40, True, "differs from pinned main"),
                (MAIN_REVISION, MAIN_REVISION, True, None),
            ):
                with self.subTest(pin=pin, recorded=recorded):
                    control_path.write_text(json.dumps([
                        record | {"target": key, "mainRevision": recorded}
                        for key, record in controls.items()
                    ]))
                    pin_args = [] if pin is None else ["--expected-main-revision", pin]
                    commit = subprocess.CompletedProcess(
                        [], 0 if known_commit else 1, pin if known_commit else "",
                    )
                    with (
                        patch.object(results.subprocess, "run", return_value=commit),
                        patch.object(results.subprocess, "check_output",
                                     side_effect=[REVISION, ""]),
                        contextlib.redirect_stdout(io.StringIO()) as output,
                        contextlib.redirect_stderr(io.StringIO()) as error,
                    ):
                        self.assertEqual(results.main(args + pin_args), bool(expected))
                    if expected:
                        self.assertIn(expected, error.getvalue())
                        self.assertEqual(output.getvalue(), "")
                    else:
                        self.assertIn("Compiled row runtime results", output.getvalue())

    def test_publication_rejects_dirty_unstamped_and_stale_evidence(self):
        floors, controls = fixture()
        records = [
            record | {"floor": key, "revision": REVISION, "dirty": False}
            for key, record in floors.items()
        ]
        first = records[0].copy()
        with tempfile.TemporaryDirectory() as directory:
            floor_path = Path(directory) / "floors.json"
            control_path = Path(directory) / "controls.json"
            control_path.write_text(json.dumps([
                record | {"target": key} for key, record in controls.items()
            ]))
            args = ["--floor", str(floor_path), "--control", str(control_path),
                    "--expected-main-revision", MAIN_REVISION]
            commit = subprocess.CompletedProcess([], 0, MAIN_REVISION)
            for metadata, checkout_status, expected in (
                ({"dirty": True}, "", "clean-tree evidence"),
                ({"dirty": None}, "", "clean-tree evidence"),
                ({"revision": None}, "", "missing or invalid measurement revision"),
                ({"revision": "c" * 40}, "", "differs from checkout"),
                ({}, " M tracked-file", "requires a clean checkout"),
                ({}, "", None),
            ):
                with self.subTest(metadata=metadata, checkout_status=checkout_status):
                    records[0] = first | metadata
                    floor_path.write_text(json.dumps(records))
                    with (
                        patch.object(results.subprocess, "run", return_value=commit),
                        patch.object(results.subprocess, "check_output",
                                     side_effect=[REVISION, checkout_status]),
                        contextlib.redirect_stdout(io.StringIO()) as output,
                        contextlib.redirect_stderr(io.StringIO()) as error,
                    ):
                        self.assertEqual(results.main(args), bool(expected))
                    if expected:
                        self.assertIn(expected, error.getvalue())
                        self.assertEqual(output.getvalue(), "")
                    else:
                        self.assertIn("Compiled row runtime results", output.getvalue())
            records[0] = first | {"revision": None, "dirty": True}
            floor_path.write_text(json.dumps([records[0]]))
            with contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(results.main(["--smoke", "--floor", str(floor_path)]), 0)
            self.assertIn("unknown` (dirty or unverified)", output.getvalue())

    def test_both_disk_vector_backends_show_floor_misses_before_engine_measurement(self):
        floors, controls = fixture()
        for floor in ("F20", "F23"):
            floors[f"{floor}-100000-1000-classes"].update(
                samples=[41.0] * 280 + [101.0] * 20, medianMs=41.0, p95Ms=101.0,
            )
        results.validate_floors(floors, TARGETS)
        label = results.STORED_VECTOR_TARGET
        for backend, expected in (("vec0", "F20"), ("ordinary", "F23")):
            with self.subTest(backend=backend):
                rows, misses = report(floors, controls, {}, sqlite_vectors=backend)
                row = next(row for row in rows if row[0] == label)
                self.assertEqual(row[2], f"{expected}-100000-10-classes")
                self.assertIn("40 ms / 100 ms", row[1])
                self.assertIn("Pending engine measurement", row[-2])
                self.assertFalse(misses)
                for floor in ("F20", "F23"):
                    self.assertIn(f"{floor}-100000-10-classes =", row[4])
                    self.assertIn(f"{floor}-100000-1000-classes = 41 / 101 ms", row[4])
                    self.assertIn(f"Floor miss: {floor}-100000-1000-classes", row[-1])
                    self.assertNotIn(f"Floor miss: {floor}-100000-10-classes", row[-1])

    def test_missing_floor_and_control_counts_fail_separately(self):
        floors, controls = fixture()
        del floors["F8"]["counts"]["syncs"]
        with self.assertRaisesRegex(ValueError, "F8: missing counts syncs"):
            results.validate_floors(floors, TARGETS)
        floors, controls = fixture()
        del next(iter(controls.values()))["counts"]["wireBytes"]
        with self.assertRaisesRegex(ValueError, "control: missing counts wireBytes"):
            report(floors, controls, {})

    def test_vfs_sync_count_drift_fails(self):
        floors, _ = fixture()
        floors["F6"]["counts"]["syncs"] = {"min": 1, "max": 2}
        with self.assertRaisesRegex(ValueError, "F6: expected 1 sync"):
            results.validate_floors(floors, TARGETS)

    def test_a_legacy_counter_needs_a_nonempty_unavailability_reason(self):
        floors, controls = fixture()
        record = next(iter(controls.values()))
        record["counts"]["pagesRead"] = {"unavailable": "Legacy binding has no page probe"}
        report(floors, controls, {})
        record["counts"]["pagesRead"] = {"unavailable": ""}
        with self.assertRaisesRegex(ValueError, "invalid count pagesRead"):
            report(floors, controls, {})

    def test_gate_rejects_different_endpoints_and_marks_a_miss(self):
        floors, controls = fixture()
        label = next(iter(controls))
        figure = observation(results.CONTROL_COUNTS)
        figure["endpoint"] = "Different endpoint"
        with self.assertRaisesRegex(ValueError, "endpoints differ"):
            report(floors, controls, {label: figure})
        figure["endpoint"] = controls[label]["endpoint"]
        figure.update(samples=[501.0] * 300, medianMs=501.0, p95Ms=501.0)
        rows, _ = report(floors, controls, {label: figure})
        self.assertIn("Target miss", rows[0][-1])
        self.assertIn("Investigate", rows[0][-1])


class WasmSizeTest(unittest.TestCase):
    def test_report_only_warns_and_explicit_enforcement_fails_above_budget(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            script = path / "check-wasm-size.sh"
            script.write_bytes(Path(__file__).with_name(script.name).read_bytes())
            ceiling = path / "wasm-size-ceiling.txt"
            ceiling.write_text("1\n")
            artifact = path / "empty.wasm"
            artifact.write_bytes(b"\x00asm\x01\x00\x00\x00")

            def run(*flags, github_actions="false"):
                return subprocess.run(
                    ["bash", str(script), *flags, str(artifact)],
                    capture_output=True, text=True,
                    env=os.environ | {"GITHUB_ACTIONS": github_actions},
                )

            report_only = run()
            enforced = run("--enforce")
            self.assertEqual(report_only.returncode, 0)
            self.assertEqual(enforced.returncode, 1)
            self.assertRegex(report_only.stdout, r"CORE-17: \d+ of 1 gzip bytes")
            self.assertEqual(enforced.stdout, report_only.stdout)
            self.assertIn("warning: CORE-17", report_only.stderr)
            self.assertIn("error: CORE-17", enforced.stderr)
            self.assertIn("::warning::CORE-17", run(github_actions="true").stdout)
            ceiling.write_text("100\n")
            under_budget = run("--enforce")
            self.assertEqual(under_budget.returncode, 0)
            self.assertEqual(under_budget.stderr, "")


if __name__ == "__main__":
    unittest.main()
