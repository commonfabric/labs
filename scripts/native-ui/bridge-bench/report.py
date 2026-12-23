"""Checks a complete T-CLIENT-33 CSV and summarizes its latency envelope."""

import argparse
import csv
import itertools
import math
import statistics
import sys


def summarize(stream, smoke):
    """Rejects incomplete runs and groups the worst case for each sender."""
    views = [1] if smoke else [1, 4, 16]
    sizes = [64, 1048576] if smoke else [4**i for i in range(3, 11)]
    conditions = list(itertools.product(["idle", "busy"], [60, 120], ["page", "native"]))
    cases = set(itertools.product(conditions, views, sizes))
    slow = []
    groups = {key: [] for key in conditions}
    payloads = {size: [] for size in sizes}
    for row in csv.DictReader(stream):
        key = (row["load"], int(row["target_hz"]), row["origin"])
        case = (key, int(row["views"]), int(row["bytes"]))
        if case not in cases:
            raise ValueError(f"Unexpected or duplicate case {case}")
        cases.remove(case)
        n = int(row["samples"])
        actual = float(row["actual_hz"])
        median = float(row["median_ms"])
        p95 = float(row["p95_ms"])
        maximum = float(row["max_ms"])
        missed = int(row["over_frame"])
        if (
            n != (4 if smoke else 60)
            or not 1 <= int(row["peak"]) <= min(n, 8)
            or not 0 < actual < math.inf
            or not 0 <= median <= p95 <= maximum < math.inf
            or not 0 <= missed <= n
            or bool(missed) != (maximum > 1000 / key[1])
            or (p95 > 1000 / key[1]) != (missed > n - math.ceil(n * 0.95))
        ):
            raise ValueError(f"Invalid measurement {row}")
        if actual < 0.95 * key[1]:
            slow.append((actual / key[1], case, actual))
        groups[key].append((actual, median, p95, maximum, missed))
        payloads[case[2]].append((p95, actual < 0.95 * key[1], missed))
    if cases:
        raise ValueError(f"Missing {len(cases)} cases, including {next(iter(cases))}")
    if slow:
        _, ((load, hz, origin), count, size), actual = min(slow)
        print(f"Warning: {len(slow)} cases ran below 95% of the requested rate. "
              f"Slowest was {actual:.2f}/{hz} Hz ({origin}, {load}, "
              f"{count} views, {size} bytes). Inspect actual_hz before comparing p95.",
              file=sys.stderr)
    print("load Hz sender min_Hz max_median_ms max_p95_ms max_ms missed")
    for key, results in groups.items():
        actual, median, p95, maximum, missed = zip(*results)
        print(*key, *(f"{x:.2f}" for x in (min(actual), max(median), max(p95), max(maximum))),
              sum(missed))
    print("bytes cases median_of_p95_ms max_p95_ms below_95pct missed")
    for size, results in payloads.items():
        p95, below, missed = zip(*results)
        print(size, len(results), f"{statistics.median(p95):.2f}", f"{max(p95):.2f}",
              sum(below), sum(missed))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", type=argparse.FileType("r"))
    parser.add_argument("--smoke", action="store_true")
    options = parser.parse_args()
    summarize(options.results, options.smoke)
