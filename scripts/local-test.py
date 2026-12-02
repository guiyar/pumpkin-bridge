"""Run a pinned Pumpkin instance and optionally a stock Luanti smoke test."""

import argparse
import contextlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import subprocess
import tempfile
import time


def varint(value):
    packet = bytearray()
    while value >= 128:
        packet.append((value & 127) | 128)
        value >>= 7
    packet.append(value)
    return bytes(packet)


def read_varint(stream):
    value = 0
    for shift in range(0, 35, 7):
        byte = stream.read(1)
        if not byte:
            raise EOFError("incomplete Java status response")
        value |= (byte[0] & 127) << shift
        if byte[0] < 128:
            return value
    raise ValueError("invalid Java status VarInt")


def status(port, protocol):
    address = b"127.0.0.1"
    handshake = b"\0" + varint(protocol) + varint(len(address)) + address
    handshake += port.to_bytes(2, "big") + b"\x01"
    with socket.create_connection(("127.0.0.1", port), timeout=1) as conn:
        conn.sendall(varint(len(handshake)) + handshake + b"\x01\x00")
        with conn.makefile("rb") as stream:
            size = read_varint(stream)
            if not 1 <= size <= 65536 or read_varint(stream) != 0:
                raise ValueError("invalid Java status frame")
            length = read_varint(stream)
            if length > size:
                raise ValueError("invalid Java status payload size")
            return json.loads(stream.read(length))


def free_port(kind, port):
    with socket.socket(socket.AF_INET, kind) as sock:
        sock.bind(("127.0.0.1", port))
        return sock.getsockname()[1]


def start(stack, name, command, directory, environment, stdin=subprocess.DEVNULL, cwd=None):
    log = stack.enter_context((directory / f"{name}.log").open("wb"))
    process = subprocess.Popen(command, cwd=cwd or directory, env=environment,
                               stdin=stdin, stdout=log,
                               stderr=subprocess.STDOUT, start_new_session=True)
    if process.stdin is not None:
        stack.callback(process.stdin.close)
    stack.callback(stop, process)
    return process


def stop(process):
    try:
        os.killpg(process.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.wait()


def wait_for(process, timeout, condition, label):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"{label} process exited with status {process.returncode}")
        if condition():
            return
        time.sleep(0.2)
    raise RuntimeError(f"Timed out waiting for {label}")


