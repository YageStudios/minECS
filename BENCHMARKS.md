# minECS measurements

At 50,000 entities the movement and health systems took **79.26 ms in
Rust and 270.96 ms in TypeScript for 100 steps**. A generated constructor
added 50,000 positions in 0.87 ms, compared with 4.14 ms for the Rust
dynamic API and 4.59 ms for the TypeScript API. All numbers below are
local measurements. Results vary with the allocator, runtime and host load.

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

The [raw samples](parity/reports/benchmarks.json) use the runtime at
`6ba85e3` and include all four sizes.
The last column uses the same driver on the [earlier Rust runtime](parity/reports/before-optimization.json)
at `3d0ac1f`. The comparison holds the generated modules constant. Both
runs include the general API and a separate generated path.

| Measurement | TS 1k | Rust 1k | TS 50k | Rust 50k | Earlier Rust 50k |
| --- | ---: | ---: | ---: | ---: | ---: |
| `world` | 0.11233 | 0.00398 | 2.48504 | 0.06308 | 0.31540 |
| `addEntity` | 0.02236 | 0.00374 | 0.79088 | 0.16312 | 0.16102 |
| `removeBare` | 0.07439 | 0.01673 | 2.74622 | 0.81204 | 0.75471 |
| `addPosition` | 0.13654 | 0.08488 | 4.59346 | 4.14192 | 6.34472 |
| `addTwo` | 0.31055 | 0.18896 | 10.10898 | 9.40412 | 13.04419 |
| `addNumeric` | 0.14332 | 0.01672 | 3.52931 | 0.87173 | 0.80869 |
| `addNumericTwo` | 0.46137 | 0.04972 | 12.29524 | 2.52572 | 2.36116 |
| `defineQuery` | 0.00256 | 0.00021 | 0.01196 | 0.00059 | 0.00058 |
| `queryFirst` | 0.04718 | 0.00513 | 2.11034 | 0.21669 | 0.21376 |
| `queryIterate` | 0.03790 | 0.01052 | 4.30899 | 0.47902 | 0.31163 |
| `queryHas` | 0.02318 | 0.00464 | 1.17321 | 0.24078 | 0.18443 |
| `hasComponent` | 0.01566 | 0.00033 | 0.77162 | 0.01435 | 0.01392 |
| `entityExists` | 0.01657 | 0.00119 | 0.75233 | 0.05682 | 0.04601 |
| `read` | 0.02096 | 0.00141 | 0.71687 | 0.06648 | 0.19307 |
| `write` | 0.02907 | 0.00179 | 0.69536 | 0.08590 | 0.21752 |
| `readWrite` | 0.86604 | 0.29634 | 75.47636 | 15.01483 | 14.00280 |
| `generatedReadWrite` | 0.76725 | 0.29007 | 56.35873 | 15.19134 | 14.98665 |
| `step` | 6.15454 | 1.40276 | 270.96001 | 79.26117 | 75.21138 |
| `json` | 0.26682 | 0.70085 | — | — | — |
| `loadJson` | 0.62218 | 0.69640 | — | — | — |
| `binary` | 0.24329 | 0.04006 | 3.97750 | 1.88844 | 1.69812 |
| `loadBinary` | 0.26236 | 0.06346 | 5.54953 | 3.23691 | 4.63592 |
| `delta` | 0.01945 | 0.00173 | 0.22331 | 0.03557 | 0.04513 |
| `applyDelta` | 0.02372 | 0.00660 | 0.30958 | 0.26848 | 0.25122 |
| `removeComponent` | 0.11853 | 0.02948 | 3.76068 | 1.39617 | 1.28128 |
| `removeEntity` | 0.16106 | 0.04377 | 7.56405 | 2.12089 | 2.01279 |
| `recycle` | 0.00677 | 0.00170 | 0.26048 | 0.08104 | 0.07861 |
| Peak RSS, MiB | 119.43 | 5.33 | 771.23 | 31.82 | 34.11 |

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

