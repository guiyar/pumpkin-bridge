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
    if bridge.wait(timeout=timeout) != 0:
        raise RuntimeError("Bridge exited unsuccessfully on client disconnect")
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
    if bridge.wait(timeout=timeout) or "Minecraft disconnected" not in (
        directory / "bridge.log"
    ).read_text(errors="replace"):
        raise RuntimeError("Bridge did not cleanly observe Pumpkin disconnecting")
    print("Pumpkin kicked the player and the bridge disconnected the client", flush=True)


def benchmark(args, stack, directory, environment, pumpkin, bridge, port):
    import csv

    def proc_sample():
        raw = Path(f"/proc/{bridge.pid}/stat").read_text().rsplit(")", 1)[1].split()
        return int(raw[11]) + int(raw[12]), int(raw[21]) * os.sysconf("SC_PAGE_SIZE")

    def command(text):
        pumpkin.stdin.write(f"{text}\n".encode())
        pumpkin.stdin.flush()

    with (directory / "process.csv").open("w") as output:
        rows = csv.writer(output)
        rows.writerow(("monotonic_s", "phase", "cpu_ticks", "rss_bytes"))
        def sample(phase):
            if bridge.poll() is not None:
                raise RuntimeError(f"Bridge exited during {phase}")
            rows.writerow((time.monotonic(), phase, *proc_sample()))
            output.flush()

        for _ in range(30):
            sample("idle")
            time.sleep(1)
        client = start(stack, "runtime", [
            "cargo", "test", "--release", "--locked", "--test", "pumpkin_inventory",
            "runtime_benchmark", "--", "--ignored", "--nocapture",
        ], directory, {**environment, "PUMPKINBRIDGE_TEST_ADDRESS": f"127.0.0.1:{port}"},
            cwd=Path(__file__).resolve().parents[1])
        phase = "initial"
        positioned = False
        progress_time = None
        waypoint = 0
        deadline = time.monotonic() + 600
        while client.poll() is None and time.monotonic() < deadline:
            report = (directory / "runtime.log").read_text(errors="replace")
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
            if progress_time is not None and waypoint < 18 and time.monotonic() >= progress_time:
                waypoint += 1
                command(f"tp BridgeSmoke 16.5 170 {47.5 + 16 * waypoint} 0 0")
                progress_time += 15
            if bridge.poll() is not None and "BENCH disconnect" in (directory / "runtime.log").read_text(errors="replace"):
                break
            sample(phase)
            time.sleep(1)
        if client.wait(timeout=10):
            raise RuntimeError("Headless runtime fixture failed")
        report = (directory / "runtime.log").read_text(errors="replace")
        disconnect = int(re.search(r"BENCH disconnect (\d+)", report)[1])
        exit_code = bridge.wait(timeout=args.timeout)
        server_report = (directory / "pumpkin.log").read_text(errors="replace")
        route_complete = all(
            f"Teleported BridgeSmoke to 16.5, 170, {47.5 + 16 * step}" in server_report
            for step in range(1, 19)
        ) and re.search(r"BENCH traversal_end \d+ Vec3\(-170\.0, [^,]+, 3350\.0\)", report) is not None
        result = {"bridge_exit": exit_code, "exit_after_client_upper_bound_s": (time.time_ns() - disconnect) / 1e9,
                  "cpu_ticks_per_second": os.sysconf("SC_CLK_TCK"),
                  "route_progress": route_complete}
        (directory / "outcome.json").write_text(json.dumps(result, indent=2))
        if exit_code or not result["route_progress"]:
            raise RuntimeError(f"Invalid runtime benchmark run: {result}")
        print(result, flush=True)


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
    if args.mode == "traversal":
        bridge_environment["RUST_LOG"] += ",azalea_world::chunk::partial=debug"
    if args.mode == "benchmark":
        bridge_environment["RUST_LOG"] = "info"
        bridge_environment["PUMPKINBRIDGE_RUNTIME_TRACE"] = str(directory / "runtime.csv")
    with contextlib.ExitStack() as stack:
        pumpkin = start(stack, "pumpkin", ["pumpkin"], directory, environment,
                        stdin=subprocess.PIPE if args.mode in ("inventory", "traversal", "benchmark") else subprocess.DEVNULL)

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

        bridge = start(stack, "bridge", [args.bridge, "--config", str(directory / "bridge.toml"),
                       "--server", f"127.0.0.1:{mc}", "--port", str(luanti)],
                       directory, bridge_environment)
        bridge_log = directory / "bridge.log"

        def bridge_logged(message):
            return message in bridge_log.read_text(errors="replace")

        wait_for(bridge, args.timeout, lambda: bridge_logged("Waiting for client to connect"),
                 "PumpkinBridge listener")
        print(f"Luanti endpoint 127.0.0.1:{luanti}", flush=True)
        if args.mode == "manual":
            bridge.wait()
            return
        if args.mode == "benchmark":
            benchmark(args, stack, directory, environment, pumpkin, bridge, luanti)
            return
        if args.mode == "inventory":
            client = start(stack, "inventory", [
                "cargo", "test", "--release", "--locked", "--test", "pumpkin_inventory",
                "--", "--ignored", "--nocapture",
            ], directory, {**environment, "PUMPKINBRIDGE_TEST_ADDRESS": f"127.0.0.1:{luanti}"},
                cwd=Path(__file__).resolve().parents[1])
            verify_inventory(pumpkin, bridge, client, directory, args.timeout)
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["status", "manual", "smoke", "traversal", "inventory", "benchmark"])
    parser.add_argument("--bridge", default="pumpkinbridge")
    parser.add_argument("--minecraft-port", type=int, default=0)
    parser.add_argument("--java-protocol", type=int, choices=(776, 777), default=777)
    parser.add_argument("--luanti-port", type=int, default=0)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args()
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
