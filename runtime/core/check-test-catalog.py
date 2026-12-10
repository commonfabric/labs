"""Check the compiled row runtime test catalog and work-package assignments."""

import re
import sys
from collections import Counter
from pathlib import Path

TEST_ID = r"T-[A-Z]+-[0-9]+"
PACKAGE_ID = r"(?:M[0-9]+|L)\.[1-9][0-9]*"
TEST_RANGE = re.compile(rf"\b({TEST_ID})\b(?:\s+to\s+((?:T-|[0-9])\S*))?")
PACKAGE_HEADING = re.compile(rf"^### ({PACKAGE_ID}) .+$", re.MULTILINE)
MARKDOWN_TEST_ID = rf"(?:{TEST_ID}|`{TEST_ID}`)"
ASSIGNMENT_TEST = rf"{MARKDOWN_TEST_ID}(?: to {MARKDOWN_TEST_ID})?"
ASSIGNMENT_TESTS = re.compile(rf"{ASSIGNMENT_TEST}(?:,\s+{ASSIGNMENT_TEST})*")
ASSIGNMENT_OWNERS = re.compile(rf"{PACKAGE_ID}(?:,\s+{PACKAGE_ID})*")
OWNERSHIP_FIELD = re.compile(
    r"^- (?:\[[ xX]\] )?\*\*(?:Goal|Tests(?: to write(?: first)?)?)\.\*\*"
)


def section(markdown, heading):
    """Return one named level-two section, requiring a unique heading."""
    parts = re.split(r"^## (.+)$", markdown, flags=re.MULTILINE)
    matches = [body for name, body in zip(parts[1::2], parts[2::2]) if name == heading]
    if len(matches) != 1:
        raise ValueError(f"Expected exactly one '## {heading}' section")
    return matches[0]


def test_ids(markdown):
    """Expand full test identifiers and inclusive ranges in Markdown prose."""
    for start, end in TEST_RANGE.findall(markdown.replace("`", "")):
        if not end:
            yield start
            continue
        endpoint = re.match(rf"({TEST_ID})\b", end)
        if not endpoint:
            raise ValueError(f"Expected a full test ID after {start} to")
        prefix, first = start.rsplit("-", 1)
        end_prefix, last = endpoint[1].rsplit("-", 1)
        if (
            prefix != end_prefix
            or first.startswith("0")
            or last.startswith("0")
            or int(first) > int(last)
        ):
            raise ValueError(f"Invalid test range {start} to {end}")
        for number in range(int(first), int(last) + 1):
            yield f"{prefix}-{number}"


def catalog_tests(spec_dir, errors):
    """Read every catalog row and check its linked module's test definitions."""
    verification = spec_dir / "14-verification.md"
    catalog = section(verification.read_text(encoding="utf-8"), "Catalog")
    modules = set()
    catalog_ids = set()
    module_texts = {}

    for line in catalog.splitlines():
        if not line.startswith("| ["):
            continue
        row = re.fullmatch(
            rf"\| \[.+\]\(([0-9]{{2}}-[a-z-]+\.md)#tests\) "
            rf"\| `({TEST_ID})` to `({TEST_ID})` \| ([0-9]+) \| .+ \|",
            line,
        )
        if not row:
            errors.append(f"Invalid catalog row: {line}")
            continue
        filename, start, end, count = row.groups()
        expected = set(test_ids(f"{start} to {end}"))
        if filename in modules or catalog_ids & expected:
            errors.append(f"Catalog repeats a module or test ID in {filename}")
        if not start.endswith("-1") or len(expected) != int(count):
            errors.append(f"Catalog numbering or count is incorrect in {filename}")
        modules.add(filename)
        catalog_ids.update(expected)

        markdown = (spec_dir / filename).read_text(encoding="utf-8")
        module_texts[filename] = markdown
        declared = Counter(
            re.findall(rf"^- \*\*({TEST_ID})\b", section(markdown, "Tests"), re.MULTILINE)
        )
        for test, occurrences in sorted(declared.items()):
            if occurrences > 1:
                errors.append(f"{filename}: duplicate definition of {test}")
            if test not in expected:
                errors.append(f"{filename}: {test} is outside its catalog range")
        for test in sorted(expected - declared.keys()):
            errors.append(f"{filename}: missing definition of {test}")

    numbered_modules = {
        path.name
        for path in spec_dir.glob("[0-9][0-9]-*.md")
        if re.search(r"^## Tests$", path.read_text(encoding="utf-8"), re.MULTILINE)
    }
    errors.extend(f"Catalog omits {name}" for name in sorted(numbered_modules - modules))

    for filename, markdown in module_texts.items():
        references = set(re.findall(rf"\b{TEST_ID}\b", markdown))
        for test in sorted(references - catalog_ids):
            errors.append(f"{filename}: unknown test ID {test}")

    total = re.search(r"^There are ([0-9]+) tests in all\.", catalog, re.MULTILINE)
    if not total or int(total[1]) != len(catalog_ids):
        errors.append(f"Catalog total must match its {len(catalog_ids)} test IDs")

    return catalog_ids


