# Differential replay

Run these commands from the repository root with the npm dependencies and stable Rust installed.

| Command | Work |
| --- | --- |
| `node parity/run.mjs` | All recorded fixtures, four seeds of 100 decisions, a three-world trace of 25 decisions and four ticks with packet checks after every action |
| `node parity/run.mjs --extended` | Release build, all fixtures, 64 seeds of 500 decisions, eight three-world seeds of 200 decisions, 256 ticks with per-action packet checks and a 25,000-frame simulation |
| `npm run test:parity:lockstep` | Replay 2,048 ticks with full and incremental byte comparisons after every action |
| `node parity/run.mjs --extended --seed 3 --lockstep 32` | Reproduce a per-action packet replay by seed and tick count |
| `node parity/run.mjs --seed 3 --steps 500` | Reproduce one randomized trace |
| `node parity/run.mjs --seed 32 --random 16 --steps 400` | Run seeds 32 through 47 |
| `node parity/run.mjs --multi-world 1 --seed 3 --steps 200` | Replay one three-world trace with 100 component types |
| `node parity/run.mjs --seed 0 --frames 25000` | Replay a long simulation and compare final host and replica bytes |
| `node parity/run.mjs --fixture parity/fixtures/movement.json` | Compare one operation array against the live reference |
| `node parity/run.mjs --extended --fixture "$(node parity/generators/dynamic-density.mjs 65537)"` | Replay a sparse-to-dense dynamic column with a live entity at ID 65,536. Use 257 slots for a short run. |
| `node parity/run.mjs --record` | Regenerate every checked-in recording directly from TypeScript |
| `MINECS_STRESS_N=4096 npm run test:stress:parity` | Compare the receivers' baseline and post-delta snapshots byte for byte in all four directions. Rust also reloads the TypeScript baseline in place. Omit the size override for four million entities. |
| `node parity/check-harness.mjs` | Check isolation, recordings, special numbers, comparison and reduction |
| `npx tsc -p parity/tsconfig.json` | Type-check the TypeScript adapter |
| `cargo test --manifest-path rust/Cargo.toml -p minecs-interop` | Replay recorded traces with native and injected payloads, offline from Node |

A decision can expand to several operations. For example, a delta transfer emits one generation and one application. The long simulation uses the same numeric component handles and system registration as the generated example. It compares the host and replica state hashes after every transfer and checks the final serialized bytes. Wall-clock durations depend on the machine. Timing comparisons use the order, names and call counts of systems.

The [three-world generator](generators/multi-world.mjs) runs the same inputs on a host and a client that also draws. A third world follows the host by snapshot and deltas. It exercises four bitmask generations, integer-like and non-ASCII names, reversed query arguments, callback mutations, ID reuse, fixed arrays and timing instrumentation. The generator checks all three hashes periodically and compares final bytes. The [query-order fixture](fixtures/query-order-worlds.json) records how the first definition of a query in one world fixes its generation order in another.

The [per-action replay](generators/lockstep.mjs) compares the dynamic and generated insertion paths with a third world devoted to full snapshots. Saving the live sender for every check would mark its active streams for resend and prevent ordinary list patches. Each action is applied to all three worlds. The harness compares their state, snapshots the third, and emits and compares packets from both streams. A fourth world follows the incremental stream. A fifth reloads each snapshot. Both must serialize back to the exact snapshot bytes. The second pass exchanges both packet types between languages. This includes duplicate and invalid additions, negative zero, slot 16 on a partial page, stale query membership and recycling.

## What is checked

[reference.mjs](reference.mjs) builds the TypeScript runner directly against `src/` with Vite. Every trace gets a fresh instance to isolate the module-level registries, including during reduction. The native runner reads the same operation array on stdin and streams an observation per line. Only the test adapters depend on this protocol.

1. The default and extended commands check the live TypeScript results against the [recordings](reference/). Each JSON line contains a complete observation for the corresponding operation. Review any recording changes against the TypeScript behavior.
2. Both implementations run the trace with their own snapshots and deltas. The comparator visits fields and keys in order and reports the first differing operation and value. Binary payloads and Base64 are checked byte-for-byte with no numeric tolerance.
3. For traces containing transfers, a second pass loads the TypeScript producer's payloads into Rust and the Rust producer's payloads into TypeScript. Both executions are compared with a fresh TypeScript baseline through the end of the trace. Cross-load counts include operations that deliberately check errors, such as applying a delta out of sequence.
4. A randomized mismatch saves its seed, command and first differing field under `parity/reports/local/`. The reducer drops operation ranges and their dependent symbolic references, replays the candidate, and keeps reductions reproducing the failure. For byte differences it also allows shifted offsets with the same expected and actual byte. Reproduce the resulting JSON with `--fixture`. Copy confirmed regressions into `fixtures/` and run `--record`.

