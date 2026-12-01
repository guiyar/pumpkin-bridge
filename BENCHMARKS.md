# Benchmarks

## Runtime baseline

Comparison revisions are BridgeTest
`093807327ea75fbaff91ee3f5dc56c83dbe2efdd` (Pumpkin Java 776) and PumpkinBridge
`4a1612f6d3264fd66660994314de5b8c8d2ab7a2` (Nixpkgs Pumpkin Java 777).
The benchmark uses the pinned Rust nightly, two logical CPUs on an AMD
A6-9225, 7,576,124 KiB of RAM and NixOS 26.11 with Linux 6.18.65. Fresh loopback worlds use
seed `314159265`, view distance 8 and simulation distance 4.
Both resolved Java configurations enabled compression at threshold 256
bytes and level 4.

From the checkout, build the ignored headless fixture and instrument the
two bridge sources in temporary directories. The upstream build expects a
local minecraft-data clone containing its crate's locked data commit.

```sh
nix develop --command cargo test --release --locked --test pumpkin_inventory --no-run
nix develop .#baseline --command bash scripts/build-runtime-upstream.sh /tmp/pb-runtime-upstream "$HOME/.cache/minecraft-data"
current=$(mktemp -d)
git archive 4a1612f6 | tar -xf - -C "$current"
nix develop --command python3 scripts/instrument-runtime.py "$current"
nix build "path:$current" --max-jobs 1 --out-link /tmp/pb-runtime-current-result
historical_pumpkin=$(nix develop .#baseline --command sh -c 'command -v pumpkin')
PUMPKINBRIDGE_STATE_ROOT=$(mktemp -d) nix develop --command bash scripts/run-runtime-baseline.sh \
  /tmp/pb-runtime-current-result/bin/pumpkinbridge /tmp/pb-runtime-upstream/target/release/bridgetest "$historical_pumpkin"
```

Each retained run has `process.csv` (bridge RSS and CPU ticks), `runtime.csv`
(bridge-local timing and queue/cache samples), `runtime.log` (client terrain
timing and phases), and the server and bridge logs. Run
`nix develop --command python3 scripts/summarize-runtime.py RUN_DIRECTORY`
to summarize these samples. The client is headless, so terrain time includes
server and loopback delivery but excludes graphical rendering. Bridge-local
conversion and control timings do not include network transit. Both bridges
exit at disconnect, so post-session reclamation is measured as process teardown.

### Protocol 777 pilot (incomplete)

This run used one chat packet per second and held forward movement during
traversal. Pumpkin applied its chat spam limit after 265 messages, ending
the run early. The bridge then panicked when reading a removed position
component. The pilot does not establish clean teardown or a paired baseline.
The paired harness sends chat every five seconds and uses 18 console
teleports, 16 blocks apart and 15 seconds apart, for repeatable chunk
traversal. That workload measures chunk streaming under relocation.

| Phase | Samples | Median RSS (MiB) | Peak RSS (MiB) | RSS change (MiB) | Mean CPU (cores) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Idle | 30 | 14.73 | 14.73 | 0.00 | 0.000 |
| Connected | 59 | 233.03 | 270.70 | 87.83 | 0.227 |
| Traversal, interrupted | 205 | 274.58 | 274.58 | 3.88 | 0.168 |

| Bridge-local region | Samples | p50 (ns) | p95 (ns) |
| --- | ---: | ---: | ---: |
| MapBlock conversion | 8,442 | 26,405 | 44,556 |
| Movement handler | 5,247 | 53,710 | 62,403 |
| Chat handler | 265 | 3,708 | 7,958 |

First MapBlock arrived 138,342,479 ns after ClientReady. The 3 × 3
footprint took 5,617,411,594 ns. Conversion throughput was 12,814.54
MapBlocks per second of measured conversion time. The sampled upstream
queue peaked at 271 events. The light cache grew from 24 to 8,352 sections,
with 68,419,584 bytes of light payload at peak. Last observed RSS was
287,920,128 bytes. The retained pilot logs and raw CSVs are in
`/tmp/pumpkinbridge-4yw18jz_`.

