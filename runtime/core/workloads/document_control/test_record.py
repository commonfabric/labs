"""Exercise the failure paths of the Gate A report on the archived evidence."""

import unittest
from copy import deepcopy

from document_control import record


class RecordTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = {name: record.lines(record.HERE.parent / name / "figures.release.jsonl")
                    for name in record.GROUPS}

    def test_pairing_and_sample_counts(self):
        record.validate(self.data)
        for field in ("events_checked", "authorization_decisions", "syncs", "full_syncs", "samples"):
            with self.subTest(field=field):
                other = deepcopy(self.data)
                other["home"][1][field] += 1
                with self.assertRaises(ValueError):
                    record.validate(other)

    def test_missing_duplicate_or_cross_build(self):
        for change in ("missing", "duplicate", "build"):
            with self.subTest(change=change):
                other = deepcopy(self.data)
                group = other["mixed"]
                if change == "missing":
                    del group[-2:]
                elif change == "duplicate":
                    group.append(group[-1])
                else:
                    group[0]["sha256"] = "other"
                with self.assertRaises(ValueError):
                    record.validate(other)

    def test_work_increases(self):
        for workload, op, field in [
            ("board", "wake", "plans_loaded"),
            ("list", "window", "plan_evaluations"),
            ("board", "edit", "plan_evaluations"),
            ("fabrichat", "cold_open", "rows_read"),
            ("fabrichat", "send", "rows_read"),
        ]:
            with self.subTest(workload=workload, op=op, field=field):
                other = deepcopy(self.data)
                data = other["fabrichat" if workload == "fabrichat" else "mixed"]
                row = next(r for r in data[1:]
                           if r["workload"] == workload and r["operation"] == op
                           and r["size"] == 10000 and r["arm"] == "rows"
                           and (workload == "fabrichat" or r["plans"] == 10000))
                row[field] += 1
                with self.assertRaises(ValueError):
                    record.validate(other)

    def test_ratio_direction_and_clock_resolution(self):
        pair = {"rows": {"median_ms": 0, "p95_ms": 2},
                "documents": {"median_ms": 2, "p95_ms": 1}}
        self.assertEqual(record.ratios(pair), "— / 0.500×")


if __name__ == "__main__":
    unittest.main()
