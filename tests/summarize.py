"""Print descriptive statistics for one clean capture directory."""
import csv
import math
from pathlib import Path
import statistics as stats
import sys


def report(name, values):
    if not values:
        return
    p95 = sorted(values)[math.ceil(len(values) * .95) - 1]
    print(f"{name:27} {len(values):4d}  {stats.mean(values):10.4f}"
          f" {stats.median(values):10.4f} {p95:10.4f} {max(values):10.4f}")


def main(folder):
    metrics = folder / "metrics.csv"
    if not metrics.is_file():
        metrics = folder / "data" / "metrics.csv"
    groups = {}
    with metrics.open(encoding="utf8") as stream:
        for _, name, value in csv.reader(stream):
            groups.setdefault(name, []).append(float(value))
    print(f"{'Metric':27} {'N':>4}  {'Mean':>10} {'Median':>10} {'P95':>10} {'Max':>10}")
    for name, values in groups.items():
        if name.startswith("hot_"):
            report("first_" + name, values[:1])
            values = values[1:]
        if name.endswith("_ms"):
            report(name, values)
    with (folder / "warm.csv").open(encoding="utf8") as stream:
        rows = list(csv.reader(stream))
        report("external_ms", [float(row[1]) for row in rows[2:]])
    with (folder / "idle.csv").open(encoding="utf8") as stream:
        rows = list(csv.DictReader(stream))
    for key in ("processes", "cpu_system_pct", "uss_mib", "rss_sum_mib", "commit_private_mib"):
        report(key, [float(row[key]) for row in rows])
    seconds = float(rows[-1]["elapsed_s"])
    cores = int(sys.argv[2])
    cpu = sum(float(row["cpu_s"]) for row in rows)
    print(f"{seconds:.4f} seconds, {cores} logical processors, CPU {cpu * 100 / seconds / cores:.5f}%")
    print("Hover samples above 6.7 ms", sum(v > 6.7 for v in groups["hover_frame_ms"]))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
