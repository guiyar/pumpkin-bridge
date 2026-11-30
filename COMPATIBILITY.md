# Compatibility

| Layer | Pin | Evidence |
| --- | --- | --- |
| Pumpkin | Java 26.2, protocol 776 | Pinned source and isolated Java status response. |
| BridgeTest Java client | Java 26.2, protocol 776 | Pinned Azalea source and Cargo.lock. |
| Stock Luanti | Protocol 52, map format 29 | Pinned client and bridge source. Graphical smoke validation is pending. |
| Mineclonia | Curated core textures | Pinned source. Coverage is limited to the manifest in assets/mineclonia-textures.tsv. |

The standalone bridge retains upstream's single-session lifecycle. Account
authentication, terrain traversal, gameplay operations, dimensions and
multiplayer require runtime verification. See [upstream pins](docs/UPSTREAM.md).