def verify_traversal(pumpkin, bridge, client, directory, timeout):
    server_log = directory / "pumpkin.log"
    client_log = directory / "luanti.log"
    bridge_log = directory / "bridge.log"

    def command(text):
        pumpkin.stdin.write(f"{text}\n".encode())
        pumpkin.stdin.flush()

    wait_for(client, timeout, lambda: re.search(
        r"CHAT: (?:<> )?<BridgeSmoke> pumpkinbridge-traversal-chat",
        client_log.read_text(errors="replace"),
    ), "round-trip chat echoed by Pumpkin")
    print("Chat reached Pumpkin and its broadcast returned to Luanti", flush=True)

    def wait_for_teleport(y, z):
        wait_for(client, timeout, lambda: re.search(
            rf"TOCLIENT_MOVE_PLAYER pos=\(-170(?:\.0+)?,\s*{y}(?:\.0+)?,\s*{z}(?:\.0+)?\)",
            client_log.read_text(errors="replace"),
        ), f"Luanti applying Pumpkin's teleport to wire coordinates (-170, {y}, {z})")

    # Visit both chunks in spectator mode before the survival movement check.
    command("gamemode spectator BridgeSmoke")
    for chunk_z, z, wire_z in [(3, 48.5, 480), (2, 47.5, 470)]:
        command(f"tp BridgeSmoke 16.5 170 {z} 0 0")
        wait_for_teleport(1695, wire_z)
        expected = f"Replacing chunk at ChunkPos {{ x: 1, z: {chunk_z} }}"
        wait_for(bridge, timeout, lambda: expected in bridge_log.read_text(errors="replace"),
                 f"the bridge loading chunk (1, {chunk_z})")

    # A platform makes the traversal independent of terrain generation changes.
    command("fill 16 160 44 19 160 55 minecraft:stone")
    wait_for(pumpkin, timeout, lambda: re.search(
        r"48 blocks filled|filled 48 blocks?", server_log.read_text(errors="replace"), re.IGNORECASE,
    ), "Pumpkin creating the traversal platform")
    command("gamemode survival BridgeSmoke")
    command("tp BridgeSmoke 16.5 161 47.5 0 0")
    wait_for_teleport(1605, 470)
    print("Luanti applied Pumpkin's teleport", flush=True)
    command("say pumpkinbridge-start-walking")
    wait_for(client, timeout, lambda: "traversal fixture enabled automatic walking" in
             client_log.read_text(errors="replace"), "Luanti starting to walk")

    next_probe = 0.0

    def crossed_chunk():
        nonlocal next_probe
        if re.search(
            r"CHAT: (?:\[Server\]|<Server>) pumpkinbridge-chunk-crossed",
            client_log.read_text(errors="replace"),
        ):
            return True
        if bridge.poll() is not None:
            raise RuntimeError("The bridge exited before the crossing")
        now = time.monotonic()
        if now >= next_probe:
            # The selector's near edge is inside the destination chunk so that
            # the player bounding box cannot match from the starting side.
            command("execute if entity @a[name=BridgeSmoke,x=16,y=161,z=49,dx=0,dy=0,dz=5]"
                    " run say pumpkinbridge-chunk-crossed")
            next_probe = now + 0.5
        return False

    wait_for(client, timeout, crossed_chunk, "Pumpkin confirming a grounded chunk crossing")
    print("Pumpkin confirmed movement across the z=48 chunk boundary", flush=True)

    # The stock client's SIGTERM handler shuts down its network connection.
    client.terminate()
    wait_for(bridge, timeout, lambda: "Session ended" in bridge_log.read_text(),
             "bridge session cleanup")
    if "Client Disconnected" not in bridge_log.read_text(errors="replace").splitlines():
        raise RuntimeError("Bridge did not observe Luanti disconnecting")
    wait_for(pumpkin, timeout, lambda: "BridgeSmoke left the game" in
             server_log.read_text(errors="replace"), "Pumpkin observing the disconnect")
    print("Luanti disconnected and Pumpkin removed the player", flush=True)


def verify_inventory(pumpkin, bridge, client, directory, timeout):
    client_log = directory / "inventory.log"
    server_log = directory / "pumpkin.log"

    def command(text):
        pumpkin.stdin.write(f"{text}\n".encode())
        pumpkin.stdin.flush()

    def client_reported(text):
        return text in client_log.read_text(errors="replace")

    wait_for(client, timeout, lambda: client_reported("Fixture ready for ingredients"),
             "fixture's initial inventory")
    wait_for(bridge, timeout, lambda: "Released player position after terrain acknowledgement" in (
        directory / "bridge.log"
    ).read_text(errors="replace"), "initial inventory session terrain readiness")
    command("give BridgeSmoke minecraft:oak_log 2")
    wait_for(client, timeout, lambda: client_reported("Fixture observed crafted planks"),
             "round-trip crafting outcome")
    command("clear BridgeSmoke minecraft:oak_planks 0")
    wait_for(pumpkin, timeout, lambda: re.search(
        r"found 4 matching item|has 4 matching item",
        server_log.read_text(errors="replace"), re.IGNORECASE,
    ), "Pumpkin confirming exactly four crafted planks")
    print("Pumpkin confirmed the authoritative crafting result", flush=True)
    command("kick BridgeSmoke pumpkinbridge-upstream-disconnect")
    if client.wait(timeout=timeout) or not client_reported("Fixture observed upstream-initiated disconnect"):
        raise RuntimeError("Luanti protocol client did not observe Pumpkin disconnecting")
    wait_for(bridge, timeout, lambda: "Session ended" in (
        directory / "bridge.log"
    ).read_text(errors="replace"), "bridge cleaning up the Pumpkin kick")
    print("Pumpkin kicked the player and the bridge disconnected the client", flush=True)


