# Native minECS architecture

The [Rust workspace](rust/Cargo.toml) has three crates. Games depend on
[`minecs`](rust/crates/minecs/src/lib.rs). The [minecs-codegen](rust/crates/minecs-codegen/) library emits Rust
bindings from the same schema descriptors. The `minecs-interop` command reads
[operation traces](parity/README.md) on stdin for differential testing. A game
does not link the command, Node, a browser, or a game engine. The runtime uses
stable Rust and forbids unsafe code.

## Ownership

| Owner | State | Lifetime |
| --- | --- | --- |
| [Registry](rust/crates/minecs/src/registry.rs) | Component descriptors, system factories, first definition of each query key | One game configuration |
| [World](rust/crates/minecs/src/world.rs) | Component stores, masks, entities, pending exits, system instances, timing and change tracking | One simulation, including in-place restores |
| [WorldComponent](rust/crates/minecs/src/component.rs) | A bit location, columns and indices of interested queries | One selected component in one world |
| [Query](rust/crates/minecs/src/query.rs) | A dense list, sparse index, pending removals, required masks and bound systems | One materialized key in a world |
| [DeltaSerializer](rust/crates/minecs/src/wire/mod.rs) | Previous masks, fields, graph references, list state, packet sequence and reusable bytes | One outgoing stream |

A registry replaces the TypeScript module globals. It orders names by UTF-16
code units. The first world built with known schemas freezes their ordinals.
World selection can exclude a store without changing those ordinals. Registering
a known but excluded type later gives it the next **local** bit. Loading a
snapshot can reorder bit locations and serialization columns. Cached component
and field handles continue to name the same schema slots.

Every world has its own simulation state. Query definitions alone share the
registry's first argument order. System factories construct an instance per
world. A game that captures shared mutable state in a factory is responsible for
the resulting cross-world effects.

## Entity and component storage

A world has a creation capacity and a current size. A smaller load changes the
size and recycling threshold. A larger load must fit the original capacity.
Each live id is present once in a [sparse set](rust/crates/minecs/src/sparse.rs).
A sparse lookup succeeds only if the dense entry still equals the id. Removal
swaps in the last dense entry. The allocator prefers new ids until the free
list is longer than `round(size / 100)` or the cursor reaches the size. It
then pops the most recently removed id.

Each generation uses 31 bits of a `u32` per entity. A table maps active bits
back to components for removal. Tags only need membership. Each physical
property of a data component occupies a [column](rust/crates/minecs/src/storage/column.rs).
Numeric columns use contiguous native vectors. A fixed row starts at
`eid * width`. Dynamic columns hold [values](rust/crates/minecs/src/value.rs)
including undefined, null, strings, arrays and objects. An untouched group
of 16 slots takes one index entry. The first concrete value allocates a
[page in a contiguous vector](rust/DYNAMIC.md). An accessor addresses
a slot, so a retained accessor can observe a replacement entity at the same id.

Numeric access and iteration over a clean, resolved system query require no
per-entity heap objects. A fixed-array accessor materializes a shared view on
demand. Object-valued cells use identity-preserving handles. Only these dynamic
graphs and shared views need runtime borrowing. Release an explicit
`Object::read` or `Object::write` guard before taking a conflicting borrow or
calling user code. The [graph implementation](rust/crates/minecs/src/value/graph.rs)
checks for cycles and collects unreachable cyclic groups. Object keys up
to 22 UTF-8 bytes on 64-bit systems are inline. Longer names use a boxed
string. The physical representation never determines key ordering. String properties,
ordered maps, sets and typed views preserve the order seen by serialization.

See [component storage](rust/SCHEMA.md) for the full field table, validation,
default copying, fixed-array writes and reserved property names.

## Query transitions

A reusable definition stores the first sequence of components and the key
obtained by sorting their names and joining with `|`. The first executing
simulation query materializes membership in increasing slot order. Further
joins append in event order. Queries attached to systems are prepared during
world construction. Lookup and rendering can inspect unresolved queries
without creating them.