### Three protocol 777 repetitions

Each run reached the last waypoint after 288 blocks of horizontal
relocation. Pumpkin logged all 18 teleports and the headless client
reported the final X/Z coordinates. The original validator rejected these
runs because its extra console selector produced no marker. The retained
logs establish the route, and the harness now checks those confirmations.
All three processes exited with status 0.

| Run | Idle median/peak RSS (MiB) | Connected median/peak RSS (MiB) | Traversal median/peak RSS (MiB) | Traversal RSS growth (MiB) | Mean CPU, idle/connected/traversal (cores) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 777-1 | 14.71 / 14.71 | 233.29 / 271.30 | 302.68 / 348.57 | 77.27 | 0.000 / 0.221 / 0.160 |
| 777-2 | 14.72 / 14.72 | 237.21 / 269.76 | 301.14 / 347.17 | 77.41 | 0.000 / 0.215 / 0.160 |
| 777-3 | 14.66 / 14.66 | 236.23 / 272.59 | 303.96 / 349.81 | 77.23 | 0.000 / 0.217 / 0.158 |

| Run | ClientReady to first/3 × 3 (ns) | Conversion n / p50 / p95 (ns) | MapBlocks per measured conversion second | Movement n / p50 / p95 (ns) | Chat n / p50 / p95 (ns) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 777-1 | 1,600,624,717 / 7,211,126,648 | 16,339 / 27,379 / 46,674 | 12,284.78 | 7,170 / 48,170.5 / 77,093 | 73 / 3,151 / 6,780 |
| 777-2 | 123,271,092 / 5,472,573,703 | 16,226 / 27,044 / 46,292 | 11,356.22 | 7,172 / 42,214 / 76,080 | 73 / 3,196 / 7,867 |
| 777-3 | 334,199,127 / 5,874,712,591 | 16,165 / 27,006 / 46,073 | 11,730.59 | 7,188 / 42,372.5 / 72,921 | 73 / 2,781 / 7,412 |

| Run | Queue first/peak/final | Light sections first/peak/final | Final live RSS (bytes) | Observed teardown upper bound (s) |
| --- | ---: | ---: | ---: | ---: |
| 777-1 | 0 / 132 / 0 | 0 / 16,104 / 16,104 | 365,502,464 | 1.051 |
| 777-2 | 1 / 61 / 0 | 24 / 16,104 / 16,104 | 364,036,096 | 1.053 |
| 777-3 | 9 / 101 / 0 | 24 / 16,104 / 16,104 | 366,804,992 | 1.047 |

Each run recorded 30 idle, 59 connected, and 300 traversal process samples.
Each client received 16,089 unique MapBlock positions by the end. The light
cache peaked at 131,923,968 payload bytes in every run. The teardown upper
bound includes the fixture's one-second disconnect grace period.

### Pinned BridgeTest protocol 776 results

The upstream release built from its original locked sources with the same
instrumentation. All three runs aborted before ClientReady. In each,
`src/s2c/defs.rs:740` panicked while generating item definitions because an
item had neither a matching item texture mapping nor a block texture
fallback. The harness provisioned the same curated media catalog for both
versions. The historical implementation requires additional item mapping
coverage to reach gameplay. M0 is closed with the PumpkinBridge baseline
and upstream idle measurements. The connected BridgeTest results and
paired comparison are unavailable from this setup.

| Run | Idle samples | Median/peak idle RSS (MiB) | Mean idle CPU (cores) |
| --- | ---: | ---: | ---: |
| 776-1 | 30 | 14.85 / 14.85 | 0.000 |
| 776-2 | 30 | 14.73 / 14.73 | 0.000 |
| 776-3 | 30 | 14.85 / 14.85 | 0.000 |

The six run directories, including the original validator outcomes, full
samples, effective server configuration and logs, are retained locally
under `/tmp/pb-runtime-pairs.xKn3cP`.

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

## Bounded light cache and event queue

A protocol 777 run with the packed light cache completed all 18 waypoints and
received 16,089 distinct MapBlocks. It used the same fixture route and the
pinned release toolchain. The historical runs above use an earlier bridge
revision and different probes, so this is a comparison across revisions.

