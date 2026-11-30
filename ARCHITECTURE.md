# Architecture

| Architecture | Source findings | Decision |
| --- | --- | --- |
| A. Standalone Rust bridge | BridgeTest already implements Luanti UDP and Minecraft Java TCP via luanti-rs and Azalea. Its packet handlers translate chunks, entities, inventory, movement and chat. Pumpkin still runs the authoritative world and the stock client can be tested directly. | Selected for the first integration. |
| B. Native Pumpkin frontend | Pumpkin separates Java and Bedrock networking in `crates/pumpkin-protocol` and the server handles player lifecycle, chunk streaming and world access through its own state. A Luanti frontend could bypass TCP Java packet conversion but would need its own session and presentation adaptation. | Revisit when a measured bottleneck justifies integration. |
| C. Native Minecraft protocol in Luanti | Luanti's client packet handlers drive its MapBlock storage, local movement and inventory interfaces. Direct Java support could adapt prediction and rendering on the client, but would require ongoing client changes and account integration. | Revisit specific stock-client limitations after testing A. |

Translation stays in the upstream Rust modules. The bridge converts
representations and can cache presentation state. Pumpkin alone controls
persistence, inventories, world generation and other gameplay rules. Mineclonia
asset extraction happens in the Nix build.

Initial inspection found a serial session, an unbounded event receiver,
synchronous chunk work on the session loop and a light cache without a hard
bound. Measure the baseline before optimising them.
