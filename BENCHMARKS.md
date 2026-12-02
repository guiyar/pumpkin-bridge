# Benchmarks

## Runtime baseline

The protocol 777 benchmarks used the Nixpkgs Pumpkin server and the pinned
Rust nightly on NixOS 26.11, Linux 6.18.65, and an AMD A6-9225 with two
logical CPUs and 7,576,124 KiB RAM. Each isolated loopback world used seed
`314159265`, view distance 8 and simulation distance 4. Java compression
threshold was 256 bytes. Record the effective server settings with each
run.

The headless release workload visits 18 waypoints at 15-second intervals
and acknowledges MapBlocks. It measures streaming under server-directed
relocation. The graphical sessions fixture verifies cold spawn, a cold
teleport, grounded movement, and reconnects with stock Luanti. The
fixtures measure different aspects of gameplay.

The M0 comparison was between BridgeTest `093807327ea75fbaff91ee3f5dc56c83dbe2efdd`
(protocol 776) and PumpkinBridge `4a1612f6d3264fd66660994314de5b8c8d2ab7a2`
(protocol 777). BridgeTest built and measured 14.73–14.85 MiB idle RSS in
three runs. All three aborted before ClientReady because an item lacked
both a texture mapping and a block fallback. A connected BridgeTest
baseline is unavailable. The historical build and workload are in
`git show 6d9c71c:BENCHMARKS.md`.

The three completed historical PumpkinBridge runs each delivered 16,089
distinct MapBlocks. Idle RSS was 14.66–14.72 MiB, peak traversal RSS was
347.17–349.81 MiB, and initial 3 × 3 terrain took 5.47–7.21 s. Bridge-local
conversion took 46.1–46.7 µs p95, and the movement handler took 72.9–77.1 µs
p95. These are handler times. They exclude wait before dispatch and
delivery to the client.

Engineering targets are idle RSS ≤64 MiB, control translation ≤2 ms p95,
MapBlock conversion before compression ≤1 ms p95, incremental session
memory ≤32 MiB at view distance 8, and at least 32 concurrent players.
The single-session results do not establish the concurrency or
incremental-memory targets.

## Reproduce the retained benchmarks

Use a release build with the opt-in `profiling` feature for queue, cache,
and aggregate timing samples. Full graphical dimension validation also
needs this feature for its cache assertion. The default release omits
the instrumentation.

```sh
nix develop .#rust --command cargo build --release --locked --features profiling
nix develop .#rust --command cargo test --release --locked --test pumpkin_inventory --no-run

nix develop --command python3 scripts/local-test.py benchmark \
  --bridge ./target/release/bridgetest --inventory-fixture "$fixture"
nix develop --command python3 scripts/summarize-runtime.py "$run"
```

Set `fixture` to the test executable printed by Cargo and `run` to the
retained run directory printed by the harness. Use `--benchmark-sessions 20`
for 20 short, two-waypoint sessions in the same process. The harness retains
per-cycle logs and outcomes as well as process RSS, CPU ticks, and thread
counts. To repeat the ordered chat baseline, set
`PUMPKINBRIDGE_TRACE_ORDERED_CHAT=1`. Leave it unset for the prioritized
variant.

## Retained improvements

### Chat and relay admission

Chat moved to a separate FIFO so it can progress while the ordered world
queue waits for terrain publication. Corrected acknowledgement handling
lets the benchmark client acknowledge MapBlocks while waiting for a
teleport. The six corrected runs completed all 18 waypoints without
detected host suspend. Trial figures are ordered / prioritized.

| Pair | Initial footprint | Connected chat RTT p95 | Traversal chat RTT p95 |
| --- | ---: | ---: | ---: |
| 1 | 7.41 / 4.68 s | 4,784 / 4,196 ms | 82.1 / 75.4 ms |
| 2 | 4.48 / 5.22 s | 4,263 / 1,348 ms | 80.8 / 73.3 ms |
| 3 | 5.49 / 4.84 s | 5,878 / 307 ms | 79.0 / 75.8 ms |

Prioritized bridge chat relay wait was ≤0.25 ms p95. This establishes a
chat improvement. Earlier data include runs potentially affected by host
suspend and a fixture that withheld acknowledgements unintentionally.
Those runs were excluded from the decision.

The relay now counts retained events across both FIFOs against its
4,096-event capacity. It discards Azalea ticks before admission and keeps
upstream backlog depth as a measurement. All three post-change stock
Luanti session trials passed. An intentionally stalled client hit relay
capacity in one run and the MapBlock acknowledgement timeout in another.
Both runs accepted a new connection. The count bounds retained bridge
events. In two later cleanup-validation runs, the deliberately stalled
client closed cleanly but its headless reconnect also filled the relay.
That reconnect path remains intermittent. A byte budget and the
dependency-owned queues remain open.

