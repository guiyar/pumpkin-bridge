# Benchmarks


## Profiling build

The normal release and Nix package omit profiling. For current resource
benchmarks and the multi-window dimension fixture, build a release with
the opt-in feature. Copy the binary before rebuilding the default release
if you need both executables.

```sh
nix develop .#rust --command cargo build --release --locked --features profiling
nix develop --command xvfb-run -a python3 scripts/local-test.py dimension \
  --bridge ./target/release/bridgetest
```

The diagnostic dependency build below also requires `--features profiling`.
The trace scripts and environment variables do not change gameplay or
runtime settings in a default build.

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

### Comparing chat scheduling

Run the benchmark command above with `PUMPKINBRIDGE_TRACE_ORDERED_CHAT=1`
for ordered chat and with that variable unset for the separate chat queue.
Both modes use the same release binary and world fixture. Alternate the two
modes across three trials and summarize each run with
`scripts/summarize-runtime.py`.

`chat_queue` measures relay enqueue to chat dispatch. `chat_dispatch`
ends when chat is handed to the Luanti transport. `credit_wait` measures
continuous intervals when pending terrain cannot publish because the
MapBlock window is full. `chunk_prepare` includes chunk and lighting decode.
`terrain_turn` includes bridge-side conversion and handoff to the transport.
The Azalea queue depth is sampled when the relay reads an event. Azalea
enqueue timestamps and Luanti transport serialization and queue times
are unavailable through the pinned public APIs. Client chat RTT includes
both transport paths and Pumpkin.

The stage trace also reports `chunk_decode` for the bridge's chunk decode,
`section_convert` for light-cache insertion and node-array construction,
and `terrain_publication` from pending work becoming ready through its
final handoff to Luanti. `mapblock_ack` measures handoff to the point at
which the bridge sees the client's acknowledgement. It includes transport
queueing, serialization, compression, delivery and client processing.
These intervals overlap. They cannot be added together or used to infer
separate timings for the components inside `mapblock_ack`.

The first prioritized graphical traversal and the ordered comparison both
ended at the existing 4,096-event overload limit before Pumpkin confirmed a
grounded chunk crossing. A subsequent prioritized run completed that
crossing. This workload can still overload the ordered world queue in
either mode.
The prioritized build also passed the session, dimension and inventory
fixtures against the Nixpkgs protocol 777 server.

The host may have suspended during the first batch. The figures below are
provisional and excluded from the scheduling decision. The rerun checks
Linux boot time against monotonic time to detect suspend.

The first pair completed all 18 waypoints and received 16,089 distinct
MapBlocks in each mode.

| Metric | Ordered | Prioritized |
| --- | ---: | ---: |
| Initial 3 × 3 footprint | 5.21 s | 6.28 s |
| Connected chat RTT p95 | 1,184 ms | 2,024 ms |
| Traversal chat RTT p95 | 83.2 ms | 75.4 ms |
| Bridge chat relay wait p95 | ≤0.25 ms | ≤0.10 ms |
| Peak sampled relay depth | 93 | 320 |

The first pair showed shorter bridge-side chat queue waits and longer
connected-phase round trips with prioritization. Relay wait combines
both phases, so its percentile can hide delays concentrated in initial
loading. Repeat trials are needed to separate scheduling effects from
run-to-run variation.

### Suspend-checked rerun

Two pairs completed all 18 waypoints with no detected host suspend.
Both runs in the third pair stalled before the starting teleport. The
fixture was discarding MapBlocks without acknowledging them during that
wait, which could exhaust the bridge's fixed acknowledgement window.

| Pair | Chat scheduling | Initial footprint | Connected chat RTT p95 | Traversal chat RTT p95 | Chat relay wait p95 |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 | Ordered | 5.19 s | 5,533 ms | 78.3 ms | >100 ms |
| 1 | Prioritized | 5.51 s | 2,707 ms | 78.9 ms | ≤0.25 ms |
| 2 | Ordered | 2.21 s | 6,053 ms | 77.7 ms | >100 ms |
| 2 | Prioritized | 2.71 s | 302 ms | 74.0 ms | ≤0.10 ms |

Keep prioritization enabled for the next comparison. It reduced connected
chat RTT in both completed pairs while initial terrain loading took
0.31–0.49 s longer. The corrected fixture must repeat the comparison
before closing the scheduling milestone.

With the corrected acknowledgement fixture, all six runs completed the
18-waypoint route with no detected suspend.