def benchmark(args, stack, directory, environment, pumpkin, bridge, port, bridge_pid):
    import csv

    def proc_sample():
        raw = Path(f"/proc/{bridge_pid}/stat").read_text().rsplit(")", 1)[1].split()
        return int(raw[11]) + int(raw[12]), int(raw[21]) * os.sysconf("SC_PAGE_SIZE"), int(raw[17])

    with (directory / "process.csv").open("w") as output:
        rows = csv.writer(output)
        rows.writerow(("monotonic_s", "phase", "cpu_ticks", "rss_bytes", "threads", "session"))
        def sample(phase, session=0):
            if bridge.poll() is not None:
                raise RuntimeError(f"Bridge exited during {phase}")
            rows.writerow((time.monotonic(), phase, *proc_sample(), session))
            output.flush()

        for _ in range(30):
            sample("idle")
            time.sleep(1)
        sessions = args.benchmark_sessions
        results = []
        for session in range(1, sessions + 1):
            results.append(run_benchmark_session(args, stack, directory, environment,
                                                 pumpkin, bridge, port, session, sample))
        if sessions > 1:
            (directory / "reclamation.json").write_text(json.dumps(results, indent=2))


def run_benchmark_session(args, stack, directory, environment, pumpkin, bridge, port, session, sample):
    brief = args.benchmark_sessions > 1
    label = f"runtime-{session:02}" if brief else "runtime"
    runtime_log = directory / f"{label}.log"
    bridge_log = directory / "bridge.log"
    server_log = directory / "pumpkin.log"
    bridge_offset = bridge_log.stat().st_size
    server_offset = server_log.stat().st_size

    def log_since(path, offset):
        with path.open("rb") as log:
            log.seek(offset)
            return log.read().decode(errors="replace")

    def command(text):
        pumpkin.stdin.write(f"{text}\n".encode())
        pumpkin.stdin.flush()

    fixture = args.inventory_fixture
    command_line = [
        "cargo", "test", "--release", "--locked", "--test", "pumpkin_inventory",
        "runtime_benchmark", "--", "--ignored", "--nocapture",
    ] if fixture is None else [str(fixture.resolve()), "runtime_benchmark", "--ignored", "--nocapture"]
    client = start(stack, label, command_line, directory, {
        **environment, "PUMPKINBRIDGE_TEST_ADDRESS": f"127.0.0.1:{port}",
        "PUMPKINBRIDGE_BENCH_BRIEF": "1" if brief else "0",
    },
        cwd=Path(__file__).resolve().parents[1])
    phase = "initial"
    positioned = False
    progress_time = None
    waypoint = 0
    waypoints = 2 if brief else 18
    deadline = time.monotonic() + 600
    while client.poll() is None and time.monotonic() < deadline:
        report = runtime_log.read_text(errors="replace")
        if "BENCH disconnect" in report:
            break
        if "BENCH terrain" in report and not positioned:
            command("gamemode spectator BridgeSmoke")
            command("tp BridgeSmoke 16.5 170 47.5 0 0")
            positioned = True
        if "BENCH traversal" in report:
            phase = "traversal"
            if progress_time is None:
                progress_time = time.monotonic() + 5
        elif "BENCH connected" in report:
            phase = "connected"
        if progress_time is not None and waypoint < waypoints and time.monotonic() >= progress_time:
            waypoint += 1
            command(f"tp BridgeSmoke 16.5 170 {47.5 + 16 * waypoint} 0 0")
            progress_time += 15
        sample(phase, session)
        time.sleep(1)
    if client.wait(timeout=10):
        raise RuntimeError("Headless runtime fixture failed")
    report = runtime_log.read_text(errors="replace")
    disconnect = int(re.search(r"BENCH disconnect (\d+)", report)[1])
    deadline = time.monotonic() + args.timeout
    while bridge.poll() is None and "Session ended" not in log_since(bridge_log, bridge_offset):
        if time.monotonic() >= deadline:
            raise RuntimeError("Bridge did not finish the benchmark session")
        time.sleep(0.1)
    cleanup_delay = (time.time_ns() - disconnect) / 1e9
    exit_code = bridge.poll()
    if exit_code is None:
        for _ in range(3 if brief else 10):
            sample("post_disconnect", session)
            time.sleep(1)
    server_report = log_since(server_log, server_offset)
    route_complete = all(
        f"Teleported BridgeSmoke to 16.5, 170, {47.5 + 16 * step}" in server_report
        for step in range(1, waypoints + 1)
    ) and re.search(r"BENCH traversal_end \d+ Vec3\(-170\.0, [^,]+, "
                    + re.escape(f"{470.0 + 160 * waypoints:.1f}") + r"\)", report) is not None
    result = {"bridge_exit": exit_code, "exit_after_client_upper_bound_s": cleanup_delay,
              "cpu_ticks_per_second": os.sysconf("SC_CLK_TCK"),
              "route_progress": route_complete}
    outcome = f"outcome-{session:02}.json" if brief else "outcome.json"
    (directory / outcome).write_text(json.dumps(result, indent=2))
    if exit_code is not None or not result["route_progress"]:
        raise RuntimeError(f"Invalid runtime benchmark run: {result}")
    print(result, flush=True)
    return result


