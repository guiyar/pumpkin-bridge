"""Summarize a retained runtime benchmark directory."""
import argparse
import csv
import json
import math
import os
from pathlib import Path
from statistics import median


def read_csv(path):
    with path.open() as stream:
        return list(csv.DictReader(stream))


def summarize(directory):
    process = read_csv(directory / "process.csv")
    runtime_path = directory / "runtime.csv"
    runtime = read_csv(runtime_path) if runtime_path.is_file() else []
    outcome_path = directory / "outcome.json"
    outcome = (json.loads(outcome_path.read_text()) if outcome_path.is_file() else {
        "incomplete_run": True, "cpu_ticks_per_second": os.sysconf("SC_CLK_TCK"),
    })
    print(directory)
    if not runtime:
        print("No bridge trace was produced. Only process samples are available.")
    for phase in ("idle", "connected", "traversal"):
        rows = [row for row in process if row["phase"] == phase]
        if len(rows) < 2:
            continue
        first, last = rows[0], rows[-1]
        rss = [int(row["rss_bytes"]) / 2**20 for row in rows]
        cpu = (int(last["cpu_ticks"]) - int(first["cpu_ticks"])) / (
            outcome["cpu_ticks_per_second"]
            * (float(last["monotonic_s"]) - float(first["monotonic_s"]))
        )
        print(f"{phase}: n={len(rows)} RSS median={median(rss):.2f} MiB "
              f"peak={max(rss):.2f} MiB change={rss[-1]-rss[0]:.2f} MiB cores={cpu:.3f}")
    for metric in ("mapblock_ns", "movement_ns", "chat_ns"):
        values = sorted(int(row["value"]) for row in runtime if row["metric"] == metric)
        if not values:
            continue
        p95 = values[math.ceil(len(values) * 0.95) - 1]
        throughput = f" conversion_blocks_per_measured_second={len(values)*1e9/sum(values):.2f}" if metric == "mapblock_ns" else ""
        print(f"{metric}: n={len(values)} p50={median(values)} p95={p95}{throughput}")
    gauges = [row for row in runtime if row["metric"] == "queue_light"]
    for column, label in (("value", "upstream_event_queue"), ("aux", "light_sections")):
        if gauges:
            start, end = int(gauges[0][column]), int(gauges[-1][column])
            peak = max(int(row[column]) for row in gauges)
            print(f"{label}: first={start} final={end} peak={peak} change={end-start}")
            if column == "aux":
                print(f"lighting peak payload bytes: {peak * 8192}")
    print(f"last live RSS bytes: {process[-1]['rss_bytes']}")
    for line in (directory / "runtime.log").read_text().splitlines():
        if line.startswith("BENCH "):
            print(line)
    print(json.dumps(outcome, sort_keys=True))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", nargs="+", type=Path)
    for run in parser.parse_args().run:
        summarize(run)