1. Addition validates overrides, writes the row, then sets the mask. A
   matching query cancels any pending exit. Only an actual insertion calls
   `init`. Reentrant hooks can change the masks before the next check.
2. Removal clears membership and schedules exits. Cleanup sees the old
   property values. The dense entry stays visible to simulation `has` until
   the next commit. Disabling only clears the mask, preserving query entries.
3. An executing simulation query commits the pending exits of **all**
   queries. Each consumes its exit list in reverse and swap-removes members.
   A peek calculates that order on a copy. Draws leave pending state intact.
   This also applies to a renderer's bound query when accessed directly
   between steps with `system_entities` or `system_has`.
4. Entity removal visits queries of active bits and accounts separately for
   stale membership after disabling or restoring. Cleanup groups run in reverse
   query creation order. The world checks for joins during cleanup and handles
   recursive removal before it frees an id. Its scratch list is taken out of
   the world while callbacks run so nested calls cannot overwrite it.

Use `QueryInstance::execute` to borrow a clean list for reading. Use
`QueryInstance::for_each` for callbacks that mutate the world. Its index loop
observes live appends, swap removals and nested commits in the same order as
the TypeScript loop. Cloning the list before an ordinary simulation step
would change which entities run.

## Systems and timing

A [system descriptor](rust/crates/minecs/src/system.rs) specifies the factory,
ordered requirements, name, category, depth, draw flag, frame scheduling,
empty-query policy and optional read/write declarations. Selection validates
explicit requests and skips implicitly selected systems whose requirements
are unavailable. Binding groups manual systems, simulation systems and then
draw systems. Within each group the stable order is depth, UTF-16 query key,
then registration order. Negative depths select manual execution.

`World::step` increments the JavaScript-number frame before scheduling.
`step_draw` uses the current frame. Each phase takes its frame value once.
Intervals clamp to 1–60 and offsets to zero through interval minus one.
Fractional settings retain their fractions. Apart from the every-frame case,
a system is due when `frame > offset` and `(frame - 1 - offset) % interval == 0`.
An empty query suppresses the scheduled call unless `run_empty` is set.

A system instance is held by `Rc` so a callback can borrow the world mutably
and reenter its own instance. The default `run_all` applies the concrete
system's `run` to each entity. Systems execute sequentially. `Access` records
information for code generation and analysis and never reorders a step.
`DrawSystem` exposes `&World`. For custom draw batches, register a `System`
with `draw = true` and keep the batch read-only.

`step_timing` starts a fresh [profile](rust/crates/minecs/src/timing.rs).
Elapsed values are milliseconds. The aggregate includes systems that actually
ran. Manual calls through `run_system` participate until `clear_timing`.
Use `system_timing` for an individual instance including inactive ones.
`delete_world` consumes the world. Invoke a game's explicit `destroy` hooks
beforehand if needed.

## Persistence, workers and platforms

[The packet format](rust/WIRE.md) describes the big-endian header, varints,
column numbers, mask rows, lists, tagged graphs and older decoders. A full
snapshot detached from the simulation can be reused. A borrowed view cannot
outlive the buffer it names. Each subscriber gets its own ordered change
batches. Loading into an existing world preserves system instances, restores
wire order, reconnects query indices and rebuilds local-only bindings.

The optional [native worker](rust/WORKER.md) runs an entire world on another
thread. Input and publication order pass through channels. Systems in a
world remain sequential. The worker module is excluded on WebAssembly.
Bare WebAssembly supports the simulation and codecs without host imports.
Install a millisecond clock with `World::set_clock` before profiling there.
A platform can supply its own game loop, storage, networking and rendering
around the core. Console SDK bindings are outside this workspace.

See [generated code](rust/GENERATED.md) for a concrete compiler target and
[compatibility](COMPATIBILITY.md) for the API mapping and known boundaries.
