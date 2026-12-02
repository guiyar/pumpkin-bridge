"""Reject cold teleport captures with missing or mismatched timing stages."""
import argparse
from collections import defaultdict
import json
from pathlib import Path
import re
from statistics import median


def events(log, name):
    return [line for line in log.splitlines() if f"Cold trace: {name} " in line]


def timestamp(line):
    return int(re.search(r"unix_ns=(\d+)", line)[1])


def one(lines, description):
    if len(lines) != 1:
        raise ValueError(f"expected one {description}, found {len(lines)}")
    return lines[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    parser.add_argument("fixture_log", type=Path)
    args = parser.parse_args()
    fixture = args.fixture_log.read_text(errors="replace")
    bridge = (args.run / "bridge.log").read_text(errors="replace")
    windows = set(re.findall(r"MapBlock window: (\d+)", bridge))
    if windows != {"256"}:
        raise ValueError(f"expected only the 256-credit baseline, found {sorted(windows)}")
    started = timestamp(one(events(fixture, "fixture_command"), "fixture command"))
    observed = timestamp(one(events(fixture, "client_position_observed"), "client position observation"))
    grounded = one(events(fixture, "pumpkin_movement_observed"), "grounded movement confirmation")
    moved = timestamp(grounded)
    if int(re.search(r"suspend_ns=(-?\d+)", grounded)[1]) > 100_000_000:
        raise ValueError("host suspended during the measurement")
    if not started <= observed <= moved:
        raise ValueError("fixture observation timestamps are out of order")
    release = one(
        [line for line in events(bridge, "movement_release") if started <= timestamp(line) <= observed],
        "movement release between command and observation",
    )
    released = timestamp(release)
    teleport = one(
        [line for line in events(bridge, "teleport") if started <= timestamp(line) <= released],
        "bridge teleport dispatch between command and release",
    )
    dispatched = timestamp(teleport)
    packet = re.search(r"packet=(\d+)", teleport)[1]
    prefix = f"Dependency enqueue: packet={packet} unix_ns="
    enqueue = one(
        [line for line in bridge.splitlines() if prefix in line and started <= timestamp(line) <= dispatched],
        "matching Azalea teleport enqueue",
    )
    prefix = f"Dependency dequeue: packet={packet} unix_ns="
    dequeue = one(
        [line for line in bridge.splitlines()
         if prefix in line and timestamp(enqueue) <= timestamp(line) <= dispatched],
        "matching Azalea teleport dequeue",
    )
    required = re.findall(r"I16Vec3\(([^)]+)\)", release)
    if not required:
        raise ValueError("movement release has no required MapBlocks")
    stages = ("handoff", "transport_controller", "serialized", "transport_ack", "peer_ack", "session_ack")
    rows = {}
    for pos in required:
        marker = f"pos=I16Vec3({pos})"
        by_stage = []
        for stage in stages:
            samples = []
            for line in events(bridge, stage):
                if not started <= timestamp(line) <= released:
                    continue
                if stage in ("transport_ack", "peer_ack", "session_ack"):
                    # One batch may acknowledge multiple sends at this position.
                    samples.extend([timestamp(line)] * line.count(f"I16Vec3({pos})"))
                elif marker in line:
                    samples.append(timestamp(line))
            by_stage.append(sorted(samples))
        if any(not samples for samples in by_stage):
            raise ValueError(f"missing timing stage for cold MapBlock {pos}")
        publications = []
        # Transport and ACK credits preserve FIFO for repeated sends of a position.
        # A later send may still be outstanding when the first ACK releases movement.
        for index, times in enumerate(zip(*by_stage)):
            if list(times) != sorted(times):
                raise ValueError(f"MapBlock stages are out of order for {pos}")
            publication = dict(zip(stages, times))
            handoff = one([line for line in events(bridge, "handoff")
                           if marker in line and timestamp(line) == publication["handoff"]],
                          f"handoff origin for {pos}")
            publication["source"] = re.search(r"source=(\w+)", handoff)[1]
            batch = one([line for line in events(bridge, "session_ack")
                         if f"I16Vec3({pos})" in line and timestamp(line) == publication["session_ack"]],
                        f"ACK processing batch for {pos}")
            publication["session_ack_finished"] = int(re.search(r"finished_ns=(\d+)", batch)[1])
            scheduler = [line for line in events(bridge, "ack_scheduler")
                         if timestamp(line) == publication["session_ack"]]
            if scheduler:
                records = [(kind, int(t)) for kind, t in re.findall(r'\("([a-z_]+)", (\d+)\)', scheduler[0])]
                publication["scheduler"] = [
                    (kind, t - publication["transport_ack"])
                    for kind, t in records
                    if publication["transport_ack"] <= t <= publication["session_ack"]
                ]
            next_serialization = by_stage[2][index + 1] if index + 1 < len(by_stage[2]) else released
            fragments = []
            for queued in events(bridge, "fragment_queued"):
                if marker not in queued or not publication["serialized"] <= timestamp(queued) < next_serialization:
                    continue
                sequence = int(re.search(r"seq=(\d+)", queued)[1])
                sends = [line for line in events(bridge, "udp_send")
                         if re.search(rf"channel=2 seq={sequence} ", line)
                         and timestamp(queued) <= timestamp(line) <= publication["transport_ack"]]
                if not sends:
                    raise ValueError(f"missing UDP send for MapBlock {pos}, reliable sequence {sequence}")
                first_send = min(sends, key=timestamp)
                first_ready = [
                    line for line in events(bridge, "reliable_first_send")
                    if re.search(rf"seq={sequence} ", line)
                    and timestamp(queued) <= timestamp(line) <= timestamp(first_send)
                ]
                queued_to_ready = timestamp(one(first_ready, f"reliable departure for sequence {sequence}"))
                socket_queue_ns = int(re.search(r"socket_queue_ns=(\d+)", first_send)[1])
                fragments.append({"sequence": sequence, "queued_ns": timestamp(queued),
                                  "reliable_departure_ns": queued_to_ready,
                                  "udp_send_ns": timestamp(first_send), "socket_queue_ns": socket_queue_ns,
                                  "sends_before_ack": len(sends)})
            if not fragments:
                raise ValueError(f"missing reliable fragments for MapBlock {pos}")
            publication["fragments"] = fragments
            publications.append(publication)
        rows[pos] = {"publications": publications, "stage_counts": dict(zip(stages, map(len, by_stage)))}
    pressure = [
        line for name in ("pending_begin", "pending_end", "credit_wait_begin", "credit_wait_end", "bridge_busy")
        for line in events(bridge, name)
        if started <= timestamp(line) <= released
    ]
    pressure.sort(key=timestamp)
    batches = defaultdict(lambda: defaultdict(list))
    for stage in ("transport_ack", "peer_ack", "session_ack"):
        for line in events(bridge, stage):
            t = timestamp(line)
            if started <= t <= released:
                positions = re.search(r"positions=(\[.*\]) unix_ns=", line)[1]
                batches[positions][stage].append(t)
    waits = []
    for batch in batches.values():
        for queued, dequeued in zip(sorted(batch["transport_ack"]), sorted(batch["peer_ack"])):
            if dequeued >= queued:
                waits.append(dequeued - queued)
    waits.sort()
    ack_queue = {"samples": len(waits)}
    if waits:
        ack_queue.update(p50_ns=median(waits), p95_ns=waits[(95 * len(waits) + 99) // 100 - 1])
    print(json.dumps({
        "command_ns": started,
        "azalea_enqueue_ns": timestamp(enqueue),
        "azalea_dequeue_ns": timestamp(dequeue),
        "bridge_dispatch": teleport,
        "terrain_and_credit_events": pressure,
        "mapblocks": rows,
        "ack_channel_wait": ack_queue,
        "movement_release_ns": released,
        "client_observation_ns": observed,
        "grounded_movement_observation_ns": moved,
    }, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, TypeError, IndexError) as error:
        raise SystemExit(f"Incomplete cold teleport trace: {error}") from error
