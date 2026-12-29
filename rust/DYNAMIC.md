# Dynamic fields at four million entities

The [stress workload](crates/minecs/benches/stress.rs) adds `StressName` to one entity in a thousand. At four million entities the previous column initialized four million 32-byte `Value` instances for 4,000 names. The [new storage](crates/minecs/src/storage/column/dynamic.rs) keeps a four-byte index per 16 entity ids and a contiguous vector of populated pages. Numeric columns keep their native typed storage.

## Measurements

The following experiment isolates the page layout. See
[the integrated measurements](OPTIMIZATIONS.md) for results including
the later insertion and packet-writing changes.

The [isolated benchmark](crates/minecs/tests/dynamic_benchmark.rs) creates a world with only `StressName`, adds four million entities, then uses ordinary `add_component` with `{ name: "e" + id }` at the selected stride. A sparse run writes every thousandth id. A dense run writes every id. The [full stress benchmark](crates/minecs/benches/stress.rs) also creates positions, velocities, tags and a system.

All figures are medians on Linux x86-64, AMD Ryzen 9 7950X, pinned to logical CPU 11, rustc 1.97.0, LLVM 22.1.6, Cargo release profile with no extra flags. Both binaries used commit `3d0ac1f`. The second had only the dynamic storage changes in the library. This isolates the results from other improvements to component addition.

| Operation | 4,000 names before | 4,000 names after | 4,000,000 names before | 4,000,000 names after |
| --- | ---: | ---: | ---: | ---: |
| Create world, ms | 54.126 | 0.020 | 53.918 | 0.020 |
| Allocate entities, ms | 24.336 | 24.382 | 24.776 | 24.234 |
| Add names, ms | 9.191 | 9.674 | 649.813 | 686.689 |
| All three stages, ms | 87.477 | 34.396 | 728.429 | 710.942 |
| First accessor pass, ms | 0.109 | 0.326 | 108.137 | 105.923 |
| Warm accessor pass, ms | 0.109 | 0.139 | 108.162 | 105.948 |
| First full column scan, ms | 4.396 | 2.279 | 4.283 | 4.055 |
| Warm full column scan, ms | 4.216 | 2.328 | 4.173 | 4.079 |
| RSS growth at creation, MiB | 122.09 | 0.08 | 122.09 | 0.08 |
| RSS growth after adding names, MiB | 167.98 | 48.89 | 289.93 | 290.95 |

Each density used nine pairs of fresh processes, alternating which binary ran first. Each process ran four pairs of reads and scans. Accessor passes used `World::read` on populated ids, including string cloning. Scans used `Column::raw` on all four million slots, as a snapshot writer would. Every pass checked the sum of string lengths. Warm times use the median of the last three passes in each process. Combined times are medians of per-process totals. [Raw samples, build details and variant descriptions](../parity/reports/dynamic-profile.json) include all exploratory measurements.

Memory is the change in process `VmRSS` from before world creation. Linux can defer committing zero-filled pages. The 0.08 MiB at creation includes only resident memory. The page index itself occupies 1,000,000 bytes, and the sparse run uses 4,000 pages of 512 bytes before allocator slack. CPU affinity limits scheduling variability but does not isolate the machine. Small differences, particularly dense read timings, can vary across runs.

Sparse worlds save about 119 MiB after population. The first write to each page incurs initialization work, and each read checks a page number. Adding four million names took 36.9 ms longer and used about 1 MiB more memory. The warmed pass over 4,000 populated names took 0.030 ms longer. Worlds that eventually touch most pages should budget for dense storage, including the vector's unused capacity.

## Layout and behavior

