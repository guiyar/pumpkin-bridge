# Compatibility

| Component | Protocol | Evidence |
| --- | --- | --- |
| Bridge Java client | Java 26.2 (776) | Pinned Azalea packet definitions. |
| Nixpkgs Pumpkin | Java 26.3 (777) only | Generated server packet table and isolated status response. |
| Historical Pumpkin release | Java 26.2 (776) | Historical packet table and isolated status response. |
| Nixpkgs Luanti 5.18.0 | Client range includes 52 | Packaged client launches. The bridge selects protocol 52 and map format 29. |

- `default` uses Nixpkgs Pumpkin and Luanti.
- `integration` uses the historical Pumpkin release with Nixpkgs Luanti.
- `baseline` also pins the historical Luanti source for comparison with BridgeTest.

With stock Luanti 5.18.0 and isolated Pumpkin 26.2, the traversal test
verified login and spawn, a MapBlock acknowledgement, round-trip chat,
an absolute teleport, a grounded survival crossing of the `z=48` chunk
boundary and a client-initiated disconnect.

The fixture loads both route chunks in spectator mode before testing survival
movement. Earlier runs observed falling through terrain when teleporting into
chunks that had yet to arrive. Luanti substitutes dummy images for missing
HUD and terrain textures. The bridge runs one session per process. An
aborted trial exposed an inventory refresh panic when Pumpkin closed the
connection. Online authentication and sustained traversal need coverage.