### Terrain and session resources

A prioritized 18-waypoint run peaked at 197.83 MiB RSS and sampled
5.20 MiB of queued terrain payload, 16,104 resident MapBlocks, 7,896 ready
MapBlocks, 256 outstanding credits, and 50 active spawner positions.
The fixture did not simulate Luanti cache eviction. Terrain payload size
excludes upstream queue contents, allocation overhead and downstream
transport buffers. Particle spawners now follow section and column
unloads. A negative-coordinate regression and the stock Luanti Nether
transition verified correctness. No before-and-after timing was recorded
for that change.

All 20 sequential sessions completed their two-waypoint routes in one
bridge process. Threads returned from eight to seven at each disconnect.
The fixture observed cleanup within 1.01–1.05 s, including its own
one-second shutdown wait.

| Resource | Result |
| --- | ---: |
| Post-disconnect RSS, cycles 1 / 10 / 20 | 196.38 / 230.48 / 232.07 MiB |
| Peak process RSS | 253.34 MiB |
| Peak sampled queued terrain payload | 19.67 MiB |

RSS rose more slowly later in the run. These samples cannot distinguish
allocator retention from live retained allocations. Heaptrack completed
a separate three-cycle profile with 172.19 MB peak heap and 3.73 MB
outstanding at process exit. Its Massif export crashed, so per-disconnect
live heap remains unmeasured. Direct Valgrind Massif slowed the workload
enough to time out. With the retained `profile` shell, run the benchmark
with `--heaptrack --benchmark-sessions 3`, then run
`nix develop .#profile --command heaptrack_print -f "$run/heaptrack.zst"`.

## Scheduling diagnosis and rejected experiments

Short diagnostic runs measured ≤0.50 ms p95 for chunk decoding and
≤0.10 ms for section conversion. Separate diagnostic distributions showed
Azalea raw event queue wait at 573 ms p95, Luanti controller and socket
queue waits at 113 and 116 ms, and command serialization at 2.80 ms.
These are different populations and cannot reconstruct one teleport.

A correlated 256-credit cold teleport dispatched in 17 ms, handed off
the first required block at 305 ms, processed its ACK at 698 ms, and
released movement less than 1 ms later. No credit stall occurred during
that teleport. A follow-up traced 48 ms from serialization to UDP send,
1,805 ms from UDP send to the returned GotBlocks batch, and 164 ms from
transport receipt to session processing. Another capture had a 955 ms
UDP-to-ACK interval with only one publication. Duplicate publication is
therefore unnecessary for the delay to occur. Stock Luanti queues mesh
work before acknowledging MapBlocks. The wire interval includes client
work and both transport paths.

With one record per ACK batch, three transport-to-receiver waits were
0.13, 0.15 and 111 ms. Handler execution was under 0.01 ms. Additional
samples reproduced 105 and 158 ms waits before the first receive poll,
despite the receive future waking within 2 µs. The evidence locates an
intermittent delay before polling. It cannot separate OS scheduling,
Tokio contention and tracing overhead. The missing texture warnings
were concentrated before teleport, while missing models and receive
budget overruns also occurred near it. No cause was established.

| Experiment | Evidence | Decision |
| --- | --- | --- |
| Publish destination sections first and reserve credits | Cold teleport to grounded movement was slower in two of three pairs. | Keep packet-order publication. |
| Smaller shared MapBlock window | At 64, 128 and 256 credits, median cold teleport to grounded movement was 3.23, 4.00 and 4.40 s. Full session passes were 1/3, 2/3 and 1/3. The 64-credit run produced two relay overloads and an 8.18 s movement outlier. | Keep 256 credits. Smaller windows had no consistent gameplay benefit. |
| One Tokio worker on this two-CPU host | Median ACK queue wait fell from 14.38 to 2.93 ms across three pairs. Median time to grounded movement rose from 3.32 to 4.96 s. Grounded movement was slower in each pair. | Keep the runtime default. |

Per-packet dependency patches, ACK wake probes, tuning switches and an
unvalidated block-interaction fixture were development experiments.
Historical source and fuller tables can be recovered from the local
`archive/protocol-777-scheduling-experiments` ref. Future ACK work should
correlate
the same operation with `perf sched` and use release runs for acceptance.
Resource work should first measure retained heap after disconnect and
dependency-owned queue bytes. Neither conclusion requires parallel
conversion.

## Build performance

Crane's initial dependency and package build took 41m 38s on the
two-CPU host. A source-only edit rebuilt the package and tests in 2m 41s
with the same dependency derivation. These are build timings. Runtime
comparisons above use incremental release builds and isolated workloads.
