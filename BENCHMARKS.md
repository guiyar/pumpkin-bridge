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

The Crane package keeps release dependency artifacts in a separate Nix store
output. Changes to bridge source and embedded data rebuild the package while
reusing the dependency output. Changes to dependencies, the toolchain or
shared build settings can invalidate it. Cargo builds in the development shell
continue to use the working tree's `target/` directory.

On the same two-CPU host, the first successful Crane package build took
41m 38s with the dependency output absent. A second build after adding a
comment to a Rust source file took 2m 41s. The dependency derivation was
identical, and the second build compiled only the bridge and its test
targets. Both builds passed all ten unit tests.

The initial validation ran a Nix release build, a local Cargo validation
sequence and an unmodified BridgeTest release build simultaneously on two
logical CPUs. The jobs used separate build directories and compiled overlapping
dependencies, including Azalea and Bevy ECS. The jobs ended on SIGTERM
before a build timing could be recorded. Once the Nix package builds,
`nix flake check` can reuse its output.

A later incremental Cargo check finished in 9m 23s. The dependency's
`minecraft-data-rs` build script resolved its data by cloning a Git
repository. After replacing that step with a pinned Nix input, the offline
incremental check finished in 2m 34s. These runs had different cache states,
so they do not establish a clean-build speedup.

The sandboxed Nix release compile took 34m 28s on the two-CPU host. The
release test executable took another 35s to build. Both tests passed.

The first protocol 777 release compile took 45m 03s on the same host, with
one Nix build job and two Cargo compiler jobs. That excludes fetching and
vendoring the new Azalea pin. The release test executable took another 43s.
Pumpkin and Luanti used the existing Nixpkgs binaries.
