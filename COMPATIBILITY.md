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

The Xvfb smoke test used stock Luanti 5.18.0 with isolated Pumpkin 26.2.
Luanti completed login, reached `ClientReady` and acknowledged a translated
MapBlock. The client substituted dummy images for missing HUD and world
textures. Traversal, gameplay and online authentication remain unverified.
The bridge retains upstream's single-session lifecycle.