The ranking for dynamic adds varied with scale and between runs. At 10,000
entities Rust took longer than TypeScript on both dynamic operations.
An earlier run at 50,000, before the direct renderer lookup correction,
measured 3.97 ms in Rust versus 3.42 ms in TypeScript for position,
8.72 versus 8.04 ms for the two additional components, and 67.20 versus
237.29 ms for 100 steps. See `git show 4a2896b:parity/reports/benchmarks.json`.
This variation also affects comparisons with the earlier Rust build,
including the 75.21 versus 79.26 ms step measurements. The paired profiles
below isolate individual implementation decisions.

| Measurement | TS 5k | Rust 5k | TS 10k | Rust 10k |
| --- | ---: | ---: | ---: | ---: |
| `world` | 0.24972 | 0.01139 | 0.42206 | 0.01310 |
| `addEntity` | 0.06594 | 0.01737 | 0.08914 | 0.03512 |
| `addPosition` | 0.35787 | 0.42304 | 0.73666 | 0.84345 |
| `addTwo` | 0.99872 | 0.96423 | 1.60794 | 1.88514 |
| `addNumeric` | 0.52770 | 0.08476 | 0.76982 | 0.16790 |
| `addNumericTwo` | 0.87484 | 0.26315 | 2.55888 | 0.49361 |
| `queryIterate` | 0.17868 | 0.04972 | 0.52008 | 0.09658 |
| `readWrite` | 4.89707 | 1.64283 | 8.93302 | 2.89954 |
| `step` | 27.94867 | 8.20074 | 54.72054 | 14.13483 |
| `binary` | 0.35853 | 0.24430 | 1.09359 | 0.35963 |
| `loadBinary` | 0.67072 | 0.34137 | 1.33303 | 0.52813 |
| `delta` | 0.03622 | 0.00471 | 0.05367 | 0.00751 |
| `applyDelta` | 0.04782 | 0.03361 | 0.10053 | 0.05480 |
| `removeEntity` | 0.90163 | 0.23596 | 1.34821 | 0.46252 |
| Peak RSS, MiB | 195.70 | 6.69 | 256.64 | 8.91 |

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
| `spawnDespawnStep` (mixed 1,000) | 42.93628 | 10.98649 | 9.44138 |
| `vectorBinary` (mixed 1,000) | 0.27813 | 0.06685 | 0.06185 |
| `vectorLoad` (mixed 1,000) | 0.48967 | 0.10413 | 0.13632 |
| `vectorChangeSend` (mixed 1,000) | 0.18914 | 0.01338 | 0.01272 |
| `vectorApply` (mixed 1,000) | 0.04653 | 0.00765 | 0.00726 |
| Peak RSS, MiB (mixed 1,000) | 193.88 | 6.59 | 7.55 |
| `world350` (complex 1,000) | 5.69001 | 0.81370 | 0.93909 |
| `populate350` (complex 1,000) | 26.04235 | 2.60334 | 3.91924 |
| `tagStores` (complex 1,000) | 0.07229 | 0.00357 | 0.00352 |
| `typedStores` (complex 1,000) | 4.32728 | 0.67485 | 0.49450 |
| `mixedStores` (complex 1,000) | 0.69227 | 0.08336 | 0.45179 |
| Peak RSS, MiB (complex 1,000) | 1,055.74 | 56.23 | 70.80 |
| `world350` (complex 10,000) | 56.01427 | 3.89565 | 9.46107 |
| Peak RSS, MiB (complex 10,000) | 1,348.18 | 76.36 | 99.48 |
| `world350` (complex 50,000) | 186.89363 | 22.94895 | 38.25257 |
| Peak RSS, MiB (complex 50,000) | 2,215.57 | 351.46 | 472.57 |
| `binary350` (complex 800) | 3.05008 | 1.25548 | 1.08632 |
| `load350` (complex 800) | 13.54035 | 2.62224 | 3.70949 |
| `delta350` (complex 800) | 0.13257 | 0.07231 | 0.06323 |
| `apply350` (complex 800) | 0.07983 | 0.05342 | 0.04916 |
| Peak RSS, MiB (complex 800) | 849.54 | 60.83 | 70.36 |

