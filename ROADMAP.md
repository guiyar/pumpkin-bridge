# Roadmap

## Progress

- 2026-11-30. Established the local harness and migrated to the canonical
  BridgeTest history. See the [migration record](docs/UPSTREAM.md).
- 2026-11-30. Switched to packaged tools where compatible and verified the
  isolated server status paths. See [compatibility](COMPATIBILITY.md).
- 2026-11-30. Moved to upstream Azalea for protocol 777 after the merge
  trial with the 776 fork found conflicts in movement, fluids, inventory and
  recipes. The port reuses upstream registry types for items and recipes.
- 2026-11-30. Built and tested the release package in the Nix sandbox.
  The [graphical traversal result](COMPATIBILITY.md) satisfies the M1
  connection criterion for the historical 776 pair.
- 2026-12-01. Passed the [stock-client traversal](COMPATIBILITY.md) on 777.
  See the [Azalea fork audit](docs/UPSTREAM.md#azalea-fork-audit)
  for the remaining swimming parity work.
- 2026-12-01. Passed the protocol 777 [graphical session suite](COMPATIBILITY.md#session-correctness-on-protocol-777)
  for cold terrain, sequential reconnects and gameplay cancellation.

## Milestones

- M0. Closed. Three PumpkinBridge runtime runs and three upstream BridgeTest
  idle measurements are recorded. BridgeTest built successfully, then
  panicked before ClientReady in every run. Connected upstream measurements
  are unavailable. See [runtime baseline](BENCHMARKS.md#runtime-baseline).
- M1. Ground traversal verified on 776 and 777. Swimming parity remains open.
- M2. Expand the curated Mineclonia texture subset to nodes, items, entities,
  geometry and sounds. Measure coverage and reproducibility.
- M3. Verify and improve basic survival transactions against Pumpkin.
- M4. Validate entity sync, multiplayer and dimension transitions.
- M5. Profile translation, bound queues and caches, and run stability tests.
- M6. Reevaluate the native frontends using measured results.