def verify_sessions(args, stack, directory, environment, pumpkin, bridge, port):
    server_log = directory / "pumpkin.log"
    bridge_log = directory / "bridge.log"

    def command(text):
        pumpkin.stdin.write(f"{text}\n".encode())
        pumpkin.stdin.flush()

    config = directory / "session-luanti.conf"
    config.write_text("enable_sound = false\nvideo_driver = opengl\nenable_client_modding = true\n")
    mod = directory / "luanti-user/clientmods/session_probe"
    mod.mkdir(parents=True)
    (mod.parent / "mods.conf").write_text("load_mod_session_probe = true\n")
    (mod / "mod.conf").write_text("name = session_probe\n")
    (mod / "init.lua").write_text('''
local elapsed = 0
core.register_globalstep(function(dt)
    elapsed = elapsed + dt
    if elapsed < 0.25 or not core.localplayer then return end
    elapsed = 0
    local p = core.localplayer:get_pos()
    core.log("action", string.format("SESSION_POS %.3f %.3f %.3f", p.x, p.y, p.z))
end)
core.register_on_receiving_chat_message(function(message)
    if message:find("cold%-teleport%-walk$") then
        core.settings:set_bool("continuous_forward", true)
        core.after(0.65, core.settings.set_bool, core.settings, "continuous_forward", false)
    end
end)
''')

    def launch(name):
        previous = bridge_log.read_text().count("Released player position after terrain acknowledgement")
        client = start(stack, name, [
            "luanti", "--info", "--go", "--address", "127.0.0.1", "--port",
            str(port), "--name", name, "--password", "local-fixture",
            "--config", str(config),
        ], directory, {**environment, "SDL_VIDEODRIVER": "x11"})
        wait_for(client, args.timeout, lambda: bridge_log.read_text().count(
            "Released player position after terrain acknowledgement") > previous,
            f"{name} receiving terrain before spawn")
        log = directory / f"{name}.log"
        def settled():
            source = log.read_text()
            move = re.search(r"TOCLIENT_MOVE_PLAYER pos=\([^,]+,([-\d.]+),", source)
            if not move:
                return False
            expected_y = float(move[1]) / 10
            ys = [float(y) for y in re.findall(r"SESSION_POS [-\d.]+ ([-\d.]+) [-\d.]+",
                                               source[move.end():])]
            if any(y < expected_y - 0.25 for y in ys):
                raise RuntimeError(f"{name} fell below the spawn position")
            return len(ys) >= 6 and max(ys[-6:]) - min(ys[-6:]) < 0.10
        wait_for(client, args.timeout, settled, f"{name} remaining grounded after spawn")
        return client

    # A separate session creates the server-side fixture. ColdSpawn starts
    # with a fresh client map and has never received this destination.
    def set_spawn(x, y, z):
        command(f"setworldspawn {x} {y} {z}")
        wait_for(pumpkin, args.timeout, lambda: re.search(
            rf"spawn.*{x}\D+{y}\D+{z}", server_log.read_text(), re.IGNORECASE),
            "Pumpkin setting the fixture spawn")

    set_spawn(258, 90, 50)
    fixture = launch("TerrainFixture")
    command("fill 256 160 48 260 160 52 minecraft:stone")
    wait_for(pumpkin, args.timeout, lambda: re.search(r"25 blocks filled|filled 25 blocks?",
             server_log.read_text(), re.IGNORECASE), "Pumpkin creating the remote platform")
    fixture.terminate()
    wait_for(bridge, args.timeout, lambda: "TerrainFixture left the game" in server_log.read_text(),
             "the setup client disconnecting")
    set_spawn(12, 74, 41)
    spawn_started = time.monotonic_ns()
    first = launch("ColdSpawn")
    print(f"Cold spawn launch to grounded client: {(time.monotonic_ns() - spawn_started) / 1e6:.1f} ms",
          flush=True)
    release_count = bridge_log.read_text().count("Released player position after terrain acknowledgement")
    initial_log = (directory / "ColdSpawn.log").read_text()
    destination = r"TOCLIENT_MOVE_PLAYER pos=\(-2570(?:\.0+)?,\s*1605(?:\.0+)?,\s*480(?:\.0+)?\)"
    if re.search(destination, initial_log):
        raise RuntimeError("Remote destination was already visited")
    trace_teleport = bool(os.environ.get("PUMPKINBRIDGE_TRACE_COLD_TELEPORT"))
    if trace_teleport:
        suspend_delta = time.clock_gettime_ns(time.CLOCK_BOOTTIME) - time.monotonic_ns()
        print(f"Cold trace: fixture_command unix_ns={time.time_ns()}", flush=True)
    teleport_started = time.monotonic_ns()
    command("tp ColdSpawn 256.5 161 48.5 0 0")
    wait_for(first, args.timeout, lambda: re.search(destination,
             (directory / "ColdSpawn.log").read_text()), "Luanti reaching a cold destination")
    teleport_seen = time.monotonic_ns()
    if trace_teleport:
        print(f"Cold trace: client_position_observed unix_ns={time.time_ns()}", flush=True)
    if bridge_log.read_text().count("Released player position after terrain acknowledgement") <= release_count:
        raise RuntimeError("The remote teleport bypassed the terrain gate")

    def grounded():
        command("execute if entity @a[name=ColdSpawn,x=256,y=161,z=48,dx=1,dy=0,dz=1] run say cold-teleport-grounded")
        return "cold-teleport-grounded" in (directory / "ColdSpawn.log").read_text()

    wait_for(first, args.timeout, grounded, "Pumpkin confirming the post-teleport ground position")
    def remote_floor():
        source = (directory / "ColdSpawn.log").read_text()
        moved = source[re.search(destination, source).end():]
        ys = [float(y) for y in re.findall(r"SESSION_POS [-\d.]+ ([-\d.]+) [-\d.]+", moved)]
        if any(y < 160 for y in ys):
            raise RuntimeError("Luanti fell below the remote platform")
        return len(ys) >= 6 and all(160 <= y <= 161.2 for y in ys[-6:])
    wait_for(first, args.timeout, remote_floor, "Luanti remaining on the cold platform")
    command("say cold-teleport-walk")
    def walked():
        command("execute if entity @a[name=ColdSpawn,x=256,y=161,z=50,dx=1,dy=0,dz=2] run say cold-teleport-walked")
        return "cold-teleport-walked" in (directory / "ColdSpawn.log").read_text()
    wait_for(first, args.timeout, walked, "Pumpkin confirming movement after the cold teleport")
    if trace_teleport:
        suspended = time.clock_gettime_ns(time.CLOCK_BOOTTIME) - time.monotonic_ns() - suspend_delta
        print(f"Cold trace: pumpkin_movement_observed unix_ns={time.time_ns()} suspend_ns={suspended}",
              flush=True)
    print(f"Cold teleport command to client position: {(teleport_seen - teleport_started) / 1e6:.1f} ms; "
          f"command to confirmed movement: {(time.monotonic_ns() - teleport_started) / 1e6:.1f} ms", flush=True)
    if args.cold_teleport_only:
        return
    first.terminate()
    wait_for(bridge, args.timeout, lambda: "ColdSpawn left the game" in server_log.read_text(),
             "Pumpkin cleaning up the downstream quit")
    second = launch("Reconnect")
    command("kick Reconnect runtime-session-test")
    wait_for(bridge, args.timeout, lambda: "Reconnect left the game" in server_log.read_text(),
             "Pumpkin cleaning up the kick")
    second.wait(timeout=args.timeout)
    third = launch("AfterKick")
    bridge.terminate()
    if bridge.wait(timeout=args.timeout):
        raise RuntimeError("Bridge exited unsuccessfully on SIGTERM")
    third.wait(timeout=args.timeout)
    wait_for(pumpkin, args.timeout, lambda: "AfterKick left the game" in server_log.read_text(),
             "Pumpkin cleaning up cancellation")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.bind(("127.0.0.1", port))
    if re.search(r"panicked at|Session cleanup:", bridge_log.read_text()):
        raise RuntimeError("The bridge reported a panic or incomplete session cleanup")
    print("Cold spawn, cold teleport, reconnect after quit and kick, and cancellation passed", flush=True)