The observation includes every live world's size, frame, cursor, entity and free lists, ordered component layout, member IDs, raw column values below the cursor including dead slots, query generations and masks, current and deferred members, dirty state, and timing counts. The observer reads raw storage to avoid creating dirty marks. An explicit `get` or `snapshot` uses the normal accessor path. The result or error message and all callback events accompany each observation. Validation compares the user-facing exception message. TypeScript-specific exception objects and stack traces stay local.

## Operation format

A trace is a JSON array. World names default to `main`. The `as` of `addEntity` binds the actual id for later use in any world. A stale symbol still refers to the same slot after reuse. Numeric IDs are accepted too.

Generated traces require `expectError: null` for success or a specific exception message for an intentional failure. A `matchWorlds` list compares the operation's target with each named world after execution. For additions, `captureInput: true` records the supplied object's final graph under `input`, including changes made before an exception. See [validation side effects](fixtures/override-effects.json) and [out-of-order columns](fixtures/rotated-row.json).

Use `retainInput` to save the original argument by name. The [alias trace](fixtures/input-aliases.json) checks changes from both sides of a shared object, the private copy of a fixed array and the loss of aliasing after reload. The [projection probe](override-projection.mjs) exercises callbacks that cannot be expressed in JSON. Its [native counterparts](../rust/crates/minecs/tests/overrides.rs) check the same events and side effects.

```json
[
  {"op":"registerComponent","name":"Position","fields":{"x":{"type":"number","default":0}}},
  {"op":"createWorld","size":8},
  {"op":"addEntity","as":"player"},
  {"op":"addComponent","entity":"player","component":"Position","data":{"x":10}},
  {"op":"createDeltaSerializer","as":"stream"},
  {"op":"generateDelta","serializer":"stream","as":"baseline"},
  {"op":"deserializeWorld","world":"peer","from":"baseline"},
  {"op":"set","entity":"player","component":"Position","field":"x","value":12},
  {"op":"generateDelta","serializer":"stream","as":"patch"},
  {"op":"applyDelta","world":"peer","from":"patch"},
  {"op":"snapshot","world":"peer"}
]
```

| Operations | Inputs |
| --- | --- |
| `registerComponent` | `name`, optional `category`, ordered `fields`. The [column trace](fixtures/columns.json) demonstrates scalars, arrays, entity references, enums, nested schemas, maps, defaults, required and nullable values. Use `nullable: true` for `@type(...) @nullable()` or `nullable: "aboveType"` for [the reverse order](fixtures/nullable-order.json). |
| `registerSystem` | `name`, `components`, optional `category`, `draw`, `depth`, `runEmpty`, `frameMod`, `frameModOffset`, `onRun`, `onInit`, `onCleanup`. The [iteration trace](fixtures/iteration.json) shows conditional actions and structural mutation. |
| `getSystem`, `getSystemsByType`, `systemQuery`, `systemHas` | Look up a system or execute its query by `name`. Membership takes `entity`. [Draw queries](fixtures/draw-lookup.json) always preview pending exits. Grouped lookup takes `component` and returns descriptor groups in public order. |
| `nullableTypedColumns` | List typed columns for which Yage rejects nullable metadata. |
| `createWorld`, `deleteWorld` | Creation accepts optional `size`, `components`, `systems`. |
| `addEntity`, `removeEntity`, `entityExists` | Creation accepts `as`. Other operations use `entity`. |
| `isComponentRegistered`, `hasComponent`, `addComponent`, `removeComponent`, `disableComponent` | `component` and, for membership operations, `entity`. Addition accepts `data`, `reset`, `generated`, `requireBinding`, `captureInput`, `retainInput` and `integrity`. |
| `getInput`, `setInputIndex` | Read the object saved as `input`, or assign `value` to a nested `field` and `index`. |
| `get`, `getIndex`, `set`, `setIndex`, `copy`, `sum` | `component`, `entity`, `field`. Setters take `value`, indexed operations take `index`. Copy takes a `source` address. Sum adds the same numeric field on `other` to this entity. |
| `query`, `peek`, `queryHas`, `sortQuery` | `components`, with `entity` for membership or `descending` to reverse the sort. |
| `setFrame` | Set the world frame to `value`, including fractional or [exceptional numbers](fixtures/frame-boundaries.json). |
| `stepWorld`, `stepWorldDraw`, `stepWorldTiming`, `clearWorldTiming`, `runSystem`, `destroySystem` | Manual execution and explicit destruction accept the system `name`. Use [hooks](fixtures/hooks-only.json) to exercise a class without a per-entity method. |
| `snapshot` | Whole world by default, or supply `entity` and optionally `component`. |
| `hashWorldState` | Save a downstream state hash `as` a name. Use `sameAs` to check equality with a prior hash. |
| `serializeWorld`, `deserializeWorld` | Save `as` a name and load `from` it. Modes are `binary` (default), `view`, `base64`, `json` (in-memory graph), `jsonText` (exact JSON.stringify text). `sameAs` compares another saved output. |
| `createDeltaSerializer`, `generateDelta`, `resetDelta`, `applyDelta` | Create `as` a name. Generate or reset by `serializer` name. Save each generation `as` a payload, optionally using `view: true`. Deserialize the first payload. Apply later deltas using `from`. |