| Pair | Initial footprint ordered / prioritized | Connected chat RTT p95 ordered / prioritized | Traversal chat RTT p95 ordered / prioritized |
| --- | ---: | ---: | ---: |
| 1 | 7.41 / 4.68 s | 4,784 / 4,196 ms | 82.1 / 75.4 ms |
| 2 | 4.48 / 5.22 s | 4,263 / 1,348 ms | 80.8 / 73.3 ms |
| 3 | 5.49 / 4.84 s | 5,878 / 307 ms | 79.0 / 75.8 ms |

Prioritized chat remains the default. It reduced connected and traversal
chat RTT in all three pairs. Initial terrain loading was faster in two
pairs. The prioritized relay wait p95 was at most 0.25 ms in each run.
The remaining connected RTT includes delivery after the bridge handoff.

### Priority 1 scheduling changes

A pending column, light update, section update, or reset kept the ordinary
upstream receiver closed until publication finished. Once the MapBlock
credit window filled, control events behind that pending work waited even
when their own handlers were fast. The bridge now reads display-only
Azalea chat from a separate FIFO while terrain is pending. The two FIFOs
share the existing overload limit.

World events still use one ordered FIFO. Same-world teleport replaces
the held destination and gates movement on acknowledgements for that
destination. Terrain prepared before a teleport finishes in packet order
and remains valid in the same world. A dimension change drains prior
publication in order, clears terrain readiness and lighting, invalidates
old acknowledgement credits, and queues the old MapBlock reset before
publishing new-world terrain. Disconnect and acknowledgement timeout end
the session and drop its pending terrain. There are no conversion workers
that can publish into a later session or world.

### Terrain scheduling stage measurements

Two short protocol 777 sessions completed against the same isolated
Pumpkin instance using `benchmark --benchmark-sessions 2`. The bridge
and fixture were incremental release builds. Both sessions sampled the
full 256-credit window.

| p95 interval | Cycle 1 | Cycle 2 |
| --- | ---: | ---: |
| Bridge chunk decode | ≤0.50 ms | ≤0.50 ms |
| Section conversion | ≤0.10 ms | ≤0.10 ms |
| One terrain publication turn | ≤5 ms | ≤2 ms |
| Pending terrain through final handoff | >100 ms | ≤100 ms |
| Upstream world event relay wait | >100 ms | >100 ms |
| Continuous wait for acknowledgement credit | >100 ms | >100 ms |
| MapBlock handoff through client acknowledgement | >100 ms | >100 ms |
| Bridge Luanti control handler | ≤0.10 ms | ≤0.10 ms |

The larger measured delays were waiting for publication and
acknowledgements. Replacing or parallelizing section conversion would
target a much smaller measured interval. The short sessions also had
chat relay outliers above 100 ms (9 and 8 dispatch samples), so the
long-run chat improvement does not establish a tail-latency guarantee.
The stock Luanti multi-window Nether transition passed with the probes.


### Dependency timing build

The diagnostic build adds probes to disposable copies of the two Git
dependencies selected by the locked Cargo graph. It leaves the normal
checkout, lockfile and release binary intact. Use an empty scratch
location for preparation and retain it and the diagnostic target
directory for repeat runs.

```sh
nix develop .#rust --command python3 scripts/prepare-scheduling-trace.py "$scratch"
nix develop .#rust --command bash -c   'cd "$1/project" && cargo build --release --offline --features profiling --target-dir "$2" -j 2'   bash "$scratch" "$diagnostic_target"
PUMPKINBRIDGE_DEPENDENCY_TRACE=1 nix develop --command   python3 scripts/local-test.py benchmark --benchmark-sessions 2   --bridge "$diagnostic_target/release/bridgetest" --inventory-fixture "$fixture"
nix develop --command python3 scripts/summarize-runtime.py "$run"
```

The probes timestamp raw packet and formatted chat events at Azalea
enqueue and bridge dequeue. For Luanti they measure command queue wait,
command serialization and fragmentation, MapBlock zstd compression,
reliable first-send queue wait, and socket queue wait through UDP handoff.
MapBlock compression is inside command serialization. Reliable and socket
measurements are per datagram. The synchronous trace writes add overhead,
so use the normal release measurements to compare scheduling policies.

Both two-waypoint diagnostic sessions completed the protocol 777 route.
The table pools samples from those two sessions.

