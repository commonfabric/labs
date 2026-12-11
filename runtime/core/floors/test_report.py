"""Check which floor observations the reference report requires."""

from contextlib import redirect_stdout
import io
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import report


class FloorReportTest(unittest.TestCase):
    def test_missing_alternative_keeps_the_gate_open(self):
        required = {key for terms in report.TARGETS.values() for key, _ in terms}
        required.update(report.COMPANION_FLOORS)
        observations = {
            key: {"floor": key, "samples": [1] * 300, "count": 300,
                  "p95Ms": 1, "referenceQualified": True}
            for key in required
        }
        with TemporaryDirectory() as directory, patch.object(
            report, "read_control", return_value=("test control", True)
        ):
            directory = Path(directory)

            def render():
                (directory / "fixture-floors-local.jsonl").write_text(
                    "\n".join(json.dumps(row) for row in observations.values())
                )
                output = io.StringIO()
                with redirect_stdout(output):
                    complete = report.report(directory)
                return complete, output.getvalue()

            complete, output = render()
            self.assertTrue(complete)
            target = next(line for line in output.splitlines() if "through the vector index" in line)
            self.assertIn("F23-10-classes", target)
            observations["F20-1000-classes"]["referenceQualified"] = False
            self.assertFalse(render()[0])
            del observations["F20-1000-classes"]
            complete, output = render()
            self.assertFalse(complete)
            self.assertIn("F20-1000-classes | 0 | Missing", output)


if __name__ == "__main__":
    unittest.main()
