"""Summarize a retained runtime benchmark directory."""
import argparse
import csv
import json
import math
import os
import re
from pathlib import Path
from statistics import median


def read_csv(path):
    with path.open() as stream:
        return list(csv.DictReader(stream))


# Bounds used by the bridge's cumulative timing histogram.
TIMING_BOUNDS_NS = (10_000, 25_000, 50_000, 100_000, 250_000, 500_000,
                    1_000_000, 2_000_000, 5_000_000, 20_000_000, 100_000_000)


def summarize_log_metrics(bridge, client):
    histograms = {}
    gauges = {}
    chats = {}
    for line in bridge.splitlines():
        if "Timing sample (ns):" in line:
            for metric, array in re.findall(r"(\w+)=(\[[0-9, ]+\])", line):
                histograms[metric] = json.loads(array)
        elif "Resource sample:" in line:
            for metric, value in re.findall(r"(\w+)=(\d+)", line):
                gauges[metric] = max(gauges.get(metric, 0), int(value))
    for metric, bins in histograms.items():
        total = sum(bins)
        if total == 0:
            continue
        rank = math.ceil(total * 0.95)
        for index, n in enumerate(bins):
            rank -= n
            if rank <= 0:
                bound = (f"<={TIMING_BOUNDS_NS[index]}" if index < len(TIMING_BOUNDS_NS)
                         else f">{TIMING_BOUNDS_NS[-1]}")
                print(f"{metric}: n={total} p95_ns{bound}")
                break
    for metric, peak in gauges.items():
        print(f"sampled {metric}: peak={peak}")
    for phase, value in re.findall(r"^BENCH chat_rtt (\w+) (\d+)$", client, re.MULTILINE):
        chats.setdefault(phase, []).append(int(value))
    for phase, values in chats.items():
        values.sort()
        print(f"chat_rtt {phase}: n={len(values)} p95_ns={values[math.ceil(len(values) * 0.95) - 1]}")


def summarize_dependency_timings(bridge):
    pending = {}
    phases = {}
    for line in bridge.splitlines():
        event = re.search(r"Dependency (enqueue|dequeue): (packet|chat)=(\d+) unix_ns=(\d+)", line)
        if event:
            direction, kind, packet, timestamp = event.groups()
            key = (kind, packet)
            timestamp = int(timestamp)
            if direction == "enqueue":
                pending[key] = timestamp
            elif (sent := pending.pop(key, None)) is not None and timestamp >= sent:
                phases.setdefault(f"azalea_{kind}_queue_ns", []).append(timestamp - sent)
        for metric, value in re.findall(r"Dependency timing: (\w+)=(\d+)", line):
            phases.setdefault(metric, []).append(int(value))
    for metric, samples in sorted(phases.items()):
        samples.sort()
        print(f"{metric}: n={len(samples)} p50={median(samples):.0f} "
              f"p95={samples[math.ceil(0.95 * len(samples)) - 1]}")



def summarize_reclamation(directory, process):
    outcomes = sorted(directory.glob("outcome-*.json"))
    bridge_log = (directory / "bridge.log").read_text(errors="replace")
    sessions = bridge_log.split("Session ended")
    print(directory)
    for index, path in enumerate(outcomes):
        session_id = int(path.stem.rsplit("-", 1)[1])
        rows = [row for row in process if int(row["session"]) == session_id]
        post = [row for row in rows if row["phase"] == "post_disconnect"]
        result = json.loads(path.read_text())
        peaks = {}
        for sample in re.findall(r"Resource sample: ([^\n]+)", sessions[index]):
            for metric, value in re.findall(r"(\w+)=(\d+)", sample):
                peaks[metric] = max(peaks.get(metric, 0), int(value))
        data = {
            "session": session_id,
            "peak_rss_bytes": max(int(row["rss_bytes"]) for row in rows),
            "peak_threads": max(int(row["threads"]) for row in rows),
            "last_post_disconnect_rss_bytes": int(post[-1]["rss_bytes"]) if post else None,
            "last_post_disconnect_threads": int(post[-1]["threads"]) if post else None,
            "resource_peaks": peaks,
            **result,
        }
        print(json.dumps(data, sort_keys=True))
    summarize_dependency_timings(bridge_log)



def summarize(directory):
    process = read_csv(directory / "process.csv")
    if any(directory.glob("outcome-*.json")):
        summarize_reclamation(directory, process)
        return
    runtime_path = directory / "runtime.csv"
    runtime = read_csv(runtime_path) if runtime_path.is_file() else []
    outcome_path = directory / "outcome.json"
    outcome = (json.loads(outcome_path.read_text()) if outcome_path.is_file() else {
        "incomplete_run": True, "cpu_ticks_per_second": os.sysconf("SC_CLK_TCK"),
    })
    print(directory)
    for phase in ("idle", "connected", "traversal", "post_disconnect"):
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
    client_log = (directory / "runtime.log").read_text()
    bridge_log = directory / "bridge.log"
    if bridge_log.is_file():
        bridge = bridge_log.read_text(errors="replace")
        summarize_log_metrics(bridge, client_log)
        summarize_dependency_timings(bridge)
    for line in client_log.splitlines():
        if line.startswith("BENCH ") and not line.startswith("BENCH chat_rtt "):
            print(line)
    print(json.dumps(outcome, sort_keys=True))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", nargs="+", type=Path)
    for run in parser.parse_args().run:
        summarize(run)