| Dependency stage | Samples | p50 | p95 |
| --- | ---: | ---: | ---: |
| Azalea raw packet queue | 1,602 | 8.49 ms | 572.85 ms |
| Azalea chat event queue | 17 | 3.50 ms | 44.98 ms |
| Luanti controller queue | 16,307 | 11.41 ms | 113.29 ms |
| Luanti command serialization and fragmentation | 16,307 | 0.25 ms | 2.80 ms |
| MapBlock compression operation | 31,063 | 0.20 ms | 2.01 ms |
| Luanti reliable first-send queue | 25,484 | 0.005 ms | 0.12 ms |
| Luanti socket queue through UDP handoff | 41,387 | 8.41 ms | 115.92 ms |

Queueing dominated the measured tail. The largest individual diagnostic
interval was the Azalea raw packet queue. On the downstream side, the
controller and socket queues showed much longer waits than encoding and
compression. Together with the normal release runs, this supports retaining
the separate chat FIFO and preserving packet order for world events.
Investigate dependency queue pressure before parallelizing conversion.
These are independent distributions, and the 17 chat samples are too
few to establish a sustained tail-latency bound.

The resource trace also samples queued terrain buffer bytes, resident and
ready MapBlocks, outstanding MapBlock acknowledgements, and active particle
spawner positions. The terrain byte count covers chunk buffers, light
arrays, and section update entries in the bridge relay. It excludes
Azalea's producer queue, allocation overhead, and downstream transport
buffers.

One prioritized 18-waypoint run sampled 5.20 MiB of queued terrain buffers,
16,104 resident MapBlocks, 7,896 ready MapBlocks, the full 256-credit
window, and 50 active particle-spawner positions. Peak RSS was 197.83 MiB
and post-disconnect RSS was 196.73 MiB. The headless fixture acknowledges
terrain without simulating Luanti client eviction. These are workload
observations. They do not establish memory caps or live heap retention.

### Sequential session reclamation

```sh
nix develop --command python3 scripts/local-test.py benchmark \
  --benchmark-sessions 20 --bridge ./target/release/bridgetest \
  --inventory-fixture "$fixture"
nix develop --command python3 scripts/summarize-runtime.py "$run"
```

All 20 protocol 777 cycles completed the two-waypoint route, with Pumpkin
confirming both teleports in every cycle. One bridge process and one
isolated Pumpkin server served the entire run. The process had eight
threads at peak and returned to seven after each disconnect. Cleanup was
observed within 1.01–1.05 s of client disconnect, including the fixture's
one-second shutdown wait.

| Sample | Result |
| --- | ---: |
| Post-disconnect RSS, cycle 1 | 196.38 MiB |
| Post-disconnect RSS, cycle 10 | 230.48 MiB |
| Post-disconnect RSS, cycle 20 | 232.07 MiB |
| Peak process RSS | 253.34 MiB |
| Peak sampled queued terrain data | 19.67 MiB |

The later cycles show much slower RSS growth than the early cycles. These
samples cannot distinguish allocator retention from live allocations.
Heap profiling and dependency-owned queue measurements remain open.

### Live-heap profiling

Run a short isolated profile with the pinned Nixpkgs Heaptrack package.

```sh
nix develop .#profile --command python3 scripts/local-test.py benchmark \
  --heaptrack --benchmark-sessions 3 --bridge ./target/release/bridgetest \
  --inventory-fixture "$fixture"
nix develop .#profile --command heaptrack_print -f "$run/heaptrack.zst"
```

All three instrumented protocol 777 cycles completed. Heaptrack reported
172.19 MB peak live heap, 269.93 MB peak instrumented RSS, and 3.73 MB of
allocations still outstanding at process exit. The outstanding allocations
can include process-lifetime state. The peak RSS includes profiling overhead
and should not be compared directly with the uninstrumented RSS.
Heaptrack's Massif timeline export crashed, so per-disconnect live heap
remains unmeasured. A direct Valgrind Massif trial also failed before
initial terrain after the instrumented session timed out.

### Destination-first terrain experiment

The stock Luanti session fixture measured the cold teleport command through
client position and Pumpkin-confirmed grounded movement. The same release
binary tested ordinary streaming and destination-first section publication
with reserved MapBlock credits.

| Pair | Command to client position, ordinary / destination-first | Command to confirmed movement, ordinary / destination-first |
| --- | ---: | ---: |
| 1 | 633 / 2,545 ms | 3,538 / 5,132 ms |
| 2 | 832 / 1,898 ms | 4,152 / 4,617 ms |
| 3 | 2,315 / 1,079 ms | 4,793 / 3,789 ms |

