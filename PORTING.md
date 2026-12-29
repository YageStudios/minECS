# minECS native port

The executable specification is the unchanged TypeScript tree at 01dec01 (0.2.5).
The initial `npm test -- --run` under Node 26.15.1 / Vitest 4.0.18 passed all
829 enabled cases across 39 files. No failures. One opt-in stress case was skipped.
[Full baseline inventory](parity/reports/baseline.json) lists the expanded tests
by source file. [Additional captures](parity/reports/characterization.json)
pin callback, recycling, empty-query, residual and required-field behavior.

## Public surface and internals

- [x] Audit downstream code and versions, capture baseline, preserve TS
- [ ] Component, type, defaultValue, nullable, required, Schema, PrimitiveType,
  componentList, getComponentByType, Constructor, WorldComponent
- [ ] TYPES, TYPES_ENUM, TYPES_NAMES, UNSIGNED_MAX, altNumberTypes, simpleToBitecs,
  simpleToTypeKey, StringToEnum, EnumToString, isQuery
- [ ] Storage, defaults, validation, JS conversions and dynamic object graphs
- [ ] World, CreateWorldOptions, createWorld, deleteWorld, addEntity, removeEntity,
  entityExists, isComponentRegistered, addComponent, removeComponent, disableComponent,
  hasComponent, accessor and raw store
- [ ] snapshot, EntitySnapshot, WorldSnapshot
- [ ] SparseSet, Query, QueryInstance, defineQuery, has, peek, deferred commit
- [ ] System, SystemImpl, DrawSystemImpl, ReadOnlyWorld, getSystem, getSystemsByType,
  init, cleanup, destroy, run, runAll, stepWorld, stepWorldDraw, scheduler
- [ ] SystemTiming, WorldTiming, stepWorldTiming, clearWorldTiming
- [ ] workerWorld, WorkerWorldOptions, WorldWorker, WorldPort, SharedValues
- [ ] SerializedEntity, SerializedWorld, SerializedQuery, SharedPath, SerialMode,
  serializeWorld, serializeWorldView, deserializeWorld, binary versions 4–6,
  base64, JSON, BinaryIO, ValueCodec, load and layout restoration
- [ ] DeltaTracking, createDeltaSerializer, serialize, serializeView, reset, applyDelta
- [ ] Compiler target, read/write metadata, alias safety and examples

## Verification

- [ ] Rust cases for each applicable baseline suite and regression cases
- [ ] Shared operation runner, symbolic ids, tagged numbers, shrinking and reproduction
- [ ] Four-way snapshot and delta tests, long simulations and randomized stress
- [ ] Equivalent warmed benchmarks including 350 components and four million entities
- [ ] CI, coverage, debug, release, fmt, clippy, wasm, final TS baseline
- [ ] Architecture, mapping, compatibility and measurements
