# minECS native port

The executable specification is the unchanged TypeScript tree at 01dec01 (0.2.5).
The initial `npm test -- --run` under Node 26.15.1 / Vitest 4.0.18 passed all
829 enabled cases across 39 files. No failures. One opt-in stress case was skipped.
[Full baseline inventory](parity/reports/baseline.json) lists the expanded tests
by source file. [Additional captures](parity/reports/characterization.json)
pin callback, recycling, empty-query, residual and required-field behavior.

The original `npm run lint` exits before checking TypeScript because ESLint
9 requires a flat config. With `ESLINT_USE_FLAT_CONFIG=false` the existing
config finds six errors across three unchanged files. Two unused imports
(`simpleToBitecs`, `INDEX_IO`) each trigger two rules, and `System.ts`
uses the broad `Function` type twice. `npm run lint:parity` checks the new
harness separately. The original test and benchmark sources remain intact.

## Public surface and internals

The [export map](COMPATIBILITY.md) gives the callable Rust equivalent and
the [architecture](ARCHITECTURE.md) covers ownership and ordering. The
[schema guide](rust/SCHEMA.md), [wire spec](rust/WIRE.md) and
[native worker guide](rust/WORKER.md) cover implementation details.

- [x] Audit downstream code and versions, capture baseline, preserve TS
- [x] Component, type, defaultValue, nullable, required, Schema, PrimitiveType,
  componentList, getComponentByType, Constructor, WorldComponent
- [x] TYPES, TYPES_ENUM, TYPES_NAMES, UNSIGNED_MAX, altNumberTypes, simpleToBitecs,
  simpleToTypeKey, StringToEnum, EnumToString, isQuery
- [x] Storage, defaults, validation, JS conversions and dynamic object graphs
- [x] World, CreateWorldOptions, createWorld, deleteWorld, addEntity, removeEntity,
  entityExists, isComponentRegistered, addComponent, removeComponent, disableComponent,
  hasComponent, accessor and raw store
- [x] snapshot, EntitySnapshot, WorldSnapshot
- [x] SparseSet, Query, QueryInstance, defineQuery, has, peek, deferred commit
- [x] System, SystemImpl, DrawSystemImpl, ReadOnlyWorld, getSystem, getSystemsByType,
  init, cleanup, destroy, run, runAll, stepWorld, stepWorldDraw, scheduler
- [x] SystemTiming, WorldTiming, stepWorldTiming, clearWorldTiming
- [x] workerWorld, WorkerWorldOptions, WorldWorker, WorldPort, SharedValues
- [x] SerializedEntity, SerializedWorld, SerializedQuery, SharedPath, SerialMode,
  serializeWorld, serializeWorldView, deserializeWorld, binary versions 4–6,
  base64, JSON, BinaryIO, ValueCodec, load and layout restoration
- [x] DeltaTracking, createDeltaSerializer, serialize, serializeView, reset, applyDelta
- [x] Compiler target, read/write metadata, alias safety and
  [generated](rust/crates/minecs/examples/generated.rs) and
  [handwritten](rust/crates/minecs/examples/handwritten.rs) examples

## Measured optimizations

- [x] Capture the pre-optimization runtime at `3d0ac1f`. Keep the dynamic
  `addPosition` and `addTwo` path independent of the generated benchmarks.
- [x] Generate constructors and typed field bindings from schemas. Compile
  and exercise movement, packed numbers, dynamic fallbacks and validation.
- [x] Reuse validated fields in physical order and measure allocation
  counts for short property names. Check duplicate keys and JS order.
- [x] Compare sparse and dense layouts for four million dynamic slots.
  See [measurements and rejected layouts](rust/DYNAMIC.md).
- [x] Compare across the 65,536 boundary through the full sparse, dense,
  empty, repopulated and recycled sequence. Check aliases, reset and deltas.
- [x] Repeat four-million-entity snapshot and delta exchange after integration.
- [x] Publish [matched full workload measurements and allocation profiles](BENCHMARKS.md).

## Optimization verification against 01dec01

- [x] Verify generated numeric insertion checks entity existence, registration
  and duplicate membership before reading an aliased override object.