def assigned_tests(plan_dir, errors):
    """Gather test ownership fields and the fallback assignment table."""
    assignments = set()
    packages = set()
    sources = [*plan_dir.glob("m[0-9]*.md"), plan_dir / "language-lane.md"]
    for source in sorted(sources):
        text = source.read_text(encoding="utf-8")
        for match in PACKAGE_HEADING.finditer(text):
            package = match[1]
            if package in packages:
                errors.append(f"Duplicate work package {package}")
            packages.add(package)
            body = re.split(
                r"^#{1,3} ", text[match.end():], maxsplit=1, flags=re.MULTILINE
            )[0]
            for field in re.split(r"(?=^- )", body, flags=re.MULTILINE):
                if OWNERSHIP_FIELD.match(field):
                    assignments.update(test_ids(field))

    execution = (plan_dir / "execution.md").read_text(encoding="utf-8")
    fallback = section(execution, "Tests a work package does not name")
    for line in fallback.splitlines():
        if not line.startswith("|") or line in (
            "| Test | Work packages | Notes |",
            "| --- | --- | --- |",
        ):
            continue
        row = re.fullmatch(r"\|([^|]+)\|([^|]+)\|([^|]*)\|", line)
        if not row:
            errors.append(f"Invalid assignment row: {line}")
            continue
        tests, owners, notes = (field.strip() for field in row.groups())
        if not ASSIGNMENT_TESTS.fullmatch(tests):
            errors.append(f"Invalid test IDs in assignment: {tests}")
            continue
        ids = set(test_ids(tests))
        if (
            owners == "Deferred"
            and ids == {"T-CORE-14"}
            and notes.startswith("The package that first adds a compiled function.")
        ):
            assignments.update(ids)
            continue
        if not ASSIGNMENT_OWNERS.fullmatch(owners):
            errors.append(f"Invalid work packages in assignment of {tests}: {owners}")
            continue
        named_packages = {owner.strip() for owner in owners.split(",")}
        invalid_packages = named_packages - packages
        if invalid_packages:
            unknown = ", ".join(sorted(invalid_packages))
            errors.append(f"Unknown work packages in assignment of {tests}: {unknown}")
            continue
        assignments.update(ids)

    return assignments


def main():
    """Exit unsuccessfully with diagnostics if either side omits a test."""
    root = Path(__file__).resolve().parents[2]
    errors = []
    try:
        catalog = catalog_tests(root / "docs/specs/compiled-row-runtime", errors)
        assignments = assigned_tests(root / "docs/plans/compiled-row-runtime", errors)
    except (OSError, ValueError) as error:
        errors.append(str(error))
    else:
        errors.extend(f"Unknown test in plan: {test}" for test in sorted(assignments - catalog))
        errors.extend(f"Test has no work package: {test}" for test in sorted(catalog - assignments))

    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print(f"All {len(catalog)} catalog tests match their modules and have work packages.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
