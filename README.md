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
`--server` accepts a hostname or an IP address and defaults to port 25565.
An optional `--config` points to a TOML file. The bridge listens on loopback
by default. For local offline play, connect Luanti as a valid Minecraft
username. Use the Microsoft account flow for an upstream requiring online mode.

## Local integration tests

Use Cargo's persistent `target/` directory during development. A source
edit can reuse the release dependencies. Use `nix build` to validate the
sandboxed distribution package.

```sh
nix develop --command cargo build --release --locked
nix develop --command python3 scripts/local-test.py status
nix develop --command python3 scripts/local-test.py manual --bridge ./target/release/bridgetest --keep
nix develop --command python3 scripts/local-test.py smoke --bridge ./target/release/bridgetest
nix develop --command xvfb-run -a python3 scripts/local-test.py traversal --bridge ./target/release/bridgetest
nix develop --command python3 scripts/local-test.py inventory --bridge ./target/release/bridgetest
nix develop --command xvfb-run -a python3 scripts/local-test.py sessions --bridge ./target/release/bridgetest
```

The harness starts an offline-mode Pumpkin instance on loopback with a fixed
seed, isolated world and session-specific logs. The smoke test launches the
stock Luanti client in Xvfb and waits for a MapBlock acknowledgement. Manual
testing needs a display. Connect Luanti to the endpoint printed by the harness,
then check spawn, movement across chunk boundaries, chat and disconnection.
The traversal test uses a temporary client-side Lua fixture to send chat and
toggle Luanti's built-in automatic walking after the test chunks load.
The headless inventory test moves an ingredient, crafts an item, checks
Pumpkin's authoritative result, and verifies a server-initiated kick.
Pass `--keep` to retain the world and logs. Failed runs also retain state.
See the [original BridgeTest README and source pins](docs/UPSTREAM.md).
