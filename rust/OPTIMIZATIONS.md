# Native optimization measurements

These pairs measure the Rust runtime at `0fbd91a` on the same inputs as the
earlier revisions below. The [main benchmark report](../BENCHMARKS.md) has
the warmed TypeScript comparison and the complete simulation timings.
The [raw samples](../parity/reports/paired.json) include every measured
duration and the revision used on each side.

## Reproduction

Run `npm run bench:profiles` from the root on Linux with stable Rust,
Node, Git, tar, taskset and GNU memusage. The command needs the port's
incremental history, available in the Git bundle. The single patch carries
the final sources and recorded results. To measure only the current checkout,
run `npm run bench:compare` and `npm run test:stress:rust`.

[The paired driver](../parity/bench/paired.mjs) extracts ordinary archives
under `rust/target`, copies identical benchmark sources and generated bindings
into each and compiles them with Cargo's locked release or bench profile.
It builds the committed runtime at HEAD. It launches each pair in alternating
order, checks the consumed results and writes `parity/reports/local/paired.json`.
Set `PROFILE_CPU` and `STORAGE_CPU` to available logical CPUs. The following
short check runs every workload once per variant.

```sh
PROFILE_CPU=5 STORAGE_CPU=11 PROFILE_PAIRS=1 STRESS_PAIRS=1 npm run bench:profiles
```

Measurements used Linux x86-64 on an AMD Ryzen 9 7950X, rustc 1.97.0,
LLVM 22.1.6, no extra Rust flags. Timed processes were pinned to logical CPU 5
except the name-storage runs on CPU 11. Allocation counters were unpinned. No samples were excluded.
The CPU was shared with normal host services. The tables give medians in
milliseconds unless a row specifies another unit.

## Whole runtime at 50,000 entities

The earlier runtime is `3d0ac1f`. Six pairs each ran five warmups then
nine samples per process, for 54 measured samples per cell. Position and
the two additional components use ordinary `World::add_component` with
fresh property bags. The generated comparisons use `add_numbers` through
the emitted row constructors in a second world. Both binaries use the same
generated source. Accessor updates and system steps cover 100 passes.

| Measurement | Earlier | Current |
| --- | ---: | ---: |
| `world` | 0.2846 | 0.0505 |
| `addPosition` | 6.2834 | 3.9604 |
| `addTwo` | 13.1413 | 8.8598 |
| `addNumeric` | 0.8056 | 0.8031 |
| `addNumericTwo` | 2.3632 | 2.3719 |
| `generatedReadWrite` | 14.9973 | 13.9921 |
| `step` | 75.0164 | 65.0361 |
| `queryHas` | 0.1843 | 0.1384 |
| `binary` | 1.6585 | 1.7776 |
| `loadBinary` | 4.3151 | 2.9983 |
| `delta` | 0.0445 | 0.0313 |
| `applyDelta` | 0.2516 | 0.2461 |

A separate `memusage --no-timer <compare> basic 50000 1 0` run counts
the entire process, including both insertion paths, setup and serialization.
Heap totals include allocations subsequently freed. The counters measure
allocation requests independently of resident memory.

| Allocation metric | Earlier | Current |
| --- | ---: | ---: |
| malloc calls | 600,739 | 300,699 |
| realloc calls | 480 | 480 |
| calloc calls | 55 | 59 |
| Bytes requested | 98,755,414 | 74,958,757 |
| Peak heap bytes | 33,732,425 | 30,559,217 |

## Input order and defaults

The [row profile](crates/minecs/tests/insertion_benchmark.rs) compares the
previous physical-order optimization at `5cb09ac` with the current code.
It creates a fresh property bag per entity, adds 50,000 components per
sample and verifies every field after timing. Rotation moves the first key
to the end. Partial input supplies the first half of those rotated keys.
An empty object selects cached defaults. For each row type, the first three
of 12 iterations per process warm the code. Six pairs give 54 retained
iterations per cell.

| Fields | Ordered before | Ordered now | Rotated before | Rotated now | Partial before | Partial now | Empty before | Empty now |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2 | 3.683 | 3.604 | 8.897 | 4.073 | 11.997 | 8.768 | 4.131 | 2.927 |
| 4 | 4.759 | 4.750 | 15.321 | 5.670 | 20.136 | 13.679 | 5.405 | 3.202 |
| 8 | 7.597 | 7.579 | 29.375 | 9.693 | 35.135 | 21.680 | 7.912 | 3.911 |