def run(args, directory):
    mc = free_port(socket.SOCK_STREAM, args.minecraft_port)
    luanti = free_port(socket.SOCK_DGRAM, args.luanti_port)
    (directory / "pumpkin.toml").write_text(f"""
seed = "314159265"
allow_chat_reports = false
use_favicon = false

[networking.java]
enabled = true
address = "127.0.0.1:{mc}"
online_mode = false
encryption = false
view_distance = 8
simulation_distance = 4

[networking.bedrock]
enabled = false

[networking.lan_broadcast]
enabled = false

[networking.query]
enabled = false

[networking.rcon]
enabled = false

[commands]
use_tty = false

[telemetry]
enabled = false
""")
    (directory / "bridge.toml").write_text("[net]\nlocal_only = true\n")
    environment = {**os.environ, "XDG_DATA_HOME": str(directory / "data"),
                   "XDG_CONFIG_HOME": str(directory / "config"),
                   "XDG_CACHE_HOME": str(directory / "cache"),
                   "LUANTI_USER_PATH": str(directory / "luanti-user"),
                   "RUST_LOG": "info"}
    bridge_environment = {**environment, "RUST_LOG": os.environ.get("RUST_LOG", "bridgetest=debug")}
    if args.bridge_workers is not None:
        bridge_environment["TOKIO_WORKER_THREADS"] = str(args.bridge_workers)
    if args.mode == "traversal":
        bridge_environment["RUST_LOG"] += ",azalea_world::chunk::partial=debug"
    if args.mode == "dimension":
        bridge_environment["PUMPKINBRIDGE_RUNTIME_TRACE"] = "dimension-fixture"
    if args.mode == "benchmark":
        bridge_environment["RUST_LOG"] = "info"
        bridge_environment["PUMPKINBRIDGE_RUNTIME_TRACE"] = str(directory / "runtime.csv")
    with contextlib.ExitStack() as stack:
        pumpkin = start(stack, "pumpkin", ["pumpkin"], directory, environment,
                        stdin=subprocess.PIPE if args.mode in ("inventory", "traversal", "benchmark", "sessions", "dimension") else subprocess.DEVNULL)

        def ready():
            try:
                response = status(mc, args.java_protocol)
            except (OSError, EOFError):
                return False
            if response["version"]["protocol"] != args.java_protocol:
                raise RuntimeError(
                    f"Expected Java protocol {args.java_protocol}, got {response['version']}"
                )
            return True

        wait_for(pumpkin, args.timeout, ready, "Pumpkin Java status")
        print(f"Pumpkin Java protocol {args.java_protocol} on 127.0.0.1:{mc}", flush=True)
        if args.mode == "status":
            return

        bridge_command = [
            args.bridge, "--config", str(directory / "bridge.toml"),
            "--server", f"{'localhost' if args.mode == 'sessions' else '127.0.0.1'}:{mc}",
            "--port", str(luanti),
        ]
        if args.heaptrack:
            bridge_command[:0] = ["heaptrack", "--record-only", "--output",
                                 str(directory / "heaptrack")]
        bridge = start(stack, "bridge", bridge_command, directory, bridge_environment)
        bridge_log = directory / "bridge.log"

        def bridge_logged(message):
            return message in bridge_log.read_text(errors="replace")

        wait_for(bridge, args.timeout, lambda: bridge_logged("Waiting for client to connect"),
                 "PumpkinBridge listener")
        print(f"Luanti endpoint 127.0.0.1:{luanti}", flush=True)
        if args.mode == "manual":
            bridge.wait()
            return
        if args.mode == "sessions":
            verify_sessions(args, stack, directory, environment, pumpkin, bridge, luanti)
            return
        if args.mode == "benchmark":
            bridge_pid = bridge.pid
            if args.heaptrack:
                children = Path(f"/proc/{bridge.pid}/task/{bridge.pid}/children").read_text().split()
                binary = Path(args.bridge).resolve() if "/" in args.bridge else Path(shutil.which(args.bridge)).resolve()
                matches = [int(pid) for pid in children if Path(f"/proc/{pid}/exe").resolve() == binary]
                if len(matches) != 1:
                    raise RuntimeError("Could not identify the heaptrack bridge process")
                bridge_pid = matches[0]
            try:
                benchmark(args, stack, directory, environment, pumpkin, bridge, luanti, bridge_pid)
            finally:
                if args.heaptrack and bridge.poll() is None:
                    try:
                        os.kill(bridge_pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                    bridge.wait(timeout=args.timeout)
            return
        if args.mode in ("inventory", "ack-stall"):
            test = ("craft_then_disconnect" if args.mode == "inventory"
                    else "acknowledgement_stall_then_reconnect")
            fixture = args.inventory_fixture
            command = [
                "cargo", "test", "--release", "--locked", "--test", "pumpkin_inventory",
                test, "--", "--ignored", "--nocapture",
            ] if fixture is None else [
                str(fixture.resolve()), test, "--ignored", "--nocapture",
            ]
            client = start(stack, "inventory", command, directory,
                {**environment, "PUMPKINBRIDGE_TEST_ADDRESS": f"127.0.0.1:{luanti}"},
                cwd=Path(__file__).resolve().parents[1])
            if args.mode == "inventory":
                verify_inventory(pumpkin, bridge, client, directory, args.timeout)
            else:
                if client.wait(timeout=args.timeout):
                    raise RuntimeError("Acknowledgement stall and reconnect fixture failed")
                reasons = ("Luanti terrain acknowledgements stalled",
                           "Minecraft bridge relay exceeded the session limit")
                reason = next((reason for reason in reasons if bridge_logged(reason)), None)
                if reason is None:
                    raise RuntimeError("Stalled client closed without a queue or acknowledgement limit")
                print(f"Stalled client disconnected and reconnected: {reason}", flush=True)
            return

        config = directory / "luanti.conf"
        client_settings = "enable_sound = false\nvideo_driver = opengl\n"
        if args.mode == "traversal":
            client_settings += "enable_client_modding = true\n"
            mod = directory / "luanti-user/clientmods/traversal"
            mod.mkdir(parents=True)
            (mod.parent / "mods.conf").write_text("load_mod_traversal = true\n")
            (mod / "mod.conf").write_text("name = traversal\n")
            (mod / "init.lua").write_text(
                'local sent = false\n'
                'core.register_on_receiving_chat_message(function(message)\n'
                '    if not sent and message:find("BridgeSmoke joined the game", 1, true) then\n'
                '        sent = true\n'
                '        core.after(0, core.send_chat_message, "pumpkinbridge-traversal-chat")\n'
                '    elseif message:find("pumpkinbridge-start-walking", 1, true) then\n'
                '        core.settings:set_bool("continuous_forward", true)\n'
                '        core.log("action", "traversal fixture enabled automatic walking")\n'
                '    end\n'
                'end)\n'
            )
        config.write_text(client_settings)
        display = [] if args.mode == "traversal" else ["xvfb-run", "-a"]
        logging = ["--info"] if args.mode == "traversal" else []
        client = start(stack, "luanti", [*display, "luanti", *logging, "--go", "--address",
                       "127.0.0.1", "--port", str(luanti), "--name", "BridgeSmoke",
                       "--password", "local-fixture", "--config", str(config)],
                       directory, {**environment, "SDL_VIDEODRIVER": "x11"})
        wait_for(client, args.timeout, lambda: bridge_logged("Got C2S ClientReady"),
                 "graphical Luanti ClientReady")
        wait_for(client, args.timeout, lambda: bridge_logged("Luanti acknowledged a MapBlock"),
                 "first acknowledged MapBlock")
        if bridge.poll() is not None or pumpkin.poll() is not None:
            raise RuntimeError("A server exited during the smoke test")
        print("Stock Luanti reached ClientReady and acknowledged a MapBlock", flush=True)
        if args.mode == "traversal":
            verify_traversal(pumpkin, bridge, client, directory, args.timeout)
        if args.mode == "dimension":
            marker = "Released player position after terrain acknowledgement"

            def ready_to_switch():
                log = bridge_log.read_text(errors="replace")
                sizes = map(int, re.findall(r"Resource sample: .*light_sections=(\d+)", log))
                return marker in log and any(size > 256 for size in sizes)

            wait_for(client, args.timeout, ready_to_switch, "more than one window of initial terrain")
            pumpkin.stdin.write(b"execute in minecraft:the_nether run tp BridgeSmoke 0.5 128 0.5 0 0\n")
            pumpkin.stdin.flush()

            def dimension_ready():
                log = bridge_log.read_text(errors="replace")
                counts = map(int, re.findall(r"Unloading (\d+) mapblocks for dimension change", log))
                return (log.count(marker) >= 2
                        and "Client changed dimension: minecraft:the_nether" in log
                        and any(count > 256 for count in counts))

            wait_for(client, args.timeout, dimension_ready, "Nether terrain after a multi-window reset")
            print("Stock Luanti acknowledged a multi-window reset and arrived in the Nether", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["status", "manual", "smoke", "traversal", "inventory", "benchmark", "sessions", "dimension", "ack-stall"])
    parser.add_argument("--bridge", default="pumpkinbridge")
    parser.add_argument("--inventory-fixture", type=Path, help="Use an existing Cargo test executable")
    parser.add_argument("--minecraft-port", type=int, default=0)
    parser.add_argument("--java-protocol", type=int, choices=(776, 777), default=777)
    parser.add_argument("--luanti-port", type=int, default=0)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--benchmark-sessions", type=int, default=1,
                        help="Repeat a two-waypoint benchmark in one bridge process")
    parser.add_argument("--heaptrack", action="store_true",
                        help="Record a heaptrack heap profile of the bridge")
    parser.add_argument("--cold-teleport-only", action="store_true",
                        help="Stop the sessions fixture after Pumpkin confirms grounded movement")
    parser.add_argument("--bridge-workers", type=int, choices=(1, 2),
                        help="Override Tokio worker count for the bridge process only")
    args = parser.parse_args()
    if args.cold_teleport_only and args.mode != "sessions":
        parser.error("--cold-teleport-only requires sessions mode")
    if args.heaptrack and args.mode != "benchmark":
        parser.error("--heaptrack requires benchmark mode")
    if args.benchmark_sessions < 1 or (args.benchmark_sessions != 1 and args.mode != "benchmark"):
        parser.error("--benchmark-sessions requires benchmark mode and a positive count")
    if os.path.sep in args.bridge:
        args.bridge = str(Path(args.bridge).resolve())
    # Nix develop may remove its own TMPDIR when the shell exits.
    state_root = os.environ.get("PUMPKINBRIDGE_STATE_ROOT", "/tmp")
    directory = Path(tempfile.mkdtemp(prefix="pumpkinbridge-", dir=state_root))
    keep = args.keep or args.mode == "benchmark"
    try:
        run(args, directory)
    except (Exception, KeyboardInterrupt):
        keep = True
        raise
    finally:
        if keep:
            print(f"World and logs retained at {directory}", flush=True)
        else:
            shutil.rmtree(directory)


if __name__ == "__main__":
    main()