All six runs reached grounded movement after the cold teleport. Later
reconnect or traversal failures prevented the full suite from passing.
Destination-first was slower in two of three pairs and was removed.
The cold-teleport timing output remains in the harness.

One destination-first trial disconnected a post-kick reconnect after
sampling 4,121 combined upstream and relay events. A baseline reconnect
timed out without an overload log. These are separate observations.

### Relay admission and reconnects

The relay now counts only retained events against its shared 4,096-event
capacity. It still samples Azalea's unbounded producer queue, but a single
producer depth no longer ends the session. The deterministic burst test
queued more than 4,096 upstream ticks and verified that discarded ticks
did not trigger teardown or change the order of the retained events.

All three stock Luanti session fixtures passed with the revised rule,
including post-kick reconnect. With acknowledgements deliberately withheld
at view distance 8, the bridge filled its own relay, rejected the next
event at 4,097, and accepted a subsequent client on the same listener.
The count still provides a useful overload stop. It neither bounds payload
bytes nor proves a memory bound for Azalea's producer queue.

### MapBlock credit window sweep

The experimental release binary selected 64, 128 or 256 credits at
runtime. The selector was removed after the comparison, and the bridge
uses 256 credits. Each trial used the stock Luanti `sessions` fixture, isolated
protocol 777 Pumpkin, the same seed and view distance, and the same build.
Settings ran in rotating order. Timings below include fixture log detection
and its grounded-position checks.

| MapBlock credits | Median launch to grounded spawn | Median cold teleport to grounded movement | Full session suite passes | Peak sampled bridge relay depth |
| --- | ---: | ---: | ---: | ---: |
| 64 | 13.96 s | 3.23 s | 1/3 | 4,096 |
| 128 | 13.75 s | 4.00 s | 2/3 | 3,333 |
| 256 | 13.33 s | 4.40 s | 1/3 | 3,767 |

Every run reached grounded movement after the cold teleport. Later
reconnect failures affected all settings. The 64-credit window produced
two relay overloads and the slowest teleport-to-movement result (8.18 s).
The 256-credit window produced one overload. The 128-credit window did not
show a consistent movement benefit across the three paired runs. Keep 256
as the default. These results do not establish a smaller safe window.
The experimental block-interaction probe did not produce a valid sample
and is excluded from the comparison.

### Correlated cold teleport at 256 credits

A single diagnostic release run passed the stock Luanti session suite.
The capture checker matched the Pumpkin teleport packet through Azalea
and the bridge, then matched each publication of the required collision
MapBlock to controller dequeue, serialization and client acknowledgement.
The Linux clock samples detected no host suspend.

| Event | Time since fixture command |
| --- | ---: |
| Azalea enqueued the teleport | 12.50 ms |
| Bridge dequeued the teleport from Azalea | 17.00 ms |
| Bridge dispatched the teleport | 17.06 ms |
| Bridge handed off the first required MapBlock | 304.60 ms |
| Transport finished serializing that MapBlock | 305.27 ms |
| Bridge received its acknowledgement | 697.88 ms |
| Bridge released movement | 698.25 ms |
| Fixture observed Luanti applying the position | 1,082.57 ms |
| Fixture observed Pumpkin confirming grounded movement | 3,613.74 ms |

There was no wait for MapBlock credit before movement release. The
required position was published twice. The second publication started
at 336.48 ms and its acknowledgement arrived at 697.99 ms. The longest
bridge-observed interval was the first publication's serialization to
client acknowledgement, about 393 ms. This interval still combines
downstream datagram queueing, delivery, client processing, and the return
acknowledgement. The terminal observations include fixture detection
time. The trace neither isolates the 393 ms further nor shows that the
duplicate publication caused it.

To validate a retained capture, run
`nix develop --command python3 scripts/check-cold-teleport-trace.py "$run" "$fixture_log"`.
The fixture log is the stdout captured from the `sessions` run with
`PUMPKINBRIDGE_TRACE_COLD_TELEPORT=1` and dependency tracing enabled.

The follow-up datagram capture matched both publications of the same
required MapBlock to their reliable sequences, UDP sends, and the returning
`GotBlocks` batch. The cold teleport and grounded movement checks passed.
A later post-kick reconnect failed, so the full session suite did not
pass. The trace checker accepted the completed teleport interval.

