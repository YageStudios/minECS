# minECS native port

The executable specification is the unchanged TypeScript tree at 01dec01 (0.2.5).
The initial `npm test -- --run` under Node 26.15.1 / Vitest 4.0.18 passed all
829 enabled cases across 39 files. No failures. One opt-in stress case was skipped.
[Full baseline inventory](parity/reports/baseline.json) lists the expanded tests
by source file. [Additional captures](parity/reports/characterization.json)
pin callback, recycling, empty-query, residual and required-field behavior.

## Public surface and internals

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

## Verification

- [x] [Suite mapping](parity/reports/test-map.md) for all 39 baseline suites and
  the opt-in stress test. Related cases share native tests or operation traces.
- [x] Shared operation runner, symbolic ids, tagged numbers, shrinking and reproduction
- [x] Four-way snapshot and delta tests, long simulations and randomized stress
- [ ] Equivalent warmed benchmarks including 350 components and four million entities
- [ ] CI, coverage, debug, release, fmt, clippy, wasm, final TS baseline
- [ ] Architecture, mapping, compatibility and measurements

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
- [ ] Check frame arithmetic, including JavaScript's safe integer boundary.
- [ ] Re-run the complete matrix on the final tree and verify the distributable patch.
