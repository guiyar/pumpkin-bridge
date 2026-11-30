"""Run a pinned Pumpkin instance and optionally a stock Luanti smoke test."""

import argparse
import contextlib
import json
import os
from pathlib import Path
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


def start(stack, name, command, directory, environment):
    log = stack.enter_context((directory / f"{name}.log").open("wb"))
    process = subprocess.Popen(command, cwd=directory, env=environment,
                               stdin=subprocess.DEVNULL, stdout=log,
                               stderr=subprocess.STDOUT, start_new_session=True)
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
""")
    (directory / "bridge.toml").write_text("[net]\nlocal_only = true\n")
    environment = {**os.environ, "XDG_DATA_HOME": str(directory / "data"),
                   "XDG_CONFIG_HOME": str(directory / "config"),
                   "XDG_CACHE_HOME": str(directory / "cache"),
                   "MINETEST_USER_PATH": str(directory / "luanti-user"),
                   "RUST_LOG": "bridgetest=debug"}
    with contextlib.ExitStack() as stack:
        pumpkin = start(stack, "pumpkin", ["pumpkin"], directory, environment)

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
                       directory, environment)
        bridge_log = directory / "bridge.log"

        def bridge_logged(message):
            return message in bridge_log.read_text(errors="replace")

        wait_for(bridge, args.timeout, lambda: bridge_logged("Waiting for client to connect"),
                 "PumpkinBridge listener")
        print(f"Luanti endpoint 127.0.0.1:{luanti}", flush=True)
        if args.mode == "manual":
            bridge.wait()
            return

        config = directory / "luanti.conf"
        config.write_text("enable_sound = false\nvideo_driver = opengl\n")
        client = start(stack, "luanti", ["xvfb-run", "-a", "luanti", "--go", "--address",
                       "127.0.0.1", "--port", str(luanti), "--name", "BridgeSmoke",
                       "--password", "local-fixture", "--config", str(config)],
                       directory, environment)
        wait_for(client, args.timeout, lambda: bridge_logged("Got C2S ClientReady"),
                 "graphical Luanti ClientReady")
        wait_for(client, args.timeout, lambda: bridge_logged("Luanti acknowledged a MapBlock"),
                 "first acknowledged MapBlock")
        if bridge.poll() is not None or pumpkin.poll() is not None:
            raise RuntimeError("A server exited during the smoke test")
        print("Stock Luanti reached ClientReady and acknowledged a MapBlock", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["status", "manual", "smoke"])
    parser.add_argument("--bridge", default="pumpkinbridge")
    parser.add_argument("--minecraft-port", type=int, default=0)
    parser.add_argument("--java-protocol", type=int, choices=(776, 777), default=776)
    parser.add_argument("--luanti-port", type=int, default=0)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args()
    if os.path.sep in args.bridge:
        args.bridge = str(Path(args.bridge).resolve())
    # Nix develop may remove its own TMPDIR when the shell exits.
    state_root = os.environ.get("PUMPKINBRIDGE_STATE_ROOT", "/tmp")
    directory = Path(tempfile.mkdtemp(prefix="pumpkinbridge-", dir=state_root))
    keep = args.keep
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
