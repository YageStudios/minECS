# minECS measurements

At 50,000 entities the movement and health systems took **63.03 ms in
Rust and 237.53 ms in TypeScript for 100 steps**. Rust's generated constructor
added 50,000 positions in 0.80 ms. The dynamic API took 3.88 ms in Rust and
3.40 ms in TypeScript. TypeScript was faster on both dynamic insertion
workloads in this warmed run.

Across [six pairs of pinned native runs](rust/OPTIMIZATIONS.md), dynamic
position insertion fell from 6.27 to 3.93 ms and adding velocity and health
fell from 13.17 to 8.80 ms. Heap profiling measured 300,040 fewer malloc
calls per complete workload. The 50,000-entity query check and full packet
writer were slower in those pairs. Results depend on the allocator, runtime,
CPU scheduling and host load. Compare measurements within each experiment.

## Reproduction and methodology

Run these commands from the root after `npm ci` with stable Rust installed.

```sh
npm run bench:compare
NODE_OPTIONS=--max-old-space-size=8192 npm run stress
npm run test:stress:rust
npm run test:stress:parity
```

- AMD Ryzen 9 7950X, 16 cores and 32 logical CPUs, 133,858,668,544 bytes
  of RAM, Linux 7.3.8-4-omarchy x86-64. No GPU or parallel system execution.
- Node 26.15.1, V8 14.6.202.34-node.59. Each TypeScript benchmark uses
  esbuild and runs in a new Node process with an 8 GiB old space limit.
  Native runs use rustc 1.97.0, LLVM 22.1.6, Cargo's default bench profile
  (optimized, level 3), with no CPU-specific code generation flags.
- [The driver](parity/bench/run.mjs) runs TypeScript then Rust in separate
  processes per workload and size. The warmed tables give **median
  milliseconds** over nine samples after five complete warmups. No outliers
  were removed. These runs were unpinned. Set `SAMPLES` and `WARMUP` to
  override the counts. The driver writes `parity/reports/local/benchmark.json`.
- Timing uses `performance.now()` and `Instant`. The
  [TypeScript](parity/bench/basic.ts) and [Rust](rust/crates/minecs/benches/compare/basic.rs)
  workloads consume results and check membership, sums, post-step values
  and replicas. Native timers also use `black_box`. The driver checks the
  lengths and rolling 32-bit checksums of full and incremental packets in
  every measured sample. The [replay tests](parity/README.md) and
  [stress exchange](parity/bench/stress.mjs) separately compare every byte.
- Peak process RSS uses Node's `resourceUsage().maxRSS` and Linux `VmHWM`,
  converted from KiB to MiB. It includes prior samples, allocator retention,
  runtime, JIT and garbage collector effects. It cannot isolate live ECS
  storage. Small timings near timer resolution are only indicative.

## Basic workload

The [raw samples](parity/reports/benchmarks.json) include all four sizes.
The last column uses the same driver on the [earlier Rust runtime](parity/reports/before-optimization.json)
at `3d0ac1f`. Both runs use identical generated benchmark bindings and
include the general API and a separate generated path.

| Measurement | TS 1k | Rust 1k | TS 50k | Rust 50k | Earlier Rust 50k |
| --- | ---: | ---: | ---: | ---: | ---: |
| `world` | 0.07466 | 0.00378 | 3.01724 | 0.04900 | 0.28584 |
| `addEntity` | 0.00913 | 0.00348 | 0.56661 | 0.15667 | 0.15820 |
| `removeBare` | 0.06914 | 0.01541 | 2.48023 | 0.75250 | 0.75417 |
| `addPosition` | 0.12775 | 0.07789 | 3.40485 | 3.88149 | 6.23419 |
| `addTwo` | 0.28171 | 0.17292 | 8.05962 | 8.57974 | 12.90272 |
| `addNumeric` | 0.12882 | 0.01582 | 3.61771 | 0.79735 | 0.79453 |
| `addNumericTwo` | 0.20060 | 0.04670 | 7.83149 | 2.31399 | 2.34859 |
| `defineQuery` | 0.00191 | 0.00015 | 0.01221 | 0.00044 | 0.00042 |
| `queryFirst` | 0.02639 | 0.00471 | 1.22126 | 0.20284 | 0.20180 |
| `queryIterate` | 0.03695 | 0.00974 | 3.16142 | 0.45835 | 0.30546 |
| `queryHas` | 0.02159 | 0.00497 | 0.76400 | 0.23688 | 0.18280 |
| `hasComponent` | 0.01443 | 0.00032 | 0.58467 | 0.01381 | 0.01381 |
| `entityExists` | 0.01005 | 0.00094 | 0.60892 | 0.04553 | 0.05463 |
| `read` | 0.01655 | 0.00131 | 0.50948 | 0.06376 | 0.19113 |
| `write` | 0.01659 | 0.00169 | 0.38719 | 0.08263 | 0.11000 |
| `readWrite` | 0.68959 | 0.27805 | 53.79402 | 13.84756 | 13.81221 |
| `generatedReadWrite` | 0.68597 | 0.27825 | 52.64625 | 13.76790 | 14.79070 |
| `step` | 4.67211 | 1.25533 | 237.53415 | 63.03257 | 73.78365 |
| `json` | 0.19999 | 0.65063 | — | — | — |
| `loadJson` | 0.42247 | 0.64288 | — | — | — |
| `binary` | 0.15747 | 0.03685 | 3.70999 | 1.74683 | 1.64592 |
| `loadBinary` | 0.16388 | 0.05744 | 5.55781 | 2.93605 | 4.26708 |
| `delta` | 0.01377 | 0.00152 | 0.16118 | 0.03124 | 0.04448 |
| `applyDelta` | 0.01570 | 0.00611 | 0.28856 | 0.24459 | 0.25045 |
| `removeComponent` | 0.07269 | 0.02742 | 3.11952 | 1.25618 | 1.28590 |
| `removeEntity` | 0.13018 | 0.03845 | 7.02118 | 1.94985 | 1.99078 |
| `recycle` | 0.00620 | 0.00160 | 0.20379 | 0.07917 | 0.07839 |
| Peak RSS, MiB | 122.61 | 5.34 | 794.78 | 31.86 | 34.19 |

