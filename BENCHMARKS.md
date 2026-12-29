# minECS measurements

At 50,000 entities the movement and health systems took **64.22 ms in
Rust and 232.92 ms in TypeScript for 100 steps**. Rust's generated constructor
added 50,000 positions in 0.79 ms and added velocity and health in 2.34 ms.
TypeScript was faster on both dynamic insertion workloads. Positions took
3.37 ms in TypeScript and 3.94 ms in Rust. Adding velocity and health took
8.31 ms in TypeScript and 8.66 ms in Rust.

Across [six pairs of pinned native runs](rust/OPTIMIZATIONS.md), dynamic
position insertion fell from 6.28 to 3.96 ms and adding velocity and health
fell from 13.14 to 8.86 ms. Heap profiling measured 300,040 fewer malloc
calls per complete workload. Membership checks fell from
0.184 to 0.138 ms and the full packet write rose from 1.659 to 1.778 ms.
Results depend on the allocator, runtime, scheduling and host load.
Compare measurements within each experiment.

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
at `3d0ac1f`. Both runs measure the general API separately from the generated
path and use identical generated bindings.

| Measurement | TS 1k | Rust 1k | TS 50k | Rust 50k | Earlier Rust 50k |
| --- | ---: | ---: | ---: | ---: | ---: |
| `world` | 0.09792 | 0.00393 | 1.63642 | 0.04353 | 0.28397 |
| `addEntity` | 0.00997 | 0.00353 | 0.59479 | 0.15878 | 0.15753 |
| `removeBare` | 0.07576 | 0.01629 | 2.45717 | 0.75263 | 0.78484 |
| `addPosition` | 0.14190 | 0.07943 | 3.36565 | 3.93735 | 6.18164 |
| `addTwo` | 0.23811 | 0.17315 | 8.31349 | 8.66025 | 12.89664 |
| `addNumeric` | 0.12661 | 0.01606 | 3.38469 | 0.79492 | 0.79605 |
| `addNumericTwo` | 0.27249 | 0.04712 | 8.06957 | 2.33654 | 2.32089 |
| `defineQuery` | 0.00261 | 0.00020 | 0.01422 | 0.00038 | 0.00040 |
| `queryFirst` | 0.03068 | 0.00486 | 1.20064 | 0.20405 | 0.20048 |
| `queryIterate` | 0.03109 | 0.00739 | 2.94399 | 0.30678 | 0.30519 |
| `queryHas` | 0.01707 | 0.00299 | 0.81956 | 0.14427 | 0.18152 |
| `hasComponent` | 0.01469 | 0.00034 | 0.57230 | 0.01487 | 0.01388 |
| `entityExists` | 0.01168 | 0.00095 | 0.42452 | 0.04553 | 0.05462 |
| `read` | 0.01614 | 0.00150 | 0.62171 | 0.07287 | 0.19138 |
| `write` | 0.01676 | 0.00169 | 0.50887 | 0.08298 | 0.10989 |
| `readWrite` | 0.68883 | 0.27878 | 53.53294 | 13.91506 | 13.81191 |
| `generatedReadWrite` | 0.70070 | 0.27797 | 51.57549 | 13.91046 | 14.76216 |
| `step` | 4.75572 | 1.28058 | 232.92047 | 64.22062 | 73.98906 |
| `json` | 0.30086 | 0.67173 | — | — | — |
| `loadJson` | 0.52747 | 0.60801 | — | — | — |
| `binary` | 0.15361 | 0.03786 | 3.66972 | 1.75969 | 1.63442 |
| `loadBinary` | 0.17742 | 0.05728 | 5.39465 | 2.90533 | 4.22512 |
| `delta` | 0.01523 | 0.00170 | 0.16631 | 0.03162 | 0.04516 |
| `applyDelta` | 0.01671 | 0.00633 | 0.28288 | 0.25185 | 0.24649 |
| `removeComponent` | 0.08882 | 0.02915 | 3.13555 | 1.26640 | 1.25173 |
| `removeEntity` | 0.16309 | 0.03867 | 6.00263 | 1.96177 | 1.98390 |
| `recycle` | 0.00628 | 0.00162 | 0.23558 | 0.07813 | 0.07837 |
| Peak RSS, MiB | 119.55 | 5.38 | 811.83 | 31.83 | 34.00 |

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
| `world` | 0.23798 | 0.00711 | 0.41224 | 0.01186 |
| `addEntity` | 0.06418 | 0.01636 | 0.09213 | 0.03252 |
| `addPosition` | 0.33992 | 0.39848 | 0.64609 | 0.78417 |
| `addTwo` | 0.82476 | 0.92118 | 1.55818 | 1.74506 |
| `addNumeric` | 0.38266 | 0.07861 | 0.64713 | 0.16304 |
| `addNumericTwo` | 0.81344 | 0.22930 | 1.55199 | 0.45717 |
| `queryIterate` | 0.15040 | 0.03181 | 0.49538 | 0.06578 |
| `readWrite` | 4.38185 | 1.40040 | 8.54232 | 2.77143 |
| `step` | 23.73725 | 6.40301 | 47.28034 | 12.86580 |
| `binary` | 0.31602 | 0.17355 | 0.78640 | 0.34656 |
| `loadBinary` | 0.51991 | 0.24953 | 1.00009 | 0.48612 |
| `delta` | 0.02937 | 0.00402 | 0.03692 | 0.00695 |
| `applyDelta` | 0.04119 | 0.02582 | 0.06853 | 0.05053 |
| `removeEntity` | 0.58372 | 0.18678 | 1.10942 | 0.43093 |
| Peak RSS, MiB | 197.59 | 6.73 | 269.41 | 9.31 |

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
| `spawnDespawnStep` (mixed 1,000) | 36.16967 | 7.91385 | 9.31366 |
| `vectorBinary` (mixed 1,000) | 0.27233 | 0.06261 | 0.06121 |
| `vectorLoad` (mixed 1,000) | 0.42270 | 0.08704 | 0.12259 |
| `vectorChangeSend` (mixed 1,000) | 0.16317 | 0.01300 | 0.01197 |
| `vectorApply` (mixed 1,000) | 0.04450 | 0.00695 | 0.00684 |
| Peak RSS, MiB (mixed 1,000) | 198.13 | 6.64 | 7.55 |
| `world350` (complex 1,000) | 5.50052 | 0.50924 | 0.94197 |
| `populate350` (complex 1,000) | 22.93882 | 1.69651 | 3.98831 |
| `tagStores` (complex 1,000) | 0.04858 | 0.00323 | 0.00437 |
| `typedStores` (complex 1,000) | 3.57041 | 0.46194 | 0.50391 |
| `mixedStores` (complex 1,000) | 0.65748 | 0.06040 | 0.44921 |
| Peak RSS, MiB (complex 1,000) | 1,061.53 | 56.24 | 70.78 |
| `world350` (complex 10,000) | 40.61707 | 3.67536 | 9.57210 |
| Peak RSS, MiB (complex 10,000) | 1,351.72 | 75.94 | 99.50 |
| `world350` (complex 50,000) | 136.52454 | 20.04882 | 39.16762 |
| Peak RSS, MiB (complex 50,000) | 2,218.43 | 351.17 | 472.52 |
| `binary350` (complex 800) | 2.47594 | 0.94458 | 1.04367 |
| `load350` (complex 800) | 11.72102 | 2.01447 | 3.76897 |
| `delta350` (complex 800) | 0.12074 | 0.06343 | 0.06322 |
| `apply350` (complex 800) | 0.07424 | 0.05030 | 0.05040 |
| Peak RSS, MiB (complex 800) | 874.04 | 61.39 | 69.91 |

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
benchmark at `3d0ac1f` and `0fbd91a`. Compare within the pairs. Machine load
varied substantially between experiments. The first simulation pass
includes deferred initialization such as the reference's lazy accessors.
The five subsequent steps are timed together.