The [movement fixture](fixtures/movement.json) selects the [decorated TypeScript classes](typescript/movement.ts) and [generated-style Rust descriptors and typed handles](../rust/crates/minecs-interop/src/generated.rs). Reads precede writes, so both same-entity and distinct-entity sums work without simultaneous mutable references. The [Rust generator](../rust/GENERATED.md) emits typed constructors and accessors from the runtime schemas. The shared movement system body is handwritten in the form a compiler can emit.

In the lockstep replay, `requireBinding: true` rules out a silent dynamic fallback when the expected numeric layout is missing. An incomplete input to a bound constructor still requires general validation. The `generated: true` sums use emitted getters and setters for `Packed` and `Precise`. The replay also shuffles mixed-field rows, including integer keys, explicit undefined, missing properties and errors that still write defaults.

For an ordinary property bag the optional `integrity` field accepts `"frozen"`, `"sealed"` or `"nonextensible"`. The replay rotates these through shuffled rows. The [protected input fixture](fixtures/protected-input.json) compares caller-visible defaults, shared nested objects, projections, errors and delta restoration. The [copied keys fixture](fixtures/copied-keys.json) checks the private copy used by validation, including shadowed keys and inherited undefined values in reused slots.

The [numeric insertion fixture](fixtures/numeric-add.json) adds complete `x`, `y` rows with `generated: true` through Rust's generated constructors, which use `add_numbers` for eligible complete rows and repeats them in a second world through `add_component`. It compares hooks, validation failures, exact deltas and final bytes. The [dynamic fixture](fixtures/sparse-dynamic.json) checks high slot addresses, object aliases, partial writes and ID reuse. The optional [density generator](generators/dynamic-density.mjs) allocates the entire world through initialization hooks, fills and removes names, resets the slots and recycles the highest ID. It saves only the operations in `reports/local/` because every observation includes every slot below the cursor.

The [state hash fixture](fixtures/yage-state-hash.json) checks the algorithm in [Yage’s StateHash.ts at b932ce7](https://github.com/YageStudios/yage/blob/b932ce74d3e2094145a0fe94d078b9de422926c8/engine/game/StateHash.ts) against this checkout of minECS. Both adapters take the JSON world, overwrite `queryMap` with `{}` and `dirtyQueries` with `[]`, then hash UTF-8 JSON text with two wrapping 32-bit FNV-1a lanes. The [TypeScript](typescript/state-hash.ts) and [Rust](../rust/crates/minecs-interop/src/state_hash.rs) adapters compute independent 16-digit hexadecimal results. A lazy query normally leaves the hash unchanged. Integer-like query keys can cause minECS to include `queryOrder`, which survives Yage’s projection and changes the hash. This test runs the hashing algorithm in isolation from the game.

The [dispatch case](fixtures/yage-dispatch.json) checks the metadata used by Yage's category and per-entity lookup. It distinguishes lazy membership from committed results and includes world-specific system selection. The [ownership case](fixtures/yage-owned.json) mirrors the cleanup in Yage's [Owned system](https://github.com/YageStudios/yage/blob/b932ce74d3e2094145a0fe94d078b9de422926c8/engine/systems/core/Owned.ts) with a 10,000-slot world, JSON restore and delta peer.

### Older producers

The [0.2.4 migration case](fixtures/yage-0.2.4.json) embeds data generated by the exact minECS tag pinned by Yage. It loads a version 5 full packet, JSON text, Base64 and four changes, including removal and ID reuse. Both current producers also relay the changes to a version 6 peer and compare state hashes. Replay needs only the fixture. With the tag available locally, `npm run test:legacy` also rebuilds the [original producer](legacy.mjs) directly from Git and checks the archived bytes, including the older reader's rejection of version 6. Regenerate those input packets separately with `node parity/legacy.mjs --record` before `npm run parity:record`.

## Values and edge cases

Plain JSON values retain their meaning. Omit a property for absence. Explicit undefined, an array hole, negative zero and non-finite numbers use a single `$` key with value `undefined`, `hole`, `-0`, `nan`, `inf` or `-inf`. The [graph fixture](fixtures/graphs.json) illustrates the `typed`, `map`, `set`, `date`, `bigint`, `utf16` and literal `object` tags. A `ref` tag's zero-based `id` points to an object already visited in the current value, numbered in preorder. This includes cycles and aliases. Use `copy` to share a value between component fields.

The [JSON text trace](fixtures/json-text.json) checks the exact text that a downstream consumer can hash, including ordering, exponent notation, control characters and escaped lone surrogates. Text inherently loses some JavaScript values. The binary tests compare every byte of the richer representation. [Borrowed shapes](fixtures/delta-borrowed-shapes.json) freezes the extra shape emitted by TypeScript when an empty shape list is reused during dirty-value comparison. This was isolated from seed 0 at 500 decisions.