- [x] Record the caller's object on both success and failure. Compare default
  writes, partial array writes, numeric keys, repeated names, nested validation
  and the original typed array after copy-on-conversion.
- [x] Compare complete numeric rows with rotated input keys through 33 fields,
  including changes to order, callback writes, narrowing, reuse and packets.
- [x] Preserve ordinary array properties at `u32::MAX` across in-place loads.
  Check partial pages, dense growth, truncation and long-lived object aliases.
- [x] Exercise independent generated and dynamic streams after every action.
  Check both against a snapshot-only world, a restored copy and a delta peer.
  Fail on unexpected errors even if both implementations agree.
- [x] Require generated bindings for known numeric rows and compare emitted
  narrow accessors on equal and distinct entity ids.
- [x] Check typed-array projection restarts against the TypeScript probe,
  including alias writes to missing keys after copying.
- [x] Compare caller-held lists, fixed arrays and nested objects after
  mutations from either side and after in-place snapshot restoration.
- [x] Skip unpopulated pages on full sends. Verify every prefix of a
  sparsely populated column, including partial pages and cleared slots.
- [x] Exercise shuffled eight-field rows throughout the simulation, including
  defaults written before errors and numeric keys across column groups.
- [x] Model frozen, sealed and non-extensible bags, including validation on
  private shallow copies. Check shared children, array alternatives,
  repeated projections and JS keys inherited on the temporary copy.
- [x] Capture the first full list send separately from later patches and
  verify narrow and wide binary64 delta entries through the highest id.
  Preserve negative zero, a subnormal, infinity and a specific quiet NaN.
- [x] Keep pending query exits and unmaterialized draw membership correct
  with the same query definition in multiple worlds.
- [x] Check receiver bytes before and after applying the four-million-entity
  delta in all four directions, including a reused Rust receiver.
- [x] Repeat the [paired release benchmarks](rust/OPTIMIZATIONS.md) and
  full validation matrix after integration.

## Verification

- [x] [Suite mapping](parity/reports/test-map.md) for all 39 baseline suites and
  the opt-in stress test. Related cases share native tests or operation traces.
- [x] Shared operation runner, symbolic ids, tagged numbers, shrinking and reproduction
- [x] Four-way snapshot and delta tests, long simulations and randomized stress
- [x] Equivalent warmed benchmarks including 350 components and four million entities
- [x] [Continuous integration](.github/workflows/compatibility.yml) for both
  runtimes, strict analysis of the port, cross-language captures and coverage
- [x] Final debug, release, coverage, format, lint, WebAssembly and TS baseline
- [x] Architecture, mapping, compatibility and measurements

## Behavior found by replay

- [x] The first 1,032-operation comparison passed across 12 traces.
- [x] Extended seed 0 reached a packet with an unexpected shape definition.
  The reference reuses a cached empty shape list. The native writer now
  reproduces its extra definition. Keep the reduced fixture.
- [x] The opt-in TypeScript stress case passed at 4,000,000 entities.
- [x] Reproduce downstream hashing, including numeric query names and queryOrder.
- [x] Late registration after a smaller load retains the shorter typed stores.
- [x] After failed JSON loads, earlier rows stay dirty but no full resync occurs.
- [x] Track a fixed-array getter even on a read, preserve view identity in the observer.
- [x] Retain the order-sensitive nullability of nested schemas and arrays.
- [x] Keep TypeScript's bit collision after reloading exactly 31 components in JSON.
- [x] Rerun removal hooks only when cleanup causes a query join or rejoin.
- [x] Check frame arithmetic, including JavaScript's safe integer boundary.
- [x] Reject writes to unspecified fields and keep out-of-range dynamic
  properties distinct from ignored typed writes.
- [x] Match f64 shadow comparisons for multiple consumers and duplicate dirty ids.
- [x] Check narrow typed aliasing, explicit destruction and hook-only batches.
- [x] Keep renderer queries read-only between steps, including manual
  renderers and missing component errors on live ids.
- [x] Re-run the complete matrix and recheck all 26 saved development
  failures individually, including the original negative-zero simulation.
- [x] Recheck six more failures in the alias, input effect, property key,
  property order, protected input and copied key traces after fixing the
  corresponding override behavior.
- [x] Verify the distributable patch in both directions at `01dec01` and
  compare the applied tree with the committed files and executable bits.

