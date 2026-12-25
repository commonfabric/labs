"""Prints the waiting times of versions.sh. Usage: versions.py OUT_DIR NAME..."""
import pathlib
import sys
from statistics import median

out, names = pathlib.Path(sys.argv[1]), sys.argv[2:]
METRICS = {
    "commit": "the act itself",
    "longest": "longest wait of a writer",
    "all": "until the last rule has run",
}
for place, title in (("disk", "on the disk"), ("shm", "in memory")):
    values = {}
    for name in names:
        for log in sorted(out.glob(f"{place}-{name}-*.log")):
            for line in log.read_text().splitlines():
                if "PROBE " not in line:
                    continue
                head, *parts = line[line.index("PROBE ") + 6:].split(" | ")
                spaces = int(head.split()[1])
                for part in parts:
                    metric, _, rest = part.partition(" ")
                    if metric in METRICS:
                        values.setdefault((spaces, metric, name), []).extend(
                            float(v) for v in rest.split())
    print(f"\nStores {title}, milliseconds: middle / 95% / slowest (values)\n")
    print("| Spaces | Time | " + " | ".join(names) + " |")
    print("| ---: | --- |" + " ---: |" * len(names))
    for spaces in sorted({key[0] for key in values}):
        for metric, text in METRICS.items():
            cells = []
            for name in names:
                v = sorted(values.get((spaces, metric, name), []))
                cells.append(f"{median(v):.1f} / {v[int(len(v) * 0.95)]:.1f} / {v[-1]:.1f} ({len(v)})"
                             if v else "none")
            print(f"| {spaces} | {text} | " + " | ".join(cells) + " |")
