# Compatibility

| Component | Protocol | Evidence |
| --- | --- | --- |
| Bridge Java client | Java 26.3 (777) | Pinned Azalea packet definitions and registry regression. |
| Nixpkgs Pumpkin | Java 26.3 (777) only | Generated server packet table and isolated status response. |
| Historical Pumpkin release | Java 26.2 (776) | Historical packet table and isolated status response. |
| Nixpkgs Luanti 5.18.0 | Client range includes 52 | Packaged client launches. The bridge selects protocol 52 and map format 29. |

- The default shell uses Nixpkgs Pumpkin and Luanti.
- `baseline` provisions the historical pair for comparison with the 776-era BridgeTest.

An incremental release build passed eight tests. With stock Luanti 5.18.0
and isolated Nixpkgs Pumpkin 26.3 on protocol 777, the graphical traversal
reached ClientReady, acknowledged a MapBlock, completed round-trip chat,
applied a teleport, crossed the `z=48` chunk boundary in survival mode, and
disconnected cleanly. Pumpkin confirmed the crossing and removed the player.

The headless Luanti protocol fixture moved one of two oak logs into the
player crafting grid, observed a four-plank preview, and took the result.
The downstream inventory showed four planks and one remaining log with an
empty crafting grid. Pumpkin independently confirmed the four planks.
Pumpkin then kicked the player, the downstream connection closed, and the
bridge exited successfully.

With stock Luanti 5.18.0 and isolated Pumpkin 26.2, the traversal test
verified login and spawn, a MapBlock acknowledgement, round-trip chat,
an absolute teleport, a grounded survival crossing of the `z=48` chunk
boundary and a client-initiated disconnect.

The fixture loads both route chunks in spectator mode before testing survival
movement. Earlier runs observed falling through terrain when teleporting into
chunks that had yet to arrive. Luanti substitutes dummy images for missing
HUD and terrain textures. The bridge runs one session per process. The
protocol 777 Azalea pin lacks the old fork's experimental swimming physics.
Placeholder blocks use the registry's base collision shapes. Some shapes vary
with position or entity context in Minecraft, which the placeholder cannot
represent. Online authentication and sustained traversal need coverage.