## Build and verify

Use stable Rust and Node 26.15.1 from the repository root. The core builds
using Cargo alone. The npm commands that launch Cargo are conveniences.
The legacy test reads the local Git objects for tag `v0.2.4`, so use a clone
with that history. A shallow checkout can still replay the captured files.

```sh
npm ci
npm run tsc
npm run test:ts
npm run build:rust
npm run test:rust
npm run test:rust:release
npm run lint:parity
npm run test:parity
npm run test:legacy
```

For a shorter edit cycle, target a native suite or one
[operation trace](parity/README.md). Run the complete matrix before release.

```sh
cargo test --manifest-path rust/Cargo.toml -p minecs --test wire
node parity/run.mjs --fixture parity/fixtures/movement.json
npm run test:parity -- --seed 0 --steps 500
npm run test:parity:random
npm run test:parity:extended
npm run test:parity:lockstep
npm run test:rust:extended
PARITY_SEEDS=500 npm run test:ts -- test/parity/fuzz.test.ts --testTimeout=0
node parity/run.mjs --extended --fixture "$(node parity/generators/dynamic-density.mjs 65537)"
npm run test:stress:rust
NODE_OPTIONS=--max-old-space-size=8192 npm run stress
npm run test:stress:parity
npm run bench:compare
npm run bench:profiles
```

The optional Linux comparison `bench:profiles` requires the incremental Git
history and CPU affinity tools described in [BENCHMARKS.md](BENCHMARKS.md).
The stress tests require several GiB of memory. Use
`MINECS_STRESS_N=4096 npm run test:stress:parity` for a smaller exchange.
The original Vitest benchmarks write their own text files in the root.
Use a fresh checkout or preserve local measurement files when running them.

```sh
rustup component add clippy rustfmt llvm-tools-preview
rustup target add wasm32-unknown-unknown
(
  cd rust
  cargo fmt --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  cargo test --workspace --release
  cargo test --workspace --release -- --ignored --nocapture
  cargo build --release -p minecs --target wasm32-unknown-unknown
  RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
  cargo run --locked -p minecs --example generated
  cargo run --locked -p minecs --example handwritten
)
npm run test:wasm
npm run test:coverage:rust
npm run test:coverage:ts
```

Regenerate only from the source of truth, then review the diff. Native
bindings come from [the component descriptors](rust/GENERATED.md).
Only the TypeScript runner creates expected observations.

```sh
cargo run --locked --manifest-path rust/Cargo.toml -p minecs-codegen --example regenerate
npm run parity:record
git diff --exit-code -- parity/reference parity/reports/characterization.json rust/crates
```

## Verification record

Run locally on Linux x86-64, Node 26.15.1, rustc 1.97.0, validation and
benchmark revision `0fbd91a`. The baseline [test inventory](parity/reports/baseline.json)
includes every expanded test name. The [suite map](parity/reports/test-map.md)
records the corresponding native tests, benchmarks, fixtures and
language-specific adaptations. Counts differ because many native tests
loop over modes, component kinds, capacities and seeds.