- The world contains six schemas and two systems. Entity allocation is
  timed separately. `removeBare` removes entities without components.
  `addPosition` and `addTwo` build fresh property bags for position, then
  velocity and health for every entity. The Rust loops call `add_component`.
- `addNumeric` and `addNumericTwo` use the same rows in another world.
  Rust binds the [generated constructors](rust/crates/minecs/examples/generated/bench.rs)
  once before timing them. TypeScript calls its ordinary API for both
  series. `generatedReadWrite` exercises the generated scalar accessors.
- `defineQuery` requests the reusable definition. `queryFirst` materializes
  the position and health intersection in this world. Query iteration,
  both increment loops and simulation each run **100** passes. Other lookups
  and writes visit all ids once. TypeScript primes lazy accessors first.
- JSON is measured only at 1,000 entities. Binary loads create a new world.
  After a full packet and one delta, a second change to every tenth x
  coordinate produces the measured delta. At 50,000 rows the full packet
  has 3,700,414 bytes and the delta has 50,048. The final stages remove
  velocity, remove every entity and allocate half the population again.

| Measurement | TS 5k | Rust 5k | TS 10k | Rust 10k |
| --- | ---: | ---: | ---: | ---: |
| `world` | 0.21526 | 0.00705 | 0.41426 | 0.01136 |
| `addEntity` | 0.05487 | 0.01650 | 0.08052 | 0.03237 |
| `addPosition` | 0.34840 | 0.38865 | 0.66412 | 0.79622 |
| `addTwo` | 0.89215 | 0.86792 | 1.58468 | 1.76516 |
| `addNumeric` | 0.33698 | 0.07992 | 0.66227 | 0.15947 |
| `addNumericTwo` | 0.80644 | 0.23483 | 1.56633 | 0.45800 |
| `queryIterate` | 0.15443 | 0.04667 | 0.50136 | 0.09213 |
| `readWrite` | 4.32765 | 1.39291 | 8.62926 | 2.80534 |
| `step` | 23.16186 | 6.31248 | 47.22249 | 12.78822 |
| `binary` | 0.31675 | 0.17247 | 0.77547 | 0.34161 |
| `loadBinary` | 0.49204 | 0.25108 | 0.98209 | 0.50630 |
| `delta` | 0.03082 | 0.00404 | 0.05044 | 0.00733 |
| `applyDelta` | 0.04812 | 0.02590 | 0.06818 | 0.05042 |
| `removeEntity` | 0.55878 | 0.18702 | 1.11733 | 0.43306 |
| Peak RSS, MiB | 199.61 | 6.71 | 266.48 | 8.92 |

## Mixed game and 350-schema workloads

[Mixed](parity/bench/mixed.ts) starts with 5,000 entities, spawns 50 and
removes 30 in FIFO order per step for 100 steps, and checks 7,000 survive.
The separate vector world contains 1,000 position, velocity and eight-element
float32 rows. The send metric includes editing one element every tenth row.

[Startup and complex serialization](parity/bench/complex.ts) use the original
350 component layouts. At 1,000 slots we also create stores by kind
(50 tags, 220 typed, 80 mixed). Population includes creating a 5,000-slot
world and adding three components apiece to 1,000 new entities. The final
case puts nine components on each of 800 entities in 2,400 slots and edits
400 array entries between incremental sends.

