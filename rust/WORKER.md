# Native worker worlds

`WorldWorker` runs one simulation on a dedicated native thread. The calling thread owns a read-only replica for rendering. Each worker has a separate command queue and a cloneable `WorldPort`. A step is asynchronous. Use `flush` before a draw that must include all previously submitted work.

```rust
use minecs::{Field, FieldType, Registry, Schema, Value, World, WorldWorker};

fn build() -> minecs::Result<World> {
    let mut registry = Registry::new();
    registry.register(Schema::new("Position")
        .field(Field::new("x", FieldType::Number)))?;
    registry.world()
}


fn example() -> minecs::Result<()> {
    let mut worker = WorldWorker::spawn(build()?, build)?;
    let input = worker.port();
    input.post(|world| {
        let actor = world.add_entity()?;
        let position = world.component_id("Position")?;
        world.add_component(position, actor, &Value::object([("x", 7.into())]), true)
    })?;
    input.step()?;
    worker.flush()?;
    assert_eq!(worker.world().frame(), 1.0);
    assert_eq!(worker.world().number(0, 0, 0), 7.0);
    worker.step_draw()?;
    worker.close()
}
```

## Ownership and order

- Create the page world locally and construct the simulation through the second argument to `spawn`. Use the same capacity, selected component names, declared property order, primitive column kinds and lengths, and ordered draw query keys. The simulation supplies initial state. A layout error aborts startup.
- Register draw queries on both sides so manual and automatic queries occupy the same positions as in a single world. A simulation retains the bindings to generate draw events and exposes only its simulation systems. The page exposes only draw systems, including manual draws. Negative-depth instances do not run automatically.
- Commands execute sequentially in channel order. They may load a snapshot, apply a delta or run an arbitrary fallible mutation. Send owned data or bytes and build dynamic `Value` objects inside the closure. World internals and rendering resources can stay local to their respective threads.
- `worker.world()` returns `&World`. Only the simulation owns the recycling queue. Mutating or serializing the world requires a mutable borrow on the simulation side. The page can inspect fields with `read_raw` and query without committing pending removals using `peek`.
- `step_draw` consumes available publications before rendering. It reconciles departures in the previous draw order, then joins in current query order, including leave and rejoin between draws. A load during a draw leaves the current draw's data intact.
- `flush` processes all replies up to its queue barrier, returning the first error. Mutations preceding an error still reach the page. A failing value projection preserves the last good value of that cell and publishes other changes. Recovery can invoke the projection again, so use deterministic projection functions.
- `close` flushes and joins. Dropping the worker requests shutdown and releases the reply receiver. Cloned ports report a disconnected simulation after shutdown.

## Transport and adaptations

The TypeScript worker uses SharedArrayBuffer, atomics, browser ports and a growable shared heap. This native adapter uses ordered channels, v6 snapshots and subsequent deltas. The reply channel holds up to two frames, so consume results regularly through draws or flushes. Commands from a single producer have a defined order. Games that need replayable input order should establish that order before posting from multiple producers.

A renderer sees coherent published state at draw or flush boundaries. Between boundaries the TypeScript page can see a new scalar or sparse membership bit while retaining an older dense list. Rust updates them together. One worker owns one world. Use separate workers for distinct worlds and clone each worker's port to address it from another thread. Browser header checks and MessagePort multiplexing have no native counterpart. The native thread adapter is excluded for WebAssembly. The core world and wire formats remain available there.

Shared dynamic objects carry private links between their previous and current graph positions. The page applies new contents to retained handles and reconnects back references, including cycles. These links stay outside network payloads. For an in-place simulation edit, call `World::read` in the same command to mark the field. Treat values read on the page as read-only. Editing a local graph through an object handle cannot update the simulation. End object borrow guards before receiving the next publication.

## Verification

From the repository root run the TypeScript worker reference suites and the native threaded equivalents.

```sh
npm run test:ts -- test/parity/worker.test.ts test/parity/values.test.ts
cd rust
cargo test -p minecs --test worker
cargo test -p minecs --doc worker
```

[Worker sessions](crates/minecs/tests/worker/sessions.rs) exercise 25 seeds over 40 steps, multiple mask generations, query order, lifecycle hooks, snapshot modes, list deltas and invalid loads. [Dynamic value sessions](crates/minecs/tests/worker/value_sessions.rs) cover 25 seeds over 50 mutation frames and 40 delta frames, comparing raw number bits, holes, object key order and shared references. [Value regressions](crates/minecs/tests/worker/values.rs) cover in-place updates, detached holders, projections, cycles, large values, shape overflow and loads during rendering. [Transport tests](crates/minecs/tests/worker.rs) check thread ownership, cloned ports, isolation, capacity, incompatible layouts, errors and shutdown.