| Metric | Observed |
| --- | ---: |
| First MapBlock from ClientReady | 124.7 ms |
| Initial 3 × 3 footprint from ClientReady | 5.19 s |
| Peak sampled bridge event queue | 68 events |
| Peak cached light sections | 7,896 |
| Peak cached light payload | 8,267,511 bytes |
| Traversal RSS, first and peak | 205,217,792 and 205,742,080 bytes |
| RSS during ten post-disconnect samples | 204,636,160 bytes |
| Upper bound on session cleanup time | 1.05 s |

Peak light payload excludes allocator and cache metadata. RSS stayed near
the traversal peak after disconnect even though the listener returned to
idle. The run did not measure control latency or queue age.

The graphical reconnect fixture rejected the proposed 512-event limit and
then the 1,024-event limit, at observed depths of 526 and 1,066 before
ClientReady. The final **4,096-event** bridge queue passed the fixture.
Azalea's unbounded sender can still overshoot the observed limit before
the relay runs.

Build the bridge and fixture in the pinned Rust shell and pass both
executables to the runtime shell.

```sh
nix develop --command python3 scripts/local-test.py benchmark \
  --bridge ./target/release/bridgetest --inventory-fixture "$fixture" --keep
```

The retained run is in `/tmp/pumpkinbridge-vagshvx8`. See `process.csv` for
RSS, `bridge.log` for the resource samples, and `runtime.log` for fixture timing.

### Resumable full-column streaming

With commit `8f9e1a2`, the same fixture completed all 18 waypoints and
received 16,089 distinct MapBlocks without an acknowledgement stall.

| Metric | Packed cache | Packed cache with streaming window |
| --- | ---: | ---: |
| First MapBlock from ClientReady | 124.7 ms | 334.1 ms |
| Initial 3 × 3 footprint | 5.19 s | 6.36 s |
| Peak sampled bridge event queue | 68 | 139 |
| Peak traversal RSS | 205,742,080 bytes | 204,849,152 bytes |
| RSS during ten post-disconnect samples | 204,636,160 bytes | 203,726,848 bytes |
| Upper bound on session cleanup time | 1.05 s | 1.02 s |

Each column ran once. The window run loaded its initial footprint more
slowly and sampled a larger upstream queue. These data do not separate
scheduling cost from run-to-run variation. Control latency and the peak
number of outstanding MapBlocks were not sampled. The 256-credit window
covers full-column streaming and destination resends. Incremental light
updates and dimension reset sends still use their existing paths.

The retained window run is in `/tmp/pumpkinbridge-v2i02456`.

### Control timing with the shared terrain window

A protocol 777 run on the shared terrain window with timing probes (`2a62034`) completed all 18 waypoints and delivered 16,089 distinct MapBlocks.
Use the benchmark command above to reproduce the workload. Pass the run
directory printed by the harness to `scripts/summarize-runtime.py`.

| Metric | Samples | p95 |
| --- | ---: | ---: |
| Luanti movement and chat handler time | 6,940 | ≤0.10 ms |
| Bridge relay enqueue to upstream event dispatch | 7,221 | >100 ms |
| One terrain publication turn | 16,253 | ≤5 ms |
| Chat round trip during the connected phase | 12 | 3,597 ms |
| Chat round trip during traversal | 60 | 82.9 ms |

Bridge-local values are histogram bounds. Handler timing starts once
Luanti's command has been selected, and excludes commands suppressed while
terrain readiness holds movement. Relay timing covers all upstream event
types and starts after the Azalea receiver has yielded the event. Chat round
trip includes the client, both transports, Pumpkin, and bridge scheduling.

The run met the 2 ms p95 translation target for the measured handlers.
The relay delay and chat round trip show that fast handlers alone do not
establish responsive gameplay. In particular, the connected phase still
includes ongoing world loading after the initial footprint appears.
The run does not attribute that delay to a specific queue or component.

Initial terrain footprint took 5.76 s. Peak sampled relay depth was 131.
Peak traversal RSS was 195.88 MiB, and post-disconnect RSS held at 194.80 MiB.