| Measurement | TS | Rust | Earlier Rust |
| --- | ---: | ---: | ---: |
| `spawnDespawnStep` (mixed 1,000) | 36.31510 | 7.82775 | 9.38524 |
| `vectorBinary` (mixed 1,000) | 0.26633 | 0.05918 | 0.06191 |
| `vectorLoad` (mixed 1,000) | 0.42738 | 0.09661 | 0.12388 |
| `vectorChangeSend` (mixed 1,000) | 0.16367 | 0.01159 | 0.01243 |
| `vectorApply` (mixed 1,000) | 0.04829 | 0.00694 | 0.00708 |
| Peak RSS, MiB (mixed 1,000) | 196.72 | 6.62 | 7.54 |
| `world350` (complex 1,000) | 6.09481 | 0.53696 | 0.97580 |
| `populate350` (complex 1,000) | 22.07928 | 1.65172 | 3.93651 |
| `tagStores` (complex 1,000) | 0.06391 | 0.00292 | 0.00382 |
| `typedStores` (complex 1,000) | 4.35531 | 0.45209 | 0.49969 |
| `mixedStores` (complex 1,000) | 0.60139 | 0.06388 | 0.45241 |
| Peak RSS, MiB (complex 1,000) | 1,059.38 | 56.24 | 70.78 |
| `world350` (complex 10,000) | 40.73090 | 3.45010 | 9.42100 |
| Peak RSS, MiB (complex 10,000) | 1,323.21 | 76.04 | 98.98 |
| `world350` (complex 50,000) | 151.78051 | 19.76629 | 38.58579 |
| Peak RSS, MiB (complex 50,000) | 2,252.59 | 351.57 | 472.60 |
| `binary350` (complex 800) | 2.54447 | 0.92947 | 1.01768 |
| `load350` (complex 800) | 11.22032 | 1.97916 | 3.71439 |
| `delta350` (complex 800) | 0.11029 | 0.06067 | 0.06365 |
| `apply350` (complex 800) | 0.07675 | 0.05271 | 0.05022 |
| Peak RSS, MiB (complex 800) | 871.45 | 61.43 | 69.74 |

## Four million entities

The original [TypeScript stress test](test/benchmark-stress.test.ts) and
[native benchmark](rust/crates/minecs/benches/stress.rs) add position to
every entity, velocity to odd ids, a tag every seventh slot and a name
every thousandth. Movement visits two million entities per step. The
first query is already bound by the system. The delta follows 1,000 removals
and another step.

The first columns show **one fresh process** each for
[TypeScript](parity/reports/stress-ts.txt) and [Rust](parity/reports/stress-rust.txt).
The last two show medians of [eight separate pairs](parity/reports/paired.json)
on logical CPU 5, alternating which binary runs first, with the same Rust
benchmark at `3d0ac1f` and `5af11cd`. Compare within the pairs. Machine load
varied substantially between experiments. The first simulation pass
includes deferred initialization such as the reference's lazy accessors.
The five subsequent steps are timed together.

| Stage, ms | TS single | Rust single | Rust before, paired | Rust after, paired |
| --- | ---: | ---: | ---: | ---: |
| createWorld | 12.4 | 0.048 | 52.559 | 0.054 |
| addEntity + components | 794.3 | 502.083 | 738.871 | 507.709 |
| first query | 0.0 | 0.000 | 0.000 | 0.001 |
| stepWorld x1 | 1563.6 | 17.306 | 20.575 | 17.601 |
| stepWorld x5 | 93.6 | 86.951 | 102.905 | 88.256 |
| serialize binary | 528.5 | 94.832 | 96.185 | 95.462 |
| deserialize binary (new world) | 346.1 | 163.438 | 233.020 | 160.307 |
| delta serializer first (full) frame | 508.0 | 141.134 | 204.896 | 144.861 |
| remove 1000 entities | 1.1 | 0.037 | 0.038 | 0.038 |
| delta frame after a step | 325.9 | 53.528 | 66.910 | 57.087 |
| apply delta | 77.5 | 35.433 | 35.889 | 36.314 |
| Peak RSS, MiB | — | 1,286.98 | 1,525.79 | 1,287.50 |

The paired peak fell by 238 MiB, including the replica. Creation now defers
touching most zero-filled pages. Population and load still pay for the
pages they write. The first send and incremental send both took less time
in these pairs. Applying the delta took 0.43 ms longer. The
[earlier paired measurements](parity/reports/stress-paired.json) used other
intermediate revisions and host conditions.

