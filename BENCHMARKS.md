# minECS measurements

At 50,000 entities the movement and health systems took **67.20 ms in
Rust and 237.29 ms in TypeScript for 100 steps**. Rust's general component
insertion still took longer than V8's in that run. A generated constructor
added 50,000 positions in 0.80 ms, compared with 3.97 ms for the Rust
dynamic API and 3.42 ms for the TypeScript API. All numbers below are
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

The [raw samples](parity/reports/benchmarks.json) include all four sizes.
The last column uses the same driver on the [earlier Rust runtime](parity/reports/before-optimization.json)
at `3d0ac1f`. The comparison holds the generated modules constant. Both
runs include the general API and a separate generated path.

| Measurement | TS 1k | Rust 1k | TS 50k | Rust 50k | Earlier Rust 50k |
| --- | ---: | ---: | ---: | ---: | ---: |
| `world` | 0.25486 | 0.00389 | 1.76832 | 0.05318 | 0.31540 |
| `addEntity` | 0.01616 | 0.00358 | 0.74785 | 0.15814 | 0.16102 |
| `removeBare` | 0.08064 | 0.01562 | 2.50447 | 0.79353 | 0.75471 |
| `addPosition` | 0.18128 | 0.08031 | 3.42174 | 3.97158 | 6.34472 |
| `addTwo` | 0.26521 | 0.18282 | 8.04161 | 8.71565 | 13.04419 |
| `addNumeric` | 0.23035 | 0.01629 | 3.51630 | 0.79522 | 0.80869 |
| `addNumericTwo` | 0.68331 | 0.04798 | 8.10680 | 2.32841 | 2.36116 |
| `defineQuery` | 0.00772 | 0.00025 | 0.01745 | 0.00045 | 0.00058 |
| `queryFirst` | 0.04355 | 0.00533 | 1.21688 | 0.20525 | 0.21376 |
| `queryIterate` | 0.04439 | 0.01019 | 2.94216 | 0.46100 | 0.31163 |
| `queryHas` | 0.01874 | 0.00393 | 0.79408 | 0.18387 | 0.18443 |
| `hasComponent` | 0.01648 | 0.00032 | 0.66742 | 0.01391 | 0.01392 |
| `entityExists` | 0.01157 | 0.00116 | 0.42649 | 0.05493 | 0.04601 |
| `read` | 0.04900 | 0.00142 | 0.57149 | 0.06406 | 0.19307 |
| `write` | 0.01891 | 0.00174 | 0.39765 | 0.08286 | 0.21752 |
| `readWrite` | 0.90369 | 0.29527 | 53.40380 | 13.92005 | 14.00280 |
| `generatedReadWrite` | 0.75444 | 0.28645 | 52.57632 | 13.87402 | 14.98665 |
| `step` | 5.78884 | 1.35131 | 237.28665 | 67.20034 | 75.21138 |
| `json` | 0.59525 | 0.86421 | — | — | — |
| `loadJson` | 1.02911 | 0.76868 | — | — | — |
| `binary` | 0.24409 | 0.04112 | 3.65905 | 1.74140 | 1.69812 |
| `loadBinary` | 0.40820 | 0.06103 | 4.99776 | 2.97757 | 4.63592 |
| `delta` | 0.02557 | 0.00182 | 0.18042 | 0.03149 | 0.04513 |
| `applyDelta` | 0.02964 | 0.00654 | 0.28555 | 0.24553 | 0.25122 |
| `removeComponent` | 0.10926 | 0.02821 | 3.11077 | 1.26507 | 1.28128 |
| `removeEntity` | 0.20125 | 0.03949 | 6.40951 | 1.97101 | 2.01279 |
| `recycle` | 0.00790 | 0.00164 | 0.25162 | 0.07882 | 0.07861 |
| Peak RSS, MiB | 121.93 | 5.36 | 779.43 | 31.44 | 34.11 |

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
| `world` | 0.50680 | 0.01140 | 0.64890 | 0.01678 |
| `addEntity` | 0.08926 | 0.01682 | 0.11297 | 0.03301 |
| `addPosition` | 0.38617 | 0.40723 | 0.69291 | 0.81864 |
| `addTwo` | 1.46530 | 1.02037 | 2.31073 | 1.76963 |
| `addNumeric` | 0.43100 | 0.08055 | 0.72938 | 0.16042 |
| `addNumericTwo` | 1.31544 | 0.24617 | 2.01036 | 0.47529 |
| `queryIterate` | 0.15243 | 0.04728 | 0.52553 | 0.09355 |
| `readWrite` | 5.71460 | 1.52235 | 10.12648 | 2.80630 |
| `step` | 30.80742 | 7.50684 | 64.13986 | 13.55023 |
| `binary` | 0.88015 | 0.23455 | 0.96066 | 0.35307 |
| `loadBinary` | 1.59352 | 0.33593 | 1.56314 | 0.57395 |
| `delta` | 0.05105 | 0.00596 | 0.06736 | 0.00790 |
| `applyDelta` | 0.05430 | 0.02848 | 0.08954 | 0.05357 |
| `removeEntity` | 0.68617 | 0.21318 | 1.41719 | 0.45490 |
| Peak RSS, MiB | 199.14 | 6.70 | 259.71 | 9.07 |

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
| `spawnDespawnStep` (mixed 1,000) | 37.85962 | 8.37601 | 9.44138 |
| `vectorBinary` (mixed 1,000) | 0.27571 | 0.06259 | 0.06185 |
| `vectorLoad` (mixed 1,000) | 0.45617 | 0.08962 | 0.13632 |
| `vectorChangeSend` (mixed 1,000) | 0.22813 | 0.01211 | 0.01272 |
| `vectorApply` (mixed 1,000) | 0.04358 | 0.00714 | 0.00726 |
| Peak RSS, MiB (mixed 1,000) | 199.12 | 6.63 | 7.55 |
| `world350` (complex 1,000) | 6.00151 | 0.57866 | 0.93909 |
| `populate350` (complex 1,000) | 27.25923 | 2.01356 | 3.91924 |
| `tagStores` (complex 1,000) | 0.05256 | 0.00384 | 0.00352 |
| `typedStores` (complex 1,000) | 4.05605 | 0.52213 | 0.49450 |
| `mixedStores` (complex 1,000) | 0.51957 | 0.06420 | 0.45179 |
| Peak RSS, MiB (complex 1,000) | 1,047.12 | 56.25 | 70.80 |
| `world350` (complex 10,000) | 41.34780 | 3.84427 | 9.46107 |
| Peak RSS, MiB (complex 10,000) | 1,338.88 | 76.07 | 99.48 |
| `world350` (complex 50,000) | 145.10214 | 19.70450 | 38.25257 |
| Peak RSS, MiB (complex 50,000) | 2,221.05 | 351.75 | 472.57 |
| `binary350` (complex 800) | 2.64497 | 1.00826 | 1.08632 |
| `load350` (complex 800) | 10.21094 | 2.10515 | 3.70949 |
| `delta350` (complex 800) | 0.11512 | 0.06327 | 0.06323 |
| `apply350` (complex 800) | 0.05574 | 0.04941 | 0.04916 |
| Peak RSS, MiB (complex 800) | 840.76 | 61.36 | 70.36 |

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
| addEntity + components | 875.1 | 543.445 | 881.910 | 644.400 |
| first query | 0.0 | 0.001 | 0.001 | 0.001 |
| stepWorld x1 | 1653.8 | 17.954 | 24.079 | 21.838 |
| stepWorld x5 | 105.6 | 89.953 | 120.114 | 114.211 |
| serialize binary | 588.4 | 103.157 | 144.237 | 149.317 |
| deserialize binary (new world) | 409.2 | 170.651 | 315.697 | 248.013 |
| delta serializer first (full) frame | 548.6 | 205.923 | 287.649 | 307.158 |
| remove 1000 entities | 1.5 | 0.036 | 0.052 | 0.042 |
| delta frame after a step | 390.4 | 57.699 | 98.541 | 94.532 |
| apply delta | 95.2 | 35.992 | 45.599 | 53.211 |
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
