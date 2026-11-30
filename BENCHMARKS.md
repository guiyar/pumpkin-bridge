# Benchmarks

Baseline measurements are pending. Record release build toolchain, upstream
pins, CPU and memory, OS, server seed, view distance, compression and workload
with each result. Use isolated Pumpkin instances and equivalent workloads
for the unmodified BridgeTest baseline and PumpkinBridge.

| Metric | Target |
| --- | --- |
| Idle bridge RSS | ≤64 MiB |
| Control translation | ≤2 ms p95 |
| MapBlock conversion before compression | ≤1 ms p95 |
| Incremental session memory at distance 8 | ≤32 MiB |
| Concurrent players | ≥32 |

Report initial load time, traversal, reconnect and resource reclamation
separately. Keep bridge processing timing separate from Pumpkin, the network
and the client renderer.

## Build validation

The initial validation ran a Nix release build, a local Cargo validation
sequence and an unmodified BridgeTest release build simultaneously on two
logical CPUs. The jobs used separate build directories and compiled overlapping
dependencies, including Azalea and Bevy ECS. The jobs ended on SIGTERM
before a build timing could be recorded. Once the Nix package builds,
`nix flake check` can reuse its output.