| First required MapBlock stage | Elapsed |
| --- | ---: |
| Bridge handoff through transport serialization | 133.3 ms |
| Transport serialization through final outbound UDP send | 48.0 ms |
| Final outbound UDP send through transport receipt of GotBlocks | 1,804.5 ms |
| Transport receipt through bridge ACK processing | 164.2 ms |
| Bridge ACK processing through movement release | 0.13 ms |

Each publication fit in one reliable datagram and neither was resent
before acknowledgement. The second went out about 50 ms after the first.
Both acknowledgements arrived in the same batch. MapBlock credits did
not stall this teleport. The 1.80 s interval spans loopback delivery,
Luanti client processing, and return delivery. Luanti's client code
queues a mesh update when it reads a MapBlock and emits GotBlocks after
processing the mesh result. That makes client work a concrete timing
target. This diagnostic run did not isolate mesh queue wait, mesh build
time, or client main-loop wait individually. It does not establish how
much the duplicate publication or tracing overhead contributed.

One further capture passed the full stock-client session suite. The
required MapBlock was sent once, by ordinary column publication. It
still took 955 ms from outbound UDP send to transport receipt of GotBlocks,
then 261 ms until the bridge processed the acknowledgement. No single
bridge turn of at least 10 ms overlapped that acknowledgement wait. The
receive-side timestamp is taken before diagnostic log emission, so this
interval also includes any trace overhead before queue handoff. It cannot
be attributed to one session-loop handler.

In the preceding capture, all 1,894 dummy-texture warnings occurred
before the measured teleport. One missing model and three packet-processing
budget overruns occurred around that teleport. The follow-up likewise
reported no new dummy textures around teleport, alongside three missing
models and six packet-processing budget overruns in a window extending
one second on either side. Asset coverage remains a plausible startup
and rendering cost. These traces do not establish a missing-asset cause
for the acknowledgement delay.

### Bridge-side acknowledgement wait

The diagnostic transport now records a single line per GotBlocks batch,
timestamped immediately before handing it to the session channel. It
also timestamps the peer receiver taking that batch. The session records
entry and completion for processing the batch.

| Cold teleport sample | Transport handoff to receiver | Receiver to session handler | Session ACK handling |
| --- | ---: | ---: | ---: |
| 1 | 0.134 ms | 0.021 ms | 0.004 ms |
| 2 | 0.149 ms | 0.041 ms | 0.005 ms |
| 3 | 110.691 ms | 0.060 ms | 0.003 ms |

All three teleports reached Pumpkin-confirmed grounded movement. A later
post-kick reconnect in the first run hit relay overload. The two repeated
runs intentionally stopped at grounded movement. The longest observed
bridge-side wait was between transport handoff and peer receive. No
recorded session turn of at least 10 ms overlapped that wait. This locates
an intermittent delay but does not distinguish repeated short turns, a
ready task waiting on the runtime, or residual logging overhead. The
measured handler itself is already below 0.01 ms.

### ACK wake-to-poll and worker-count comparison

With `PUMPKINBRIDGE_TRACE_ACK_POLLS=1`, the bridge records wake, receive
poll, and selected session branches in a bounded in-memory trace. Six
stock Luanti cold teleports at 256 credits reproduced 105 ms and 158 ms
ACK queue waits. In both slow samples the receive future was woken
within 2 µs of transport handoff. Almost all of the delay elapsed before
the first receive poll. One sample selected a terrain turn and a tick
in the final 0.3 ms before that poll. Changing branch preference would
not address the preceding wait.

To test runtime contention on the two-CPU benchmark host, three
interleaved pairs used the same diagnostic binary and the
`sessions --cold-teleport-only --bridge-workers 1|2` fixture. Only the
bridge process received the Tokio worker-count override. All six
teleports completed with Pumpkin-confirmed grounded movement.

| Bridge Tokio workers | Transport-to-receiver ACK waits | Median command to movement release | Median command to grounded movement confirmation |
| --- | --- | ---: | ---: |
| 2 | 144.13, 14.38, 0.13 ms | 348 ms | 3.32 s |
| 1 | 9.08, 2.93, 1.65 ms | 2.02 s | 4.96 s |

One worker reduced the three paired ACK waits but worsened grounded
movement confirmation in all three pairs. The worker-count change was
rejected. The traces establish wake-to-poll latency as the intermittent
bridge delay. They do not separate OS scheduling, Tokio runtime
contention, and diagnostic overhead.
