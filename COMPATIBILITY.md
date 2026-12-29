# TypeScript and Rust compatibility

The reference is [minECS 0.2.5 at 01dec01](https://github.com/YageStudios/minECS/tree/01dec01/src).
Both implementations write wire version 6 and read versions 4, 5 and 6.
Use the same schema names, types, physical field order and array lengths
on both ends. Version 6 **cannot be read by minECS 0.2.4**.

## API map

The tables cover [index.ts](src/index.ts) including the exports of
[Types.ts](src/Types.ts). Native names are in the `minecs` crate. Where
TypeScript overloads a function by value shape, Rust uses separate methods
or an enum. Fallible operations return `minecs::Result<T>`. Use `?` or
handle the message at the call site.

### Metadata and components

| TypeScript | Rust equivalent |
| --- | --- |
| `@Component`, `Schema`, `Constructor<T>` | Build a `Schema`, call `Registry::register`. Use `Schema::plain` for a nested class. A marker type with `ComponentHandle<T>` identifies a generated class. |
| `@type`, `PrimitiveType` | `Field::new`, `FieldType`, `FieldType::from_name`, `Field::or_type`. See [all scalar, fixed, dynamic, reference and nested fields](rust/SCHEMA.md). |
| `@defaultValue`, `@required`, `@nullable` | `Field::default_value`, `required`, `nullable` or `nullable_before_type` in decorator application order. |
| `componentList`, `getComponentByType` | `Registry::component_list`, `get_component_by_type`. `World::component_list` is the world's selected layout. |
| `WorldComponent`, `world(C)` | `WorldComponent`, `World::component`, `schema`, `component_layout`. `component_id` resolves a name. |
| `world(C, eid)` | `World::accessor` and `Accessor::{read_named, write_named}`, or `World::{get, set}` with a typed field handle. `read_raw` bypasses accessor conversion and tracking. |
| `TYPES`, `TYPES_ENUM`, `TYPES_NAMES` | Ordered `TYPES` entries with key strings and `NumericType` values, `NumericType::from_key` and `type_name`. |
| `UNSIGNED_MAX`, `altNumberTypes`, `simpleToBitecs`, `simpleToTypeKey` | `UNSIGNED_MAX`, `ALT_NUMBER_TYPES`, `simple_to_bitecs`, `simple_to_type_key`. |
| `StringToEnum`, `EnumToString`, `isQuery` | `string_to_enum`, `enum_to_string`, `is_query` for dynamic values. Native queries have distinct types. |

### Worlds, queries and systems

| TypeScript | Rust equivalent |
| --- | --- |
| `World`, `CreateWorldOptions`, `createWorld` | `World`, `WorldOptions { components, systems }`, `Registry::create_world(size, options)` or `world()` for 1,000 slots. Use `Some(vec![])` for an empty selection. |
| `deleteWorld` | `World::delete_world(self)` or drop. Explicit `System::destroy` is a separate call. |
| `addEntity`, `removeEntity`, `entityExists` | `World::{add_entity, remove_entity, entity_exists}`. Inspect `entities()`, `removed()`, `entity_cursor()`, `size()`, `capacity()` and `frame()`. |
| `isComponentRegistered`, `hasComponent` | `is_component_registered`, `is_component_registered_by_name`, `has_component`. |
| `addComponent`, `removeComponent`, `disableComponent` | `World::{add_component, remove_component, disable_component}`. Omitted data is `&Value::Undefined`, default reset is `true`. A generated complete numeric row can use `add_numbers`. |
| `snapshot`, `EntitySnapshot`, `WorldSnapshot` | `World::{snapshot, snapshot_entity, snapshot_component}` and `Accessor::snapshot` return shallow `Value` graphs. |
| `defineQuery`, `QueryInstance`, `Query` | `Registry::define_query` by name or `World::define_query` by id. `QueryInstance::{execute, try_has, has, peek, for_each}` uses a world's `Query` and `SparseSet`. Also `World::{query, query_has, peek, sort_query, commit_removals}`. |
| `@System`, `SystemImpl` | `Registry::system` with `SystemDescriptor::new` and a factory implementing `System`. `depth`, `category`, `frame_mod`, `frame_mod_offset`, `run_empty` and `access` are descriptor fields. |
| `DrawSystemImpl`, `ReadOnlyWorld` | `SystemDescriptor::draw`, `DrawSystem` and `&World`. Use `peek` and raw or typed reads. An explicit draw batch can implement `System` with `draw = true`. |
| `init`, `cleanup`, `destroy`, `run`, `runAll` | Trait methods `init`, `cleanup`, `destroy`, `run`, `run_all`. `World::run_system` invokes a batch with the world's drawing and timing context. |
| `getSystem`, `getSystemsByType`, `system.query` | `get_system`, `get_system_as`, `get_draw_system_as`, `get_systems_by_type` (groups by query), `system_descriptor`, `system_query` (raw), `system_entities` (execute), `system_has` (bound membership). |
| `stepWorld`, `stepWorldDraw` | `World::step`, `step_draw`. `set_schedule` edits per-world frame settings. |
| `stepWorldTiming`, `clearWorldTiming`, `SystemTiming`, `WorldTiming` | `step_timing`, `clear_timing`, `system_timing`, `timing`, `SystemTiming`, `WorldTiming`. Timings are in milliseconds. |

### Snapshots, replication and workers

| TypeScript | Rust equivalent |
| --- | --- |
| `SerialMode`, `serializeWorld`, `SerializedWorld` | `SerialMode::{Json, Binary, Base64}`, `World::serialize_world`, `SerializedWorld` enum. Also `serialize_json`, `serialize_binary`, `serialize_base64`. |
| `SerializedEntity`, `SerializedQuery`, `SharedPath` | Entries in `SerializedWorld::Json(Value)`, including ordered maps, sparse membership and shared path arrays. `Value::stringify` performs the separate lossy JSON text conversion. |
| `serializeWorldView` | `World::serialize_world_view(&mut scratch)`. The caller chooses the initial capacity of its `Vec<u8>`. |
| `deserializeWorld` | `Registry::deserialize_world` creates a world. `World::deserialize_world` loads in place. Both accept all three modes. |
| `createDeltaSerializer`, `serialize`, `serializeView`, `reset`, `applyDelta` | `DeltaSerializer::new`, `serialize`, `serialize_view`, `reset`, `World::apply_delta`. Load the first packet as a snapshot. See [wire format and recovery](rust/WIRE.md). |
| `workerWorld`, `WorkerWorldOptions`, `WorldWorker`, `WorldPort` | `WorldWorker::spawn(page, build_simulation)` with selection and capacity on each world. `world`, `port`, `post`, `step`, `flush`, `step_draw`, `close`. [Worker contract](rust/WORKER.md). |

## Preserved reference behavior

The [architecture](ARCHITECTURE.md) describes ordinary ordering. Keep these
edge cases when upgrading either runtime.

- Removal can leave stored data and pending query membership. Disabling
  clears the bit and leaves the query alone. Rejoining before commit can
  cancel an exit without another init. A cleanup that materializes a query
  alone does not start another removal pass. See [lifecycle](parity/fixtures/lifecycle.json),
  [cleanup](parity/fixtures/cleanup-materializes-query.json) and
  [stale restore](parity/fixtures/stale-restore.json).
- A [draw system's bound query](parity/fixtures/draw-lookup.json) previews
  pending exits even when dispatched manually between steps. For unbound
  [draw membership](parity/fixtures/draw-membership.json), use
  `QueryInstance::try_has` to propagate a missing-store error on a live id.
  The convenience boolean `has` treats an unavailable store as absent.
- The first definition of a query key fixes requirement order across worlds
  in that registry. An empty query can be executed, yet restoring the empty
  key into a fresh world can fail. See [query order](parity/fixtures/query-order-worlds.json)
  and [empty restore](parity/fixtures/empty-restore.json).
- JSON load can fail validating an empty row for a required field even if
  a serialized value is present. Earlier writes can remain dirty. Exactly
  31 or 62 selected components can lose the trailing empty mask generation
  on JSON load. A late component then reuses an existing bit. A component
  registered while a world is temporarily smaller can keep shorter typed
  columns. See [failed loads](parity/fixtures/json-failed-reload.json),
  [collisions](parity/fixtures/mask-collision.json) and
  [late registration](parity/fixtures/late-registration.json).
- `type` is the read-only accessor name even when explicitly declared.
  `__proto__` as a component name can disappear from assignment-built
  dictionaries. Underscores and nullable order affect validation. See
  [names](parity/fixtures/reserved-name.json), [fields](parity/fixtures/reserved-type.json),
  [literal keys](parity/fixtures/hidden-keys.json) and [nullability](parity/fixtures/nullable-order.json).
- Fixed-array reads can mark a cell for the next delta. Dynamic arrays can
  grow outside the world's addressable population. Graph aliasing and
  reuse of empty object shapes affect bytes. See [fixed reads](parity/fixtures/fixed-read-dirty.json),
  [accessor errors](parity/fixtures/accessor-errors.json) and
  [shape regression](parity/fixtures/delta-borrowed-shapes.json).
- Validation fills missing properties on the [original input](parity/fixtures/override-effects.json),
  even when another field fails. Copying typed array overrides can protect
  the outer object while retaining shared nested mutations. Explicit
  [property writes](parity/fixtures/override-order.json) and implicit
  defaults can touch different columns before a throwing array assignment.
- [Frozen and sealed bags](rust/SCHEMA.md#frozen-and-sealed-inputs) deny
  additions. Sealing permits a default to overwrite an existing undefined
  property. Freezing also blocks that write. The validated private copy
  keeps aliases to children in either case.
- [Full packets](parity/fixtures/dynamic-page-order.json) visit dynamic slots
  by entity id below the cursor, including residuals. Later resyncs must send
  explicit clears. The [non-index property at 4,294,967,295](parity/fixtures/dynamic-array-property.json)
  survives a store reset and stays outside snapshot enumeration.
- Frames are JS numbers. Increments at 2⁵³, fractional schedules and wrapping
  to unsigned 32 bits at the binary boundary are observable.
  See [frame boundaries](parity/fixtures/frame-boundaries.json).
- An inherited batch on a [class without a run method](parity/fixtures/hooks-only.json)
  does no work. In Rust override `run_all` to return `Ok(())` in this case.
  The default Rust batch implements the per-entity loop, which can commit
  pending removals.

## Yage integration

At [Yage b932ce7](https://github.com/YageStudios/yage/tree/b932ce74d3e2094145a0fe94d078b9de422926c8)
the [development and peer dependencies](https://github.com/YageStudios/yage/blob/b932ce74d3e2094145a0fe94d078b9de422926c8/package.json)
and [lockfile](https://github.com/YageStudios/yage/blob/b932ce74d3e2094145a0fe94d078b9de422926c8/package-lock.json)
pin 0.2.4. That [release](https://github.com/YageStudios/minECS/tree/73e7fa2523693f914f5e74a66b3936fcde9babaa)
writes version 5. The reference checkout adds worker worlds, noncommitting
query previews, locale-independent ordering, JSON residual rows, unset
entries, query order, shared paths, graph alias tracking, sequenced deltas
and list patches. **Upgrade readers before sending v6.** Old host data can
be loaded and republished to upgraded peers. The
[migration test](parity/legacy.mjs) runs the tagged source, checks the old
reader's rejection of v6 and exercises [saved 0.2.4 data](parity/fixtures/yage-0.2.4.json).
No version 5 writer is provided by the current TypeScript or Rust runtime.

- [GameModel](https://github.com/YageStudios/yage/blob/b932ce74d3e2094145a0fe94d078b9de422926c8/engine/game/GameModel.ts)
  inspects the dense ids, free list, cursor, size and component map.
  It flattens query groups, sorts by depth and executes queries before
  membership checks. The [dispatch trace](parity/fixtures/yage-dispatch.json)
  and [native tests](rust/crates/minecs/tests/yage.rs) cover this usage,
  manual calls and renderer state.
- [Owned cleanup](https://github.com/YageStudios/yage/blob/b932ce74d3e2094145a0fe94d078b9de422926c8/engine/systems/core/Owned.ts)
  reads the departing owner's list and clears links on surviving children.
  See [ownership trace](parity/fixtures/yage-owned.json).
- [Column checks](https://github.com/YageStudios/yage/blob/b932ce74d3e2094145a0fe94d078b9de422926c8/engine/world/columns.ts)
  reject nullable typed scalars. Validation accepting null does not make
  a numeric column retain it. [Fast defaults](https://github.com/YageStudios/yage/blob/b932ce74d3e2094145a0fe94d078b9de422926c8/engine/entity/hotDefaults.ts)
  also depend on metadata, defaults and typed normalization.
- [StateHash](https://github.com/YageStudios/yage/blob/b932ce74d3e2094145a0fe94d078b9de422926c8/engine/game/StateHash.ts)
  clears `queryMap` and `dirtyQueries` before hashing UTF-8 JSON. An emitted
  `queryOrder` remains observable. The [hash trace](parity/fixtures/yage-state-hash.json)
  computes the two 32-bit lanes independently in TypeScript and Rust.
  Engine state outside minECS, including physics state, remains the game's
  responsibility. These tests exercise the integration contracts in isolation.

## Boundaries

- A registry replaces module globals. Its descriptor list is available in
  sorted order before the first world. Use unique canonical component and
  system names. Native lookup cannot distinguish two late JavaScript class
  objects with the same name. Schedules are per world. Propagate an edit
  to each affected instance if a game changes a shared static class field.
- TypeScript uses reflected properties, dynamic constructors, AJV and
  generated functions with a fallback under restrictive browser policies.
  Native code uses explicit metadata and compiled access paths. User-defined
  prototypes, getters, symbols, arbitrary JS expressions and identity of
  JS error objects require language-level handling. The port checks error
  messages and partial state. It does not run AJV or return JS stack traces.
  Native entity ids are `u32`. A compiler must check missing or non-id inputs
  before lowering them. Typed indexing assumes matching handles and registered
  storage. Use fallible access at dynamic boundaries.
- String **values** support unpaired UTF-16 units. Names and object keys
  require valid Rust strings. JavaScript does not guarantee a single NaN
  payload across engines. Exact floating bytes are checked against the
  pinned reference environment. Binary graph nesting is bounded at 128.
  Supply application-specific input and allocation limits before decoding
  untrusted data. Use an existing world to enforce a capacity limit.
- A native worker publishes a coherent replica at a draw or flush boundary.
  Browser-only atomics, shared buffer visibility between publications,
  browser port multiplexing and cross-origin checks remain host concerns.
  Native workers are excluded on bare WebAssembly. Supply a clock for
  profiling there. The workspace includes no console bindings, transpiler
  or complete Yage application.
