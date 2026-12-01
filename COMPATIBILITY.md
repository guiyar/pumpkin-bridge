# Compatibility

| Component | Protocol | Evidence |
| --- | --- | --- |
| Bridge Java client | Java 26.3 (777) | Pinned Azalea packet definitions and registry regression. |
| Nixpkgs Pumpkin | Java 26.3 (777) only | Generated server packet table and isolated status response. |
| Historical Pumpkin release | Java 26.2 (776) | Historical packet table and isolated status response. |
| Nixpkgs Luanti 5.18.0 | Client range includes 52 | Packaged client launches. The bridge selects protocol 52 and map format 29. |

- The default shell uses Nixpkgs Pumpkin and Luanti.
- `baseline` provisions the historical pair for comparison with the 776-era BridgeTest.

With stock Luanti 5.18.0
and isolated Nixpkgs Pumpkin 26.3 on protocol 777, the graphical traversal
reached ClientReady, acknowledged a MapBlock, completed round-trip chat,
applied a teleport, crossed the `z=48` chunk boundary in survival mode, and
disconnected cleanly. Pumpkin confirmed the crossing and removed the player.

The headless Luanti protocol fixture moved one of two oak logs into the
player crafting grid, observed a four-plank preview, and took the result.
The downstream inventory showed four planks and one remaining log with an
empty crafting grid. Pumpkin independently confirmed the four planks.
Pumpkin then kicked the player, the downstream connection closed, and the
bridge returned to its listener.

With stock Luanti 5.18.0 and isolated Pumpkin 26.2, the traversal test
verified login and spawn, a MapBlock acknowledgement, round-trip chat,
an absolute teleport, a grounded survival crossing of the `z=48` chunk
boundary and a client-initiated disconnect.

## Session correctness on protocol 777

The incremental release build and 13 unit tests passed.

Stock Luanti 5.18.0 under Xvfb passed the `sessions` fixture against isolated
Nixpkgs Pumpkin 26.3. The bridge resolved `localhost`, waited for the
destination MapBlocks to be acknowledged at spawn and after a remote
survival teleport, and restored movement. Client position samples stayed
on the platform and Pumpkin confirmed traversal. A separate session prepared
the server-side platform. The player under test started with a fresh map
and received the remote destination only after teleporting.

The same listener accepted new sessions after both a client quit and a
Pumpkin kick. SIGTERM during gameplay disconnected the last client, Pumpkin
removed the player, and the test rebound the UDP port. The harness checked
the bridge log for task panics and cleanup failures. Shutdown allows a short
grace period for the pinned Luanti transport's detached peer task. Timing
with an unresponsive peer and cancellation during login remain unverified.

The separate `dimension` fixture passed on protocol 777. Stock Luanti
acknowledged a 432-MapBlock reset across multiple windows before the bridge
released the player's position in the Nether.

The older traversal fixture preloads its route in spectator mode. Its results
cover chat and a survival chunk crossing.

Luanti substitutes dummy images for missing HUD and terrain textures. The
protocol 777 Azalea pin lacks the old fork's experimental swimming physics.
Placeholder blocks use the registry's base collision shapes. Some shapes vary
with position or entity context in Minecraft, which the placeholder cannot
represent. Online authentication and sustained player-driven traversal need
coverage. The [headless benchmark](BENCHMARKS.md#runtime-baseline) covers
sustained chunk streaming using server-directed relocations.
