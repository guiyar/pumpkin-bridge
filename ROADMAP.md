# Roadmap

## Progress

- 2026-11-30. Established the local harness and migrated to the canonical
  BridgeTest history. See the [migration record](docs/UPSTREAM.md).
- 2026-11-30. Switched to packaged tools where compatible and verified the
  isolated server status paths. See [compatibility](COMPATIBILITY.md).
- 2026-11-30. Tested merging the protocol 777 Azalea candidate
  `d3f0ed613c07c9dcf6046271a6b721553ac39034` with the BridgeTest fork.
  The trial found conflicts in movement, fluids, inventory and recipes.
  The current dependency pin remains in place.
- 2026-11-30. Built and tested the release package in the Nix sandbox.
  The [graphical traversal result](COMPATIBILITY.md) satisfies the M1
  connection criterion for the pinned pair.

## Milestones

- M0. Complete the unmodified BridgeTest release build and baseline metrics.
- M1. Complete for the pinned pair. Porting the Java client to protocol 777
  remains follow-up work to retire the historical Pumpkin override.
- M2. Expand the curated Mineclonia texture subset to nodes, items, entities,
  geometry and sounds. Measure coverage and reproducibility.
- M3. Verify and improve basic survival transactions against Pumpkin.
- M4. Validate entity sync, multiplayer and dimension transitions.
- M5. Profile translation, bound queues and caches, and run stability tests.
- M6. Reevaluate the native frontends using measured results.
