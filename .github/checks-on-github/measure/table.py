"""Prints the table of the waiting times. Usage: table.py OUT_DIR ROUNDS"""
import pathlib, re, sys
from statistics import median

out, rounds = pathlib.Path(sys.argv[1]), int(sys.argv[2])
METRICS = {
    "commit": "the act itself",
    "next": "next writer in the board",
    "longest": "longest wait of a writer in the board",
    "watching": "writer in a watching space",
    "all": "until the last rule has run",
}
NAMES = ("main", "change")
values, sent, cpu = {}, {}, {}
for name in NAMES:
    for r in range(1, rounds + 1):
        for line in (out / f"{name}-{r}.log").read_text().splitlines():
            if "PROBE " not in line:
                continue
            head, *parts = line[line.index("PROBE ") + 6:].split(" | ")
            case, count = head.split()
            for part in parts:
                metric, _, rest = part.partition(" ")
                if metric in METRICS:
                    key = (case, int(count), metric, name)
                    values.setdefault(key, []).append([float(v) for v in rest.split()])
                elif metric == "sent":
                    sent.setdefault((case, int(count), name), []).append(rest)
        cpu.setdefault(name, []).append(
            sum(map(float, re.search(r"CPU (\S+) (\S+)", (out / f"{name}-{r}.time").read_text()).groups())))

cases = sorted({k[:2] for k in values}, key=lambda k: (k[1] != 0, k[0], k[1]))
print("Milliseconds, middle value / slowest value over all rounds.\n")
print("| Case | Spaces | Time | main | change |")
print("| --- | ---: | --- | ---: | ---: |")
for case, count in cases:
    for metric, title in METRICS.items():
        if metric == "watching" and count == 0:
            continue
        cells = []
        for name in NAMES:
            runs = values[(case, count, metric, name)]
            assert len(runs) == rounds, (case, count, metric, name, len(runs))
            flat = [v for run in runs for v in run]
            cells.append(f"{median(flat):.1f} / {max(flat):.1f}")
        print(f"| {case} | {count} | {title} | {cells[0]} | {cells[1]} |")
print("\nProcessor time of a whole round in seconds: " + "; ".join(
    f"{n} " + ", ".join(f"{v:.0f}" for v in cpu[n]) for n in NAMES))
print("\nMiddle value of each round, to find a disturbed one:\n")
for case, count in cases:
    for metric in ("commit", "all"):
        for name in NAMES:
            runs = [median(r) for r in values[(case, count, metric, name)]]
            mark = "  <- differs by more than half" if max(runs) > 1.5 * min(runs) + 1 else ""
            print(f"- {case} {count} {metric} {name}: " + ", ".join(f"{v:.1f}" for v in runs) + mark)
print("\nEvents that each watching space recorded (fewest, most) and frames that the pages got:\n")
for (case, count, name), rows in sorted(sent.items()):
    print(f"- {case} {count} {name}: " + "; ".join(rows))
