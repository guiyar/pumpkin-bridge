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

The near-term goal is a reliable, efficient standalone bridge for the
Nixpkgs Pumpkin server. Prioritize the correctness and resource limits
needed for complete Mineclonia integration.

- M0. Closed. Three PumpkinBridge runtime runs and three upstream BridgeTest
  idle measurements are recorded. BridgeTest built successfully, then
  panicked before ClientReady in every run. Connected upstream measurements
  are unavailable. See [runtime baseline](BENCHMARKS.md#runtime-baseline).
- M1. Ground traversal verified on 776 and 777. The protocol 777 session
  fixture covers cold spawn and teleport, terrain-gated movement, ordinary
  hostname resolution through `localhost`, and reconnect after quit or kick.
  See [session compatibility](COMPATIBILITY.md#session-correctness-on-protocol-777).
  - [ ] Exercise cancellation during login and cleanup after an unresponsive
    peer. Check that tasks and sockets are released and that events from the
    previous session cannot reach the next one. Use the graphical harness
    alongside the existing cold-terrain tests.
  - [ ] Replace remaining network-reachable panic paths, including those
    in the pinned transport's detached tasks, with controlled errors.
    The inventory-refresh disconnect regression already has coverage.
  - [ ] Finish replacing unchecked coordinate narrowing with checked
    conversions. Test terrain, movement, and interaction boundaries.
  - Related follow-ups
    - [ ] Reproduce Luanti Register timeouts with a blank and a nonempty
      password. Validate the stashed idle-peer timeout change and verify that
      a subsequent registration succeeds on the same listener.
    - [ ] Reproduce the separate in-game Luanti timeout while Pumpkin remains
      connected. Identify where downstream progress stops and verify recovery
      without a bridge restart.
    - [ ] Verify swimming parity and movement reconciliation in fluids.
- M2. Generate and package Mineclonia presentation assets.
  - [ ] Prototype a reproducible build-time extraction of registered
    Mineclonia nodes, items, aliases, geometry, textures, animations, and
    relevant metadata. Isolate any Luanti and Lua execution to extraction.
    Keep Pumpkin authoritative during production gameplay.
  - [ ] Generate deterministic block-state, item, and media mappings with
    pinned inputs. Keep curated overrides for exceptions and preserve
    useful BridgeTest geometry and definitions.
  - [ ] Generate a coverage report for mapped block states and items,
    missing textures, models and sounds, approximate geometry, unsupported
    states, and the `HeartDisplay` variants removed in `3953fc2`.
  - [ ] Provide explicit fallback assets and package the complete required
    media bundle with upstream licenses and attribution.
  - [ ] Verify reproducible output and test a stock Luanti session from a
    fresh user directory using the packaged bundle. Run the test without
    pre-existing BridgeTest assets or proprietary Minecraft textures.
- M3. Verify and improve basic survival transactions against Pumpkin.
  - [ ] Test block breaking and placement against Pumpkin. Assert the
    authoritative block and inventory outcomes for accepted and rejected
    actions.
  - [ ] Verify that change-driven inventory refreshes cover predicted clicks,
    recipe previews, container properties, and open and close transitions.
  - Related follow-up
    - [ ] Use that evidence to decide whether the one-second refresh fallback
      can be removed.
- M4. Validate entity sync, multiplayer and dimension transitions.
  - [ ] Gate shared or externally accessible listeners on authenticated
    downstream clients and explicit per-session upstream identities.
    Prevent downstream clients from inheriting a configured Microsoft
    account. Verify that unauthorized connections cannot use it.
  - [ ] Extend the 432-MapBlock Nether reset test to round trips between
    dimensions and transitions with pending terrain. Verify that obsolete
    terrain, entity, and particle state cannot survive the transition.
- M5. Bound resource use and improve responsiveness and reliability under
  sustained load. Use profiling and stability tests to verify improvements.
  The capped lighting cache, bounded event relay, and MapBlock acknowledgement
  window are implemented. See [resource and timing measurements](BENCHMARKS.md#bounded-light-cache-and-event-queue).
  - [ ] Keep loopback as the default and enforce the external-listener gate.
    Add a binding regression test. Keep integration and development
    fixtures on isolated, offline-mode Pumpkin instances.
  - [ ] Bound packet allocations and decompressed payloads at the bridge
    and dependency boundaries. Add malformed-input and limit tests for both
    protocols, including truncated data and oversized declared lengths.
  - [ ] Measure Azalea's producer backlog and dependency-owned downstream
    buffering under burst and stalled-peer workloads. Verify overload and
    ACK-stall cleanup, including reconnects. Preserve authoritative packet
    order and end overloaded sessions without silently dropping packets.
    Verify light-cache eviction and bounded memory across long traversal,
    unloads, and dimension changes.
  - [ ] Run repeated traversal and reconnects in one bridge process. Track
    live allocations and retained RSS after disconnect to distinguish
    unreclaimed session state from allocator retention.
  - [x] Profile bridge relay and terrain scheduling. Preserve world event
    order and keep chat responsive while terrain is pending. Compare
    control progress and initial load across repeated runs.
    See [scheduling measurements](BENCHMARKS.md#terrain-scheduling-stage-measurements).
  - [ ] Resolve the remaining control latency outliers and measure the
    time inside Azalea's producer queue and Luanti's transport, including
    serialization and compression. The current MapBlock acknowledgement
    measurement combines downstream stages. Attribute CPU and allocations
    to bridge code, Azalea, and Bevy ECS before proposing replacements.
  - [ ] Remove duplicate chunk decoding where an Azalea snapshot can be tied
    to the matching packet and world. Reduce remaining world and lighting
    copies and benchmark uniform-section fills against the reference output.
  - [ ] Replace full-section reconstruction for sparse updates where
    downstream packet ordering can be preserved. Reconcile particle
    spawners from changed positions and avoid scanning sections that cannot
    contain affected spawners. Test sparse update ordering and unloading
    across a chunk boundary, checking Pumpkin's block state and the bridge's
    cache and client update behavior.
  - [ ] Evaluate parallel conversion if profiling shows a remaining need.
    Require bounded jobs, ordered publication, and stale-work invalidation
    on unload, teleport, dimension change, and disconnect.
- M6. Reevaluate the alternative frontends if the evidence meets the
  [architecture criteria](ARCHITECTURE.md).

## Regression coverage

Keep extending `scripts/local-test.py`. Use Pumpkin's state, command results,
or logs for authoritative gameplay assertions. Use client or bridge evidence
for rendering, downstream delivery, and internal cache limits.

| Coverage | Evidence and remaining work |
| --- | --- |
| Cold spawn and teleport, sequential reconnect, upstream kick and downstream quit | Passed on protocol 777 in `sessions`. Login cancellation and stalled-peer cases remain open under M1. |
| Sustained traversal | The 18-waypoint `benchmark` passed with Pumpkin confirming teleports. Sustained player-driven traversal and explicit chunk-unload assertions remain open under M5. |
| Breaking, placement, and sparse updates | Authoritative regression cases remain open under M3 and M5. |
| Inventory transactions | `inventory` passed crafting with Pumpkin confirming the result. Further transaction cases remain open under M3. |
| Cache limits and coordinates | Unit tests cover the light-cache cap and eviction, negative light lookup, and out-of-range terrain inputs. Long-run cache reclamation and additional coordinate boundaries remain open under M5 and M1. |
| Malformed input | Unit coverage includes a truncated light layer. Broader packet allocation and decompression cases remain open under M5. |

- [ ] Publish reproducible Nix validation commands or wire them into CI.
  Run offline unit checks separately from isolated network and graphical
  fixtures. Record the revision, protocol, and outcome for each run.
  Explicitly mark cases that were skipped or never executed.