- Zero in the index means all 16 slots read as `Some(&Value::Undefined)`. Reading, resetting or assigning undefined to an untouched page needs no page allocation. A nonzero entry is a one-based page number.
- Full binary snapshots and fresh delta baselines skip pages with a zero index. An incremental resend can clear prior values, so the resync path visits absent slots too. See [wire order](WIRE.md#masks-and-columns-all-modes).
- The first concrete write appends one page. Its physical position can depend on write order. Snapshots and deltas still visit logical ids in the established order. Moving pages preserves object handles and their shared identities.
- Removing or disabling a component preserves its data. Resetting one slot keeps its page. A store reset discards indexed values, clears the index and retains vector capacity for reuse. The [ordinary property at `u32::MAX`](../parity/fixtures/dynamic-array-property.json) survives in-place loads just as it survives JavaScript `Array.fill`. Explicit `Column::reset` clears it too.
- Out-of-range writes stay in a separate list. A read of an unassigned out-of-range property returns `None` through `raw`. Growing a store transfers newly addressable properties, including aliases. The last partial page never expands logical capacity. When a mixed store grows, setting the JavaScript array length deletes indices at or beyond that length. The private TypeScript resize helper skips dynamic-only stores. Rust's low-level `Store::resize` grows their logical capacity while preserving overflow properties. World capacity remains fixed.
- [Regression tests](crates/minecs/tests/dynamic_storage.rs) check sparse and dense writes, absent values, overflow properties, growth, reset, aliases, defaults, residuals, entity reuse, three snapshot modes and multi-frame deltas. The same tests ran against both storage implementations.

## Other layouts tried

Exploratory runs used two pairs per density for each comparison. Individually boxed 16-slot pages took 21.73 ms for a dense scan versus 4.35 ms for the original vector. Even 512-slot boxes took 10.86 ms. Packing pages in one vector avoided these per-page allocations. Packed sizes 4, 16, 32 and 128 used 50.26, 48.86, 50.30 and 61.67 MiB respectively after sparse population. Sixteen slots gave the lowest memory use in that comparison. Skipping the index for a sequential prefix added an extra storage state, saved about 1 MiB in the dense run and slowed sparse scans. Boxing the metadata and duplicating the dynamic branch in the live-view reader gave no consistent advantage.

## Reproduction

Run these from the repository root for the current implementation. The optional benchmark prints one JSON object per process. On platforms without Linux process counters the RSS entries are null.

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p minecs --test dynamic_storage
for stride in 1000 1; do
  MINECS_NAME_STRIDE=$stride cargo test --locked --release --manifest-path rust/Cargo.toml \
    -p minecs --test dynamic_benchmark -- --ignored --nocapture --test-threads=1
done
```

For matched builds, extract two copies of the baseline into an ignored directory and copy only the new storage into the second. The following Linux commands use the same benchmark source in both. Choose an available logical CPU if 11 is unavailable.

```sh
mkdir -p rust/target
profile=$(mktemp -d "$PWD/rust/target/name-profile.XXXXXXXX")
src=rust/crates/minecs
for variant in dense lazy; do
  mkdir -p "$profile/$variant"
  git archive 3d0ac1f rust | tar -x -C "$profile/$variant"
  cp "$src/tests/dynamic_benchmark.rs" "$profile/$variant/$src/tests/"
done
git archive ccef56d "$src/src/storage/column.rs" "$src/src/storage/column/dynamic.rs" \
  | tar -x -C "$profile/lazy"
for variant in dense lazy; do
  CARGO_TARGET_DIR="$profile/$variant/out" cargo test --locked --release \
    --manifest-path "$profile/$variant/rust/Cargo.toml" -p minecs --test dynamic_benchmark --no-run
done
for pair in 0 1 2 3 4 5 6 7 8; do
  order="dense lazy"
  if [ "$((pair % 2))" = 1 ]; then order="lazy dense"; fi
  for stride in 1000 1; do
    for variant in $order; do
      binary=$(find "$profile/$variant/out/release/deps" -type f -name 'dynamic_benchmark-*' -perm -111)
      echo "$pair $variant $stride"
      MINECS_NAME_STRIDE=$stride taskset -c 11 "$binary" --ignored --nocapture --test-threads=1
    done
  done
done
```
