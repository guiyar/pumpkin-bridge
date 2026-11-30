# PumpkinBridge

PumpkinBridge is a local Git fork of BridgeTest that connects Luanti clients to
Pumpkin over the Minecraft Java protocol. Pumpkin owns the world and gameplay
state. The bridge translates packets and serves client presentation assets.

## Build and run

On x86-64 Linux, use Nix with flakes enabled. A cold cache requires network
access. See the [compatibility matrix](COMPATIBILITY.md) before choosing
a server.

```sh
nix develop
nix build
nix run . -- --server 127.0.0.1:25565 --port 30000
```

The CLI uses BridgeTest's `--server`, `--port` and `--local-only` options.
An optional `--config` points to a TOML file. The bridge listens on loopback
by default. For local offline play, connect Luanti as a valid Minecraft
username. Use the Microsoft account flow for an upstream requiring online mode.

## Local integration tests

```sh
nix develop .#integration --command python3 scripts/local-test.py status
nix develop .#integration --command python3 scripts/local-test.py manual --bridge ./result/bin/pumpkinbridge --keep
nix develop .#integration --command python3 scripts/local-test.py smoke --bridge ./result/bin/pumpkinbridge
nix develop .#integration --command xvfb-run -a python3 scripts/local-test.py traversal --bridge ./result/bin/pumpkinbridge
```

The harness starts an offline-mode Pumpkin instance on loopback with a fixed
seed, isolated world and session-specific logs. The smoke test launches the
stock Luanti client in Xvfb and waits for a MapBlock acknowledgement. Manual
testing needs a display. Connect Luanti to the endpoint printed by the harness,
then check spawn, movement across chunk boundaries, chat and disconnection.
The traversal test uses a temporary client-side Lua fixture to send chat and
toggle Luanti's built-in automatic walking after the test chunks load.
Pass `--keep` to retain the world and logs. Failed runs also retain state.
See the [original BridgeTest README and source pins](docs/UPSTREAM.md).
