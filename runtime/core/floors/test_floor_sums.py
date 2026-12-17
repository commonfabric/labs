import importlib.util
from pathlib import Path
import unittest


SPEC = importlib.util.spec_from_file_location("results", Path(__file__).resolve().parents[1] / "results.py")
results = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(results)


class FloorSumsTest(unittest.TestCase):
    def test_live_interaction_and_wave_equations(self):
        targets = results.live_targets()
        expected = {
            "Reviewed action, durable confirmation": "F16-browser + F38 + F41 + F5-native + F8",
            "Reviewed action, second viewer": "F16-browser + F38 + F41 + F5-native + F8 + F15",
            "High-frequency burst edit, pending reflection": "F16-browser + F39 + F5-native + F15",
            "High-frequency burst edit, pending reflection on loopback": "F39 + F5-native + F28 + F15",
            "Unsealed burst edit, revert on a second viewer": "0.5 × F16-browser + F43 + F15",
            "One discrete signed event": "F38 + F5-native",
            "The same non-reviewed signed event": "F38 + F5-native + F6",
            "One reviewed gesture": "F38 + F41 + F5-native + F8",
            "One high-frequency micro-frame": "F39 + F5-native",
            "A batch seal": "F38 + F26 + F6",
            "Revert of an unsealed": "F43",
            "Read a mounted wish": "F11",
            "Hot one-hop": "F5-native + F40-swap",
            "Hot three-hop": "F40",
            "Hot fan-out": "F13",
            "Hot cross-space": "F4 + F40",
            "Cold three-hop chain wake": "F9-parallel-3 + F12 + 2 × F7-51",
            "Cold three-hop chain read": "F9-parallel-3 + F12",
            "The same when the remote spaces": "F16-servers + F9-parallel-20",
        }
        for prefix, equation in expected.items():
            with self.subTest(prefix=prefix):
                label = prefix if prefix in targets else next(key for key in targets if key.startswith(prefix))
                target = targets[label]
                self.assertEqual(results.equation(target.floor), equation)
                if prefix.startswith("High-frequency"):
                    self.assertEqual(results.equation(target.note_floor), equation.replace("F15", "F27-remote"))

    def test_bounds_report_totals_and_per_class_growth_without_timing(self):
        targets = {key: target for key, target in results.live_targets().items()
                   if target.category == results.BOUNDS}
        label, = [key for key in targets if key.startswith("Server memory")]
        record = {
            "count": 1, "arenaBytes": 8192, "residentBytes": 0, "naiveCheck": True,
            "counts": {"viewerClasses": 16, "sharedRows": 10000, "windowRows": 50, "bindings": 2},
            "scope": "Test board", "endpoint": "Subscribers retained", "hardware": "Test machine",
        }
        for invalid in ({"medianMs": 0}, {"residentBytes": -1}, {"count": 300},
                        {"counts": record["counts"] | {"viewerClasses": 15}}):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                results.validate_floors({"F42": record | invalid}, targets, complete=False)
        for extra in (0, 1):
            figure = record | {"residentBytes": 16 * 65536 + extra, "referenceQualified": True}
            rows, misses = results.report({"F42": record}, {}, {label: figure}, targets,
                                          sqlite_vectors="vec0", check_targets=True)
            self.assertEqual(misses, [label] if extra else [])
            self.assertEqual(len(rows), 4)
            for row in rows:
                self.assertIn("T-TGT-15", " ".join(row))
                if row[0] == label:
                    self.assertIn("512 B/class", row[3])
                    self.assertIn("0 B total", row[3])
                else:
                    self.assertEqual(row[2], "None (TGT-18)")
