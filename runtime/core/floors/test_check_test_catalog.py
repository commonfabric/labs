import contextlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest


SOURCE = Path(__file__).resolve().parents[1] / "check-test-catalog.py"
SPEC = importlib.util.spec_from_file_location("check_test_catalog", SOURCE)
checker = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(checker)


class CatalogTest(unittest.TestCase):
    def test_unassigned_test_fails_until_its_package_names_it(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            spec = root / "docs/specs/compiled-row-runtime"
            plan = root / "docs/history/plans/compiled-row-runtime"
            spec.mkdir(parents=True)
            plan.mkdir(parents=True)
            (spec / "14-verification.md").write_text(
                "## Catalog\n\n"
                "| [Scenario](01-scenario.md#tests) | `T-EXAMPLE-1` to `T-EXAMPLE-1` | 1 | M0 |\n\n"
                "There are 1 tests in all.\n",
                encoding="utf-8",
            )
            (spec / "01-scenario.md").write_text("## Tests\n\n- **T-EXAMPLE-1.**\n")
            (plan / "execution.md").write_text(
                "## Tests a work package does not name\n\n"
                "| Test | Written in |\n| --- | --- |\n",
            )
            (plan / "language-lane.md").touch()
            package = plan / "m0-example.md"
            package.write_text("### M0.1 A package\n")
            with contextlib.redirect_stderr(io.StringIO()) as diagnostics:
                self.assertEqual(checker.main(root), 1)
            self.assertIn("Test has no work package: T-EXAMPLE-1", diagnostics.getvalue())
            supplement = root / "runtime/core/floors/catalog-assignments.txt"
            supplement.parent.mkdir(parents=True)
            supplement.write_text("T-EXAMPLE-1 M0.1\n")
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(checker.main(root), 0)
            supplement.unlink()
            unscheduled = root / "runtime/core/floors/catalog-unscheduled.txt"
            unscheduled.write_text("T-EXAMPLE-1\n")
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(checker.main(root), 0)
            supplement.write_text("T-EXAMPLE-1 M0.1\n")
            with contextlib.redirect_stderr(io.StringIO()) as diagnostics:
                self.assertEqual(checker.main(root), 1)
            self.assertIn(
                "Unscheduled test has a work package: T-EXAMPLE-1", diagnostics.getvalue()
            )
            supplement.unlink()
            unscheduled.write_text("T-EXAMPLE-2\n")
            with contextlib.redirect_stderr(io.StringIO()) as diagnostics:
                self.assertEqual(checker.main(root), 1)
            self.assertIn(
                "Unscheduled test is not in the catalog: T-EXAMPLE-2", diagnostics.getvalue()
            )
            unscheduled.unlink()
            verification = spec / "14-verification.md"
            catalog = verification.read_text()
            verification.write_text(catalog + "\n### N.1 Native host\n\n- **Tests.** T-EXAMPLE-1.\n")
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(checker.main(root), 0)
            verification.write_text(catalog)
            package.write_text("### M0.1 A package\n\n- **Tests.** T-EXAMPLE-1.\n")
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(checker.main(root), 0)
