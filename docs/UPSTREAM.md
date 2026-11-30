# Upstream sources and history

| Component | Revision | Role |
| --- | --- | --- |
| [BridgeTest](https://codeberg.org/l-koehler/bridgetest/src/commit/093807327ea75fbaff91ee3f5dc56c83dbe2efdd/README.md) | `093807327ea75fbaff91ee3f5dc56c83dbe2efdd` | Git ancestor and original README, including media attribution. MPL-2.0. |
| [Pumpkin](https://github.com/Pumpkin-MC/Pumpkin/tree/8d0d0d311778cb0aecb5fc957d571a38f286fda0) | `8d0d0d311778cb0aecb5fc957d571a38f286fda0` | Java 26.2, protocol 776. Nix provisions the official x86-64 Linux musl release with its SHA-256. GPL-3.0. |
| [Luanti](https://github.com/luanti-org/luanti/tree/4f8b52c93f466344feda1cc07c9391d841a7fbb6) | `4f8b52c93f466344feda1cc07c9391d841a7fbb6` | Unmodified Luanti client, protocol 52. LGPL-2.1-or-later engine. |
| [Mineclonia](https://codeberg.org/mineclonia/mineclonia) | `a7cfd9e89cd444e0add7264312d92848862ed892` | Curated terrain and item textures. The build includes upstream legal, credits and mod-specific media notices. |
| [Azalea](https://github.com/azalea-rs/azalea/tree/d3f0ed613c07c9dcf6046271a6b721553ac39034) | `d3f0ed613c07c9dcf6046271a6b721553ac39034` | Java session, packet and registry implementation for 26.3. The build generates item definitions from this same registry. |
| [Historical Azalea fork](https://github.com/l-koehler/azalea) | `c5e645e47b00f31fd1ead5e08bcee3ee750526ff` | BridgeTest's locked Java session, packet and registry implementation for 26.2. |
| [luanti-rs](https://github.com/l-koehler/luanti-rs) | `127f3900e2ad43396870d4a81b41b2fdc86de2f6` | BridgeTest's locked downstream protocol and serialization implementation. |

Rust comes from rust-overlay's
prebuilt 2026-11-29 nightly because the pinned Azalea sources use
`min_specialization`, `adt_const_params`, and `generic_const_items`.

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

## Azalea fork audit

The fork-specific changes at `c5e645e4` are the stonecutter stack decoder
(`d73839a5`) and swimming (`0f7302b1`). The other commits since the old
registry pin are upstream changes or merges from that branch.

| Change | Classification | Protocol 777 disposition |
| --- | --- | --- |
| Stonecutter stack result | Essential, replaced upstream | Azalea now decodes the nonempty result as `ItemStackTemplate`. The bridge uses its item and count and matches the synchronized ingredient set. |
| Walking, collision and fluid flow | Essential, reused upstream | Continue using Azalea's movement functions and fluid-height/flow physics. |
| Swimming pose and sprint transitions, fluid at eye level, pitch-directed swim travel | Essential for swimming parity | The official pin still has an empty `update_swimming`. The public input methods cover movement intent, but cannot restore the missing travel and pose systems on their own. Swimming parity needs a targeted contribution or a separately tested bridge-side system. |
| Cursor and inventory state IDs | Essential, retained bridge logic | The bridge applies authoritative cursor and resync packets through the public ECS. These fixes are independent of the historical Azalea fork. |
| 776 decoder differences and compiler workarounds | Obsolete for the active port | The pinned 777 stack supplies the current wire types and uses the pinned nightly. |

The reproducible 776 bridge is commit `dea2bc50c88b17f1d1ee5129613cdcd491af7d7b`.
Use its own flake lock, bridge package and integration shell in a separate
Git worktree. Its README gives the graphical traversal command.