For up to eight shuffled scalar fields, a stack array holds the positions
of the validated input values. This avoids repeating the key search when
writing each column. A partial bag can use the same path once defaults fill
it. Ordered rows have no width limit. Wider shuffled rows keep the general
path. The [schema guide](SCHEMA.md#validated-input-and-property-names)
describes guard conditions and observable writes.

Forcing the entire row check inline made the two-field case faster in an
exploratory run, but the eight-field shuffled case took 11.22 ms versus
9.59 ms with an ordinary inline hint. The full force-inline variant was
discarded. The final comparison above includes all accepted changes.

## Four million dynamic slots

The [name profile](crates/minecs/tests/dynamic_benchmark.rs) creates a
four-million-slot world with one string column. Sparse writes touch every
thousandth entity. Dense writes touch every entity. These are eight pairs
of fresh processes per density versus `3d0ac1f`. Each read pass clones
the populated strings through the accessor. Each scan inspects every slot
through `Column::raw`. All passes verify string lengths. Warm measurements
use the median of the last three passes per process. RSS growth is the
difference from process VmRSS before world creation.

| Measurement | Sparse before | Sparse now | Dense before | Dense now |
| --- | ---: | ---: | ---: | ---: |
| Create world | 52.365 | 0.020 | 53.133 | 0.022 |
| Add entities | 23.580 | 23.471 | 23.597 | 23.910 |
| Add names | 8.891 | 9.188 | 620.132 | 591.423 |
| Create through population | 84.807 | 32.752 | 696.923 | 615.363 |
| First accessor pass | 0.106 | 0.255 | 106.180 | 103.290 |
| Warm accessor pass | 0.111 | 0.127 | 105.423 | 103.126 |
| First column scan | 4.163 | 2.253 | 4.074 | 3.883 |
| Warm column scan | 4.099 | 2.303 | 4.090 | 3.877 |
| RSS growth, created (MiB) | 122.09 | 0.07 | 122.09 | 0.07 |
| RSS growth, populated (MiB) | 167.98 | 48.88 | 289.93 | 290.96 |

The index occupies about 1 MiB per four million slots. Dense storage pays
that overhead on top of the slots themselves. The [page-layout experiment](DYNAMIC.md)
separates the cost of paging from faster dynamic insertion. A first write
still initializes its entire 16-slot page and sparse accessor reads can
cost more. Linux can defer committing the zero-filled index.

## Full packet scans

The [wire profile](crates/minecs/tests/dynamic_wire_benchmark.rs) compares
`08664b8` with the current writer. Six pairs each run 12 iterations, with
three warmups. Slots are populated in reverse order. Every snapshot and
fresh delta baseline must match the original full packet byte for byte.
Both timed paths reuse their buffer capacity. Resetting the serializer
between baseline sends is outside the timer.

| Slots and populated names | Snapshot before | Snapshot now | Baseline before | Baseline now |
| --- | ---: | ---: | ---: | ---: |
| 50,000 empty | 0.0557 | 0.0382 | 0.1757 | 0.0400 |
| 50,000 dense | 0.5150 | 0.4436 | 9.3914 | 7.2835 |
| 4,000,000 with 4,000 names | 5.2320 | 3.8068 | 68.3385 | 5.3743 |

Skipping untouched pages avoids checking millions of undefined slots
against a fresh shadow map. A first trial using page traversal alone
raised the dense baseline median from 8.60 to 9.03 ms. Skipping held-object
lookups for primitive values removed that extra work. The writer still
follows shared object graphs, registers shape definitions in logical id
order and visits explicit clears during resynchronization. See the
[wire rules](WIRE.md#masks-and-columns-all-modes).

## Membership lookup and numeric sends

An intermediate integrated build at `9defdb6` spent 0.231 ms on 50,000
membership checks, compared with 0.185 ms on the original optimized-build
baseline. A separate [comparison of variants](../parity/reports/membership-wire-profile.json)
used the same benchmark, input, build profile and CPU 5. Each round ran
every variant once in rotating order. The initial comparison used three
rounds of nine samples after five warmups. A second used five rounds,
giving 45 measurements per variant. The large stress runs used four rounds
of fresh processes. Each program checked its outputs.

| Median | Before tuning | Query only | Query and direct shadow writes |
| --- | ---: | ---: | ---: |
| Membership, 50,000 checks | 0.23476 | 0.14693 | 0.13840 |
| Full binary, 50,000 entities | 1.79802 | 1.79649 | 1.77666 |
| Incremental send, 50,000 entities | 0.03199 | 0.03205 | 0.03116 |
| Full binary, four million entities | 94.277 | 94.050 | 91.726 |
| Initial delta baseline, four million entities | 140.972 | 140.906 | 135.216 |
| Incremental send, four million entities | 56.382 | 56.302 | 56.647 |

For [membership](crates/minecs/src/query.rs), the caller can inline
the materialized sparse set check. Only an unmaterialized draw query for
a live id resolves masks and can return an error. The [numeric writer](crates/minecs/src/wire/encode.rs)
resolves the matching shadow slice once for the initial full send. It
writes the same nonzero values in the same order, including negative zero.

A single stack buffer with a variable starting offset raised the small
snapshot median from 1.790 to 2.471 ms in the first experiment. Reserving
space per entry took 1.984 ms in the second. Separate ten- and twelve-byte
buffers brought the small delta to 0.028 ms and the large delta to
55.299 ms, with a small snapshot median of 1.803 ms. The final version
keeps the simpler writer and the direct shadow update. The [packet
tests](WIRE.md#reproduction-and-regression-coverage) check both index widths.