| Stage, ms | TS single | Rust single | Rust before, paired | Rust after, paired |
| --- | ---: | ---: | ---: | ---: |
| createWorld | 12.0 | 0.046 | 52.920 | 0.054 |
| addEntity + components | 815.0 | 502.871 | 744.999 | 509.885 |
| first query | 0.0 | 0.000 | 0.000 | 0.000 |
| stepWorld x1 | 1598.6 | 17.013 | 20.611 | 17.291 |
| stepWorld x5 | 95.3 | 85.177 | 103.258 | 87.486 |
| serialize binary | 538.4 | 90.791 | 96.104 | 91.691 |
| deserialize binary (new world) | 358.3 | 165.599 | 233.886 | 159.803 |
| delta serializer first (full) frame | 598.9 | 134.100 | 206.183 | 135.185 |
| remove 1000 entities | 1.2 | 0.037 | 0.038 | 0.038 |
| delta frame after a step | 317.3 | 55.779 | 69.126 | 56.713 |
| apply delta | 76.4 | 35.560 | 35.747 | 35.895 |
| Peak RSS, MiB | — | 1,287.02 | 1,525.81 | 1,287.57 |

The paired peak fell by 238 MiB, including the replica. Creation now defers
touching most zero-filled pages. Population and load still pay for the
pages they write. Both sends took less time in these pairs. Applying the
delta took 0.15 ms longer. The [earlier paired measurements](parity/reports/stress-paired.json)
used other intermediate revisions and host conditions.

With a single name column and one name per thousand slots, memory growth
after population fell from 167.98 to 48.88 MiB. Writing and reading those
4,000 names cost more. With all four million names populated, memory growth
rose from 289.93 to 290.96 MiB. The [detailed results](rust/OPTIMIZATIONS.md)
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
