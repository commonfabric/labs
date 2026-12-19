"""Generate deterministic search tables from the pinned Unicode database."""

import json
from pathlib import Path
from urllib.request import urlopen

VERSION = "17.0.0"
SOURCE = f"https://www.unicode.org/Public/{VERSION}/ucd/"
SINGLE_CHARACTER = {"Han", "Hiragana", "Katakana", "Thai", "Lao", "Khmer", "Myanmar"}


def lines(name):
    """Yield uncommented, semicolon-delimited rows from a source table."""
    with urlopen(SOURCE + name) as response:
        for raw in response:
            row = raw.decode("utf-8").partition("#")[0].strip()
            if row:
                yield [part.strip() for part in row.split(";")]


def character_range(value):
    """Return the inclusive bounds of one UCD script range."""
    first, _, last = value.partition("..")
    return int(first, 16), int(last or first, 16)


def flatten_ranges(ranges):
    """Coalesce neighboring inclusive intervals into one sorted bounds array."""
    results = []
    for first, last in sorted(ranges):
        if results and first <= results[-1] + 1:
            results[-1] = max(last, results[-1])
        else:
            results.extend([first, last])
    return results


def characters(code_points):
    """Build a string from hexadecimal code points separated by spaces."""
    return "".join(chr(int(part, 16)) for part in code_points.split())


def main():
    """Compile the categories, canonical decompositions, and folding map."""
    combining = []
    decompositions = {}
    categories = {"L": [], "N": [], "M": []}
    for row in lines("UnicodeData.txt"):
        code, name, category, ccc, _, decomposition, *_ = row
        point = int(code, 16)
        category_group = category[0]
        # Normalization can skip canonical ordering after removing every mark.
        if ccc != "0" and category_group != "M":
            raise ValueError(f"Canonical ordering includes a non-mark at {code}")
        if ccc != "0":
            if combining and combining[-1][1] + 1 == point and combining[-1][2] == int(ccc):
                combining[-1][1] = point
            else:
                combining.append([point, point, int(ccc)])
        if category_group in categories:
            if name.endswith(", First>"):
                range_start = point
                continue
            first = range_start if name.endswith(", Last>") else point
            categories[category_group].append((first, point))
        if decomposition and not decomposition.startswith("<"):
            decompositions[point] = characters(decomposition)

    folding = {
        int(code, 16): characters(mapping)
        for code, status, mapping, *_ in lines("CaseFolding.txt")
        if status in {"C", "F"}
    }
    scripts = list(lines("Scripts.txt"))
    separated = [
        character_range(value)
        for value, script in scripts
        if script in SINGLE_CHARACTER
    ]
    removable = [
        character_range(value)
        for value, script in scripts
        if script in {"Latin", "Greek", "Cyrillic"}
    ]

    def intersection(category, ranges):
        return flatten_ranges(
            (max(a, c), min(b, d))
            for a, b in categories[category]
            for c, d in ranges
            if a <= d and b >= c
        )

    data = {
        "combiningClasses": combining,
        "lettersWithRemovableMarks": intersection("L", removable),
        "numbersInSingleCharacterScripts": intersection("N", separated),
        "version": VERSION,
        "lettersAndNumbers": flatten_ranges(categories["L"] + categories["N"]),
        "marks": flatten_ranges(categories["M"]),
        "singleCharacterScripts": flatten_ranges(separated),
        "decompositions": decompositions,
        "caseFold": folding,
    }
    output = Path(__file__).resolve().parents[1] / "src/unicode-data.json"
    with output.open("w", encoding="utf-8") as file:
        json.dump(data, file, indent=2, sort_keys=True)
        file.write("\n")


if __name__ == "__main__":
    main()