With a single name column and one name per thousand slots, memory growth
after population fell from 167.98 to 48.84 MiB. Writing and reading those
4,000 names cost more. With all four million names populated, memory growth
rose from 289.93 to 290.91 MiB. The [detailed results](rust/OPTIMIZATIONS.md)
separate first reads, warmed reads, column scans, population and packet
generation.

The [exchange log](parity/reports/stress-exchange.txt) verifies the full
184,055,096-byte snapshot, 71,994,204-byte delta and 184,045,096-byte
result after restoration. TypeScript and Rust each received their own and
the other implementation's packets. Each receiver verified the baseline
before applying the delta and verified the resulting full packet afterwards.
The TypeScript-to-Rust exchange also exercised in-place loading.

## Earlier experiments

The measurements below isolate individual changes during development.
Use the [paired report](rust/OPTIMIZATIONS.md) for the final comparison.

- [Construction](parity/reports/construction-profile.json). GNU
  `memusage --no-timer <compare> basic 50000 1 0` counted 600,739 then
  300,699 malloc calls across the complete run. Total heap bytes requested
  fell from 98,755,398 to 74,958,712. The runtime borrows an already
  validated complete scalar row in column order, reserves space for
  properties and holds short keys inline. The first inline variant still
  inserted one key at a time. Its 5.322 ms for position regressed against
  4.849 ms with borrowed rows alone. Collecting the entries together
  brought it to 4.075 ms versus 4.949 ms in the next comparison. Duplicate
  keys and integer indices still follow JS ordering. The isolated comparisons
  use 27 samples per variant over three rotating rounds on logical CPU 5.
- A small gprofng CPU sample attributed 23 of 52 sampled milliseconds
  to `World::number` and `set_number`. This identified a candidate for
  measurement. Forcing those two functions inline across crates reduced
  the median 100-step workload from 82.104 to 65.794 ms in that trial.
  Separate [scalar stride measurements](parity/reports/scalar-profile.json)
  showed 15.64 to 14.37 ms for repeated updates. The
  [initial profiling runs](parity/reports/profiles.json) include six
  warmups and 21 measurements per stage. Lazy restoration of membership
  and links reduced delta application from 0.515 to 0.266 ms.
- [Removal](parity/reports/removal-profile.json). Scanning active bits
  and rechecking joins after cleanup reduced removal with 128 queries from
  44.208 to 21.873 ms. A single query rose from 1.174 to 1.617 ms.
  Those medians use nine samples after three warmups. Hook ordering and
  reentrancy are tested independently.
- [Sparse and dense name columns](rust/DYNAMIC.md). The isolated sparse
  run used 48.89 MiB after population versus 167.98 MiB before the change.
  With all four million names present, memory went from 289.93 to 290.95
  MiB and insertion took 36.9 ms longer. Creation through population still
  went from 728.43 to 710.94 ms. Packed pages of 16 minimized sparse memory
  among the measured layouts. Boxed pages cost more in dense scans.
- [Delta generation](parity/reports/delta-profile.json). Reading a fresh
  shadow on the first send increased its median from 251.711 to 279.263 ms
  in five alternating pairs. The retained implementation skips zeroed
  baseline pages and compares f64 slices directly only on later sends.
  In seven new pairs the initial send was 276.788 versus 281.551 ms and
  the subsequent delta fell from 96.731 to 86.415 ms. At 50,000 entities
  the incremental send fell from 0.0722 to 0.0528 ms over 27 samples.
  All variants checked payloads. Use the [multi-stream trace](parity/fixtures/number-shadow.json)
  for signed zeros, infinities, repeated NaNs, overlapping batches and reloads.

## Reproduce the earlier build

The local commits or the supplied history bundle are needed to resolve
the earlier hashes. In a checkout with npm dependencies installed, run
the following from the root. The archive contains the runtime at
`3d0ac1f` and uses the same generated modules and benchmark driver as
the final build. It does not change the active source tree.

```sh
mkdir -p rust/target
base=$(mktemp -d "$PWD/rust/target/bench-before.XXXXXXXX")
git archive 3d0ac1f package.json tsconfig.json src test/helpers parity/bench rust \
  | tar -x -C "$base"
git archive HEAD parity/bench/basic.ts rust/crates/minecs/benches \
  rust/crates/minecs/examples/generated/bench.rs | tar -x -C "$base"
(cd "$base" && npm run bench:compare)
npm run bench:compare
```

Run `npm run bench:profiles` for matched Linux benchmarks of the complete
workload, dynamic insertion, heap requests, sparse and dense name columns,
packet generation and four-million-entity stress. The
[reproduction guide](rust/OPTIMIZATIONS.md#reproduction) lists dependencies,
history requirements, sample counts and CPU settings. The paired command
always measures four million slots for the large workload. For a smaller
check, set `MINECS_STRESS_N=4096` for the native stress or exchange command.
The original TypeScript stress script always specifies four million.