## Four million entities

The original [TypeScript stress test](test/benchmark-stress.test.ts) and
[native benchmark](rust/crates/minecs/benches/stress.rs) add position to
every entity, velocity to odd ids, a tag every seventh slot and a name
every thousandth. Movement visits two million entities per step. The
first query is already bound by the system. The delta follows 1,000 removals
and another step.

The first columns show **one fresh process** each for
[TypeScript](parity/reports/stress-ts.txt) and [Rust](parity/reports/stress-rust.txt).
The last two show medians of [seven separate pairs](parity/reports/stress-paired.json)
on logical CPU 5, alternating which binary runs first, with the same Rust
benchmark at `3d0ac1f` and `e5d75bd`. Compare within the pairs. Machine load
varied substantially between experiments. The first simulation pass
includes deferred initialization such as the reference's lazy accessors.
The five subsequent steps are timed together.

| Stage, ms | TS single | Rust single | Rust before, paired | Rust after, paired |
| --- | ---: | ---: | ---: | ---: |
| createWorld | 14.2 | 0.051 | 72.014 | 0.067 |
| addEntity + components | 875.1 | 651.627 | 881.910 | 644.400 |
| first query | 0.0 | 0.000 | 0.001 | 0.001 |
| stepWorld x1 | 1653.8 | 18.654 | 24.079 | 21.838 |
| stepWorld x5 | 105.6 | 107.531 | 120.114 | 114.211 |
| serialize binary | 588.4 | 118.176 | 144.237 | 149.317 |
| deserialize binary (new world) | 409.2 | 199.778 | 315.697 | 248.013 |
| delta serializer first (full) frame | 548.6 | 234.277 | 287.649 | 307.158 |
| remove 1000 entities | 1.5 | 0.053 | 0.052 | 0.042 |
| delta frame after a step | 390.4 | 65.646 | 98.541 | 94.532 |
| apply delta | 95.2 | 41.496 | 45.599 | 53.211 |
| Peak RSS, MiB | — | — | 1,525.69 | 1,287.43 |

The paired peak fell by 238 MiB, including another world for the replica.
Creation now defers touching most zero-filled pages. Population and load
still pay for the pages they write. The later paired run also shows costs
that rose, particularly the full first send and apply. Across the earlier
pairs at `d1c22e0`, population changed from 734.557 to 551.765 ms,
five steps from 101.636 to 88.616 ms and incremental sends from 62.547
to 67.567 ms. That last result motivated the separate delta experiment below.
The two sets of pairs have different baseline times, so a comparison across
sets would be misleading.

The [exchange log](parity/reports/stress-exchange.txt) verifies the full
184,055,096-byte snapshot, 71,994,204-byte delta and 184,045,096-byte
result after restoration. TypeScript and Rust each received their own and
the other implementation's packets.

## What the profiles changed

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
git archive HEAD parity/bench/basic.ts rust/crates/minecs/benches/compare \
  rust/crates/minecs/examples/generated/bench.rs | tar -x -C "$base"
(cd "$base" && npm run bench:compare)
npm run bench:compare
```

For the paired stress comparison, build each benchmark with
`cargo bench --locked --manifest-path rust/Cargo.toml --bench stress --no-run`
in each directory. Run the resulting executables directly in alternating
order on one logical CPU. For example, `/usr/bin/time -v taskset -c 5 <stress>`
reports maximum RSS and the program reports stage timings. Leave
`MINECS_STRESS_N` unset. For a smaller check, set it to 4096 for the
native stress or exchange command. The original TypeScript stress script
always specifies four million.
