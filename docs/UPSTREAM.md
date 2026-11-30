# Upstream sources and history

| Component | Revision | Role |
| --- | --- | --- |
| [BridgeTest](https://codeberg.org/l-koehler/bridgetest/src/commit/093807327ea75fbaff91ee3f5dc56c83dbe2efdd/README.md) | `093807327ea75fbaff91ee3f5dc56c83dbe2efdd` | Git ancestor and original README, including media attribution. MPL-2.0. |
| [Pumpkin](https://github.com/Pumpkin-MC/Pumpkin/tree/8d0d0d311778cb0aecb5fc957d571a38f286fda0) | `8d0d0d311778cb0aecb5fc957d571a38f286fda0` | Java 26.2, protocol 776. Nix provisions the official x86-64 Linux musl release with its SHA-256. GPL-3.0. |
| [Luanti](https://github.com/luanti-org/luanti/tree/4f8b52c93f466344feda1cc07c9391d841a7fbb6) | `4f8b52c93f466344feda1cc07c9391d841a7fbb6` | Unmodified Luanti client, protocol 52. LGPL-2.1-or-later engine. |
| [Mineclonia](https://codeberg.org/mineclonia/mineclonia) | `a7cfd9e89cd444e0add7264312d92848862ed892` | Curated terrain and item textures. The build includes upstream legal, credits and mod-specific media notices. |
| [Azalea fork](https://github.com/l-koehler/azalea) | `c5e645e47b00f31fd1ead5e08bcee3ee750526ff` | BridgeTest's locked Java session, packet and registry implementation for 26.2. |
| [Azalea upstream](https://github.com/azalea-rs/azalea) | `6249c295d353b9b3ef68f665b311cba39211fd19` | BridgeTest's original build-time registry dependency. PumpkinBridge uses the identical registry crate from the runtime fork to avoid a Nix vendoring collision. |
| [luanti-rs](https://github.com/l-koehler/luanti-rs) | `127f3900e2ad43396870d4a81b41b2fdc86de2f6` | BridgeTest's locked downstream protocol and serialization implementation. |
| [minecraft-data](https://github.com/PrismarineJS/minecraft-data/tree/58d24389309b26db59454cf8b7813ad688beeb55) | `58d24389309b26db59454cf8b7813ad688beeb55` | MIT. The same 26.1 item, block and food tables selected by BridgeTest, fetched by Nix. |

The old data crate declared a 2024 commit. Its cloned worktree held newer
tables despite the detached HEAD. The three table blobs at the new pin match
the data the old build actually used.

Rust comes from rust-overlay's
prebuilt 2026-11-29 nightly because the pinned Azalea sources use
`min_specialization`, `trait_alias`, and `generic_const_items`.

## Repository migration

PumpkinBridge's first local working tree held copied source from the GitHub
mirror at the revision above. A full clone of the canonical Codeberg repository
confirmed the same object, including upstream author and committer metadata.
The local `main` branch was rebuilt on the canonical commit, preserving all
297 commits reachable from that base and the secondary
`upstream/luanti-protocol` branch. The original Nix commit was cherry-picked
and the remaining project files were reapplied as focused commits.

The original local history and working tree are preserved on
`archive/pre-fork` (`f439803`). Comparing that snapshot with migrated
`main` confirmed that project code, lockfiles, mappings, test harness and the
license were retained. The migration restored upstream README and scripts,
preserved hidden-file ignore rules and normalized two trailing blank lines.
No remote repository was created or updated.

`upstream` points to Codeberg and `origin` points to
`ssh://forgejo@server.local/steve/pumpkin-bridge.git`.
