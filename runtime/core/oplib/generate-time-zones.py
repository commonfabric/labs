"""Generate the time zone table from a release of the IANA database.

Needs `zic`, which compiles the release's rules. `src/time_zone.rs` reads the
table and describes its columns.
"""

from datetime import date
import hashlib
import io
from pathlib import Path
import re
import struct
import subprocess
import tarfile
import tempfile
from urllib.request import urlopen

VERSION = "2026f"
DIGEST = "01b4a91cec5167ed48c11e8ab78f2048cead78ce94b0cafcad0ae8c5a3044d3d"
FILES = [
    "africa", "antarctica", "asia", "australasia", "europe", "northamerica",
    "southamerica", "etcetera", "backward",
]  # fmt: skip
DAY = 86400


def compiled():
    """Returns each zone's name with the bytes of its compiled file."""
    url = f"https://data.iana.org/time-zones/releases/tzdata{VERSION}.tar.gz"
    with urlopen(url) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != DIGEST:
        raise ValueError(url)
    with tempfile.TemporaryDirectory() as root:
        source, output = Path(root, "source"), Path(root, "output")
        source.mkdir()
        with tarfile.open(fileobj=io.BytesIO(data)) as archive:
            for name in FILES:
                (source / name).write_bytes(archive.extractfile(name).read())
        subprocess.run(["zic", "-b", "fat", "-d", output, *FILES], cwd=source, check=True)
        return {
            path.relative_to(output).as_posix(): path.read_bytes()
            for path in output.rglob("*")
            if path.is_file()
        }


def header(data, at):
    if data[at : at + 4] != b"TZif":
        raise ValueError("Not a compiled time zone")
    return struct.unpack(">6I", data[at + 20 : at + 44])


def transitions(data):
    """Returns the first offset, the changes of the offset, and the rule."""
    isut, isstd, leap, times, types, chars = header(data, 0)
    at = 44 + times * 5 + types * 6 + chars + leap * 8 + isstd + isut
    isut, isstd, leap, times, types, chars = header(data, at)
    if leap:
        raise ValueError("Leap seconds")
    at += 44
    instants = struct.unpack(f">{times}q", data[at : at + times * 8])
    at += times * 8
    kinds = data[at : at + times]
    at += times
    offsets = [struct.unpack(">i", data[at + n * 6 : at + n * 6 + 4])[0] for n in range(types)]
    at += types * 6 + chars + isstd + isut
    changes, previous = [], offsets[0]
    for instant, kind in zip(instants, kinds):
        if offsets[kind] != previous:
            changes.append((instant, offsets[kind]))
            previous = offsets[kind]
    yearly = rule(data[at:].decode().strip(), previous)
    return offsets[0], tuple(shortened(changes, yearly)), yearly


def shortened(changes, rule):
    """Drops the last changes, which run to 2037, as far as the rule gives them.
    The compact form of `zic` starts the rule too early where a zone took it up
    in the middle of a year, as Ojinaga did in 2022."""
    if not rule:
        return changes
    end = date.fromtimestamp(changes[-1][0]).year
    expected = [change for year in range(1900, end + 1) for change in yearly(rule, year)]
    if changes[-1] != expected[-1]:
        raise ValueError(rule)
    kept = len(changes)
    while kept > 1 and changes[kept - 2 :] == expected[kept - 2 - len(changes) :]:
        kept -= 1
    return changes[:kept]


def yearly(rule, year):
    """Returns the two changes that a rule gives in a year."""
    standard, added, *starts = rule
    changes = []
    for (month, week, weekday, time), before, after in (
        (starts[:4], standard, standard + added),
        (starts[4:], standard + added, standard),
    ):
        first = date(year, month, 1).toordinal()
        day = first + (weekday - first) % 7 + (week - 1) * 7
        if date.fromordinal(day).month != month:
            day -= 7
        instant = (day - date(1970, 1, 1).toordinal()) * DAY + time - before
        changes.append((instant, after))
    return sorted(changes)


def seconds(text):
    sign = -1 if text.startswith("-") else 1
    parts = [int(part) for part in text.lstrip("+-").split(":")]
    return sign * sum(part * unit for part, unit in zip(parts, (3600, 60, 1)))


def rule(text, last):
    """Reads the POSIX rule for times after the last change. Returns nothing if
    the offset then stays, and otherwise the standard offset, the added time,
    and the month, week, weekday and second of the day of both changes."""
    name = r"(?:<[^>]+>|[A-Za-z]+)"
    clock = r"[+-]?\d+(?::\d+)*"
    match = re.fullmatch(f"{name}({clock})(?:{name}({clock})?,(.+),(.+))?", text)
    standard = -seconds(match[1])
    if match[3] is None:
        if standard != last:
            raise ValueError(text)
        return ()
    summer = -seconds(match[2]) if match[2] else standard + 3600
    fields = [standard, summer - standard]
    for change in (match[3], match[4]):
        date, _, time = change.partition("/")
        month, week, weekday = map(int, re.fullmatch(r"M(\d+)\.(\d)\.(\d)", date).groups())
        fields += [month, week, weekday, seconds(time) if time else 7200]
    return tuple(fields)


def varint(value):
    """Encodes an integer with its sign in the lowest bit."""
    value = value * 2 if value >= 0 else -value * 2 - 1
    encoded = bytearray()
    while value >= 128:
        encoded.append(value & 127 | 128)
        value >>= 7
    encoded.append(value)
    return bytes(encoded)


def duration(value):
    """Encodes seconds, which are quarters of an hour except in old data."""
    quarters, rest = divmod(value, 900)
    return varint(value * 2 + 1 if rest else quarters * 2)


def main():
    zones = {name: transitions(data) for name, data in compiled().items()}
    distinct = list(dict.fromkeys(zones[name] for name in sorted(zones)))
    rules = list(dict.fromkeys(rule for _, _, rule in distinct))

    # One column per kind of value, because like values compress together.
    counts, uses, offsets, days, times = (bytearray() for _ in range(5))
    for first, changes, rule in distinct:
        counts += varint(len(changes))
        uses += varint(rules.index(rule))
        offsets += duration(first)
        previous, last = first, 0
        for instant, offset in changes:
            # Clocks change at the same local time in most years.
            day, time = divmod(instant + previous, DAY)
            days += varint(day - last)
            times += duration(time)
            offsets += duration(offset - previous)
            previous, last = offset, day

    # Names are sorted without regard to case. Each is written as the length
    # of the beginning it shares with the one before, and the rest.
    shared, rest, indexes, before = bytearray(), bytearray(), bytearray(), ""
    for name in sorted(zones, key=str.lower):
        length = 0
        while length < min(len(name), len(before)) and name[length] == before[length]:
            length += 1
        shared.append(length)
        rest += name[length:].encode() + b"\n"
        indexes += varint(distinct.index(zones[name]))
        before = name

    encoded = bytearray()
    for rule in rules:
        encoded += varint(len(rule)) + b"".join(map(varint, rule))
    columns = [counts, uses, offsets, days, times, shared, rest, indexes, encoded]
    sizes = struct.pack(f"<{len(columns)}I", *map(len, columns))
    data = sizes + b"".join(columns)
    Path(__file__).with_name("time-zones.bin").write_bytes(data)
    print(f"{VERSION}: {len(zones)} names, {len(distinct)} zones, {len(data)} bytes")


if __name__ == "__main__":
    main()
