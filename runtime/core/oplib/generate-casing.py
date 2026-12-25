"""Generate casing.json from the pinned Unicode database. See base/pattern-language/UNICODE-LICENSE.txt."""

import hashlib
import json
from pathlib import Path
from urllib.request import urlopen

VERSION = "18.0.0"
FILES = {
    "UnicodeData": "0736451de439ae7baf1425136617da495e09ee5afbe6e394374db7009ea08950",
    "SpecialCasing": "8538dea57c184f1ef3783885ea79677b10f6efa06423717157e63712f14d1ad2",
    "DerivedCoreProperties": "09c928886a178fcafd93c29e4bd59073a058e5a100b716d425cb563ab50f68c9",
}


def rows(name):
    """Yield the semicolon-separated fields of each data line of a source file."""
    with urlopen(f"https://www.unicode.org/Public/{VERSION}/ucd/{name}.txt") as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != FILES[name]:
        raise ValueError(name)
    for line in data.decode().splitlines():
        row = line.partition("#")[0].strip()
        if row:
            yield [field.strip() for field in row.split(";")]


def text(points):
    return "".join(chr(int(point, 16)) for point in points.split())


def main():
    # Default full case mappings: the unconditional special casings, and
    # otherwise the simple mappings. Language-specific and contextual
    # special casings do not apply. Final sigma has its own context table.
    upper, lower = {}, {}
    for fields in rows("UnicodeData"):
        point = int(fields[0], 16)
        if fields[12]:
            upper[point] = text(fields[12])
        if fields[13]:
            lower[point] = text(fields[13])
    for fields in rows("SpecialCasing"):
        if len(fields) > 4 and fields[4]:
            continue
        point = int(fields[0], 16)
        for mapping, value in ((lower, fields[1]), (upper, fields[3])):
            if text(value) == chr(point):
                mapping.pop(point, None)
            else:
                mapping[point] = text(value)

    # A case-ignorable scalar passes the preceding letter's context through
    # (2), even where it is also cased. Otherwise a cased scalar supplies
    # its own context (1). That is how Deno and Rust's standard library read
    # the Final_Sigma condition: "\u02b0\u03a3" lowercases to a final-form
    # sigma under neither, though the condition's regular expression allows it.
    properties = {"Cased": set(), "Case_Ignorable": set()}
    for fields in rows("DerivedCoreProperties"):
        if fields[1] in properties:
            first, _, last = fields[0].partition("..")
            properties[fields[1]].update(range(int(first, 16), int(last or first, 16) + 1))
    contexts = []
    for point in range(0x110000):
        value = 2 if point in properties["Case_Ignorable"] else int(point in properties["Cased"])
        if not contexts or contexts[-1][1] != value:
            contexts.append([point, value])

    data = {
        "version": VERSION,
        "upper": {str(point): value for point, value in sorted(upper.items())},
        "lower": {str(point): value for point, value in sorted(lower.items())},
        "contexts": contexts,
    }
    output = Path(__file__).with_name("casing.json")
    with output.open("w", encoding="utf-8") as file:
        json.dump(data, file, ensure_ascii=False, indent=2)
        file.write("\n")


if __name__ == "__main__":
    main()
