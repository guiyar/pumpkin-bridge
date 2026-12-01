# Architecture

| Architecture | Source findings | Decision |
| --- | --- | --- |
| A. Standalone Rust bridge | BridgeTest already implements Luanti UDP and Minecraft Java TCP via luanti-rs and Azalea. Its packet handlers translate chunks, entities, inventory, movement and chat. Pumpkin still runs the authoritative world and the stock client can be tested directly. | Current implementation. |
| B. Native Pumpkin frontend | Pumpkin separates Java and Bedrock networking in `crates/pumpkin-protocol` and the server handles player lifecycle, chunk streaming and world access through its own state. A Luanti frontend could bypass TCP Java packet conversion but would need its own session and presentation adaptation. | Revisit when a measured bottleneck justifies integration. |
| C. Native Minecraft protocol in Luanti | Luanti's client packet handlers drive its MapBlock storage, local movement and inventory interfaces. Direct Java support could adapt prediction and rendering on the client, but would require ongoing client changes and account integration. | Revisit only if testing documents a stock-client limitation that justifies maintaining client changes. |

Translation stays in the upstream Rust modules. The bridge converts
representations and caches presentation state. Pumpkin controls persistence,
inventories, world generation, and gameplay rules. The Nix build packages
a curated texture subset from pinned Mineclonia sources. Broader build-time
extraction is tracked under [M2](ROADMAP.md#milestones).

A native Pumpkin frontend, a Luanti client fork, or an independent Minecraft
protocol stack needs measured evidence that the benefit justifies its
maintenance cost. Profile Azalea and Bevy ECS before considering replacements.
Measure CPU and allocation costs in those dependencies separately from
bridge conversion, queue wait, and network transit.

The session loop publishes one scheduled MapBlock at a time through a shared
acknowledgement window. The bridge caps its light cache and event relay.
Azalea can still buffer events before the relay observes them. The current
[measurements](BENCHMARKS.md#control-timing-with-the-shared-terrain-window)
identify relay delay as an area to investigate.
