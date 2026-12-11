import contextlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest


SPEC = importlib.util.spec_from_file_location("results", Path(__file__).with_name("results.py"))
results = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(results)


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
    floors = {name: observation(results.required_floor_counts(name)) for name in results.REQUIRED}
    for name, count in {"F6": 1, "F7": 1, "F8": 2, "F21": 1}.items():
        floors[name]["counts"]["syncs"] = count
    controls = {}
    for name, (category, _, _) in results.targets().items():
        if category in ("End-to-end targets", "Server targets"):
            controls[name] = observation(results.CONTROL_COUNTS) | {
                "mainRevision": "fixture", "rawEvidence": "fixture",
            }
    return floors, controls


class ResultsTest(unittest.TestCase):
    def test_all_spec_rows_appear_and_counts_are_rendered(self):
        floors, controls = fixture()
        results.validate_floors(floors)
        rows, misses = results.report(floors, controls, {}, sqlite_vectors="vec0", check_targets=False)
        self.assertEqual(len(rows), 38)
        self.assertFalse(misses)
        self.assertIn("wireBytes=0", rows[0][6])
        self.assertIn("No counterpart", rows[-1][5])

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

    def test_missing_floor_evidence_fails_before_output(self):
        floors, _ = fixture()
        del floors["F15c"]
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "floors.json"
            path.write_text(json.dumps([record | {"floor": key} for key, record in floors.items()]))
            with contextlib.redirect_stdout(io.StringIO()) as report:
                with contextlib.redirect_stderr(io.StringIO()) as error:
                    self.assertEqual(results.main(["--floor", str(path)]), 1)
            self.assertEqual(report.getvalue(), "")
            self.assertIn("T-TGT-1: Missing floors: F15c", error.getvalue())

    def test_counterpart_cannot_be_omitted_or_waived_for_end_to_end_rows(self):
        floors, controls = fixture()
        label = next(iter(controls))
        for missing in (None, {"noCounterpart": True, "reason": "fixture", "source": "fixture"}):
            with self.subTest(missing=missing):
                if missing is None:
                    del controls[label]
                else:
                    controls[label] = missing
                with self.assertRaisesRegex(ValueError, "missing .*control"):
                    results.report(floors, controls, {}, sqlite_vectors="vec0", check_targets=False)

    def test_missing_floor_and_control_counts_fail_separately(self):
        floors, controls = fixture()
        del floors["F8"]["counts"]["syncs"]
        with self.assertRaisesRegex(ValueError, "F8: missing counts syncs"):
            results.validate_floors(floors)
        floors, controls = fixture()
        del next(iter(controls.values()))["counts"]["wireBytes"]
        with self.assertRaisesRegex(ValueError, "control: missing counts wireBytes"):
            results.report(floors, controls, {}, sqlite_vectors="vec0", check_targets=False)

    def test_vfs_sync_count_drift_fails(self):
        floors, _ = fixture()
        floors["F6"]["counts"]["syncs"] = {"min": 1, "max": 2}
        with self.assertRaisesRegex(ValueError, "F6: expected 1 sync"):
            results.validate_floors(floors)

    def test_a_legacy_counter_needs_a_nonempty_unavailability_reason(self):
        floors, controls = fixture()
        record = next(iter(controls.values()))
        record["counts"]["pagesRead"] = {"unavailable": "Legacy binding has no page probe"}
        results.report(floors, controls, {}, sqlite_vectors="vec0", check_targets=False)
        record["counts"]["pagesRead"] = {"unavailable": ""}
        with self.assertRaisesRegex(ValueError, "invalid count pagesRead"):
            results.report(floors, controls, {}, sqlite_vectors="vec0", check_targets=False)

    def test_gate_rejects_different_endpoints_and_marks_a_miss(self):
        floors, controls = fixture()
        label = next(iter(controls))
        figure = observation(results.CONTROL_COUNTS)
        figure["endpoint"] = "Different endpoint"
        with self.assertRaisesRegex(ValueError, "endpoints differ"):
            results.report(floors, controls, {label: figure}, sqlite_vectors="vec0", check_targets=False)
        figure["endpoint"] = controls[label]["endpoint"]
        figure.update(samples=[501.0] * 300, medianMs=501.0, p95Ms=501.0)
        rows, _ = results.report(floors, controls, {label: figure}, sqlite_vectors="vec0", check_targets=False)
        self.assertIn("Target miss", rows[0][-1])
        self.assertIn("Investigate", rows[0][-1])


if __name__ == "__main__":
    unittest.main()