| Check | Result |
| --- | --- |
| Clean npm install, build, TypeScript type check | Passed. The original 829 enabled cases passed again. The skipped stress case passed separately at 4,000,000 entities. |
| Rust workspace | 267 passed in debug and 267 in release, including doc tests. All seven opt-in tests also passed in release. |
| Coverage | TypeScript `src/` lines 97.14%. Rust LLVM lines 97.50% runtime, 94.29% generator, 91.64% replay adapter, 96.59% combined. CI checks the 80% floor for TypeScript and separately for each Rust crate. |
| Static checks | Rust formatting, Clippy with warnings denied, rustdoc with warnings denied, strict harness lint and type checking passed. See the original lint issue above. |
| Handwritten and generated examples | Passed natively and as `wasm32-unknown-unknown` programs with zero host imports. Regeneration left the bindings unchanged. A separate Cargo project also ran the [build script and spawn example](rust/GENERATED.md#use-the-emitter-in-a-game). |
| Fixtures | 47 checked-in traces with 1,531 operations. Tests compare the live TypeScript reference, captured output and Rust results. |
| Wire regression packets | [23 TypeScript packets](rust/crates/minecs/tests/wire_golden.json), including eight narrow and wide patches for idle, repeated, cleared and restored values. |
| Default parity | 3,016 operations, 53 traces, 313 cross-loads each way. |
| Random replay and reproduction | 12,114 operations in 16 traces, 970 cross-loads each way. Seed 0 alone reproduced 750 operations and 73 cross-loads each way. |
| Legacy migration | 31 operations, five cross-loads each way. Verified the tagged 0.2.4 producer, incremental packets, hash and rejection of v6 by the legacy reader. |
| Stress exchange | Full 184,055,096 bytes, delta 71,994,204 bytes, restored 184,045,096 bytes, identical in all four directions. See [record](parity/reports/stress-exchange.txt). |
| Extended replay | 88,985 operations, 121 traces, 5,494 cross-loads each way. Includes 64 random traces, eight three-world traces, 256 lockstep ticks and a 25,000-frame simulation. |
| Per-action checks | 2,048 ticks, 42,211 operations, 8,440 cross-loads each way. Dynamic and generated paths, full snapshots, incremental sends and restored worlds compared after every action. |
| High-density dynamic storage | Sparse, dense, cleared and reused storage with 65,537 slots passed 34 observations and five transfers each way. |
| Seeded lockstep suites | 500 seeds in both the TypeScript fuzz suite (8 cases) and Rust reference suite (30 cases including the fuzz tests). |
| Long replay | Seed 2,112, 256 random traces, 16 three-world traces and 100,000 frames. Passed 540,413 operations and 32,938 cross-loads each way. |
| Larger replay | Seed 2,368, 1,024 random traces, 32 three-world traces, 4,096 lockstep ticks and a 200,000-frame simulation. Passed 732,366 operations and 51,513 cross-loads each way. |
| Benchmarks | Nine samples after five warmups on each of nine workloads and scales. All 81 measured packet length and checksum comparisons passed on each build. Paired profiling used six pairs for 50,000 entities and eight for four million. |
| Packaging | npm dry run retained both JS and declaration outputs and excluded native sources and test reports. |

Reproduce the two long runs with the commands below. Each operation checks
observable state. In the larger replay the lockstep portion alone checked
83,951 operations with 16,788 cross-loads each way. The separate 200,000-frame
simulation checks state at every step and exchanges periodic packets.

```sh
node parity/run.mjs --extended --seed 2112 --random 256 --steps 1000 --multi-world 16 --frames 100000
node parity/run.mjs --extended --seed 2368 --random 1024 --steps 250 --multi-world 32 --frames 200000 --lockstep 4096
```

## Applying the delivery

Use one of the three artifacts. The full patch and the history bundle
both use base commit `01dec01fc56e2d57162de881b36288f13ec05bb7`.
On a clean checkout of that commit, with the artifacts in the parent
directory, apply the full patch with these commands.

```sh
git apply --check ../minecs-rust.patch
git apply ../minecs-rust.patch
```

For a checkout already at `f9f8f68981b855923ee191ff848301ebb816930a`,
use `minecs-optimizations.patch` in both commands. It contains only the
changes since that intermediate port.

To retain the intermediate commits for the [paired profiles](rust/OPTIMIZATIONS.md),
use the bundle in a clone containing the base history. This creates a
local branch for the port.

```sh
git bundle verify ../minecs-rust.bundle
git fetch ../minecs-rust.bundle refs/heads/main:refs/heads/minecs-native
git switch minecs-native
```

## Integration boundaries

- [Yage](COMPATIBILITY.md#yage-integration) pins minECS 0.2.4. A v5 peer
  cannot read the v6 writer in either current runtime. Upgrade the readers
  before switching the producer. The engine-specific tests exercise its
  access, scheduling, ownership cleanup, restore and hash conventions.
  A complete Yage game build remains separate.
- [Language and platform adaptations](COMPATIBILITY.md#boundaries)
  include explicit registries and lifecycle methods, UTF-8 keys and
  native worker publication boundaries. Browser shared buffers require
  host support. Console SDK integration and the full TypeScript compiler
  are outside this port.
- CI is configured in the repository. Verification here was local.
  Timing results apply to the [measured workloads](BENCHMARKS.md).
