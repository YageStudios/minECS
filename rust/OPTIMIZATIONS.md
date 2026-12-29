# Native optimization measurements

These pairs measure the Rust runtime at `5af11cd` on the same inputs as the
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
| `world` | 0.2852 | 0.0495 |
| `addPosition` | 6.2715 | 3.9344 |
| `addTwo` | 13.1714 | 8.7967 |
| `addNumeric` | 0.8061 | 0.8014 |
| `addNumericTwo` | 2.3622 | 2.3523 |
| `generatedReadWrite` | 14.9821 | 13.9857 |
| `step` | 74.8679 | 63.7288 |
| `queryHas` | 0.1847 | 0.2333 |
| `binary` | 1.6569 | 1.7640 |
| `loadBinary` | 4.2892 | 3.0350 |
| `delta` | 0.0444 | 0.0323 |
| `applyDelta` | 0.2508 | 0.2488 |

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
| 2 | 3.671 | 3.629 | 8.881 | 4.065 | 11.684 | 8.645 | 4.108 | 2.913 |
| 4 | 4.744 | 4.731 | 15.283 | 5.621 | 20.036 | 13.558 | 5.384 | 3.163 |
| 8 | 7.605 | 7.696 | 29.415 | 9.935 | 34.785 | 21.743 | 7.877 | 3.970 |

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
| Create world | 52.597 | 0.018 | 53.271 | 0.020 |
| Add entities | 23.667 | 23.649 | 23.657 | 23.969 |
| Add names | 8.724 | 9.205 | 623.293 | 590.606 |
| Create through population | 84.899 | 32.822 | 700.337 | 614.675 |
| First accessor pass | 0.107 | 0.280 | 105.666 | 102.939 |
| Warm accessor pass | 0.108 | 0.130 | 105.404 | 103.024 |
| First column scan | 4.205 | 2.260 | 4.069 | 3.901 |
| Warm column scan | 4.076 | 2.315 | 4.058 | 3.882 |
| RSS growth, created (MiB) | 122.09 | 0.02 | 122.09 | 0.03 |
| RSS growth, populated (MiB) | 167.98 | 48.84 | 289.93 | 290.91 |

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
| 50,000 empty | 0.0556 | 0.0384 | 0.1783 | 0.0398 |
| 50,000 dense | 0.5224 | 0.4229 | 9.3186 | 7.2668 |
| 4,000,000 with 4,000 names | 5.1122 | 3.7424 | 68.2078 | 5.3251 |

Skipping untouched pages avoids checking millions of undefined slots
against a fresh shadow map. A first trial using page traversal alone
raised the dense baseline median from 8.60 to 9.03 ms. Skipping held-object
lookups for primitive values removed that extra work. The writer still
follows shared object graphs, registers shape definitions in logical id
order and visits explicit clears during resynchronization. See the
[wire rules](WIRE.md#masks-and-columns-all-modes).
