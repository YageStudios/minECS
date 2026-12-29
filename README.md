# minECS: Typed State Entity Component System

Welcome to minECS, a fully serializable entity component system designed for type safety and efficient state management. Originally forked from bitECS, minECS utilizes schema classes to enhance the structure and reliability of your game's data.

## Native Rust

The [Rust workspace](rust/) runs the same ECS without a JavaScript host.
Try the movement system with stable Rust from this checkout.

```sh
cargo run --locked --manifest-path rust/Cargo.toml -p minecs --example generated
```

For a game, see the [handwritten and generated examples](rust/GENERATED.md),
[storage rules](rust/SCHEMA.md) and [architecture](ARCHITECTURE.md). The
[API mapping](COMPATIBILITY.md) covers wire versions and platform differences.
For development, run `npm ci` and `npm run test:parity`. See the
[port checklist](PORTING.md) for verification commands and the
[measurements](BENCHMARKS.md) for benchmark results.

## Defining Components

In minECS, components are easily defined using the `Schema` class and the `@Component` decorator. These components automatically register when you import them into your project. Here are examples of how to define components for position and velocity:

```ts
@Component()
class Position extends Schema {
  @type("number")
  @defaultValue(0)
  x: number;

  @type("number")
  @defaultValue(0)
  y: number;
}

@Component()
class Velocity extends Schema {
  @type("number")
  @defaultValue(0)
  x: number;

  @type("number")
  @defaultValue(0)
  y: number;
}
```

## Systems

Systems in minECS can operate manually or within the engine. Use the `@System` decorator to specify which components a system requires. Systems are dynamically recreated for each world instance to facilitate specific interactions:

```ts
@System(Position, Velocity)
class MovementSystem extends SystemImpl {
  run = (world: World, entity: number) => {
    const position = world(Position, entity);
    const velocity = world(Velocity, entity);

    position.x += velocity.x;
    position.y += velocity.y;
  };
}
```

### Draw Systems
Draw systems are specialized for rendering or read-only operations. They are executed via `stepWorldDraw(world)`.

```ts
@System(Position)
class RenderSystem extends DrawSystemImpl {
  run = (world: ReadOnlyWorld, entity: number) => {
    const pos = world(Position, entity);
    // Render logic here
  };
}
```

Queries read by a draw system never change the world, so peers can draw at different rates.

### Running a world in a worker
With the `worker` option the other systems run in a Web Worker, while draw systems stay on the page. Both sides
read the same memory, so numbers are never copied. Strings, objects and arrays without a fixed length are written
to that memory when they change, and the page reads them when a draw system asks for them.

```ts
// page
const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
const world = createWorld(1_000_000, { worker });

stepWorld(world); // runs the step in the worker and returns at once
stepWorldDraw(world); // runs the draw systems here
```

```ts
// worker.ts, which imports the same components and systems
const world = await workerWorld();
addComponent(world, Position, addEntity(world));
```

*   The page can only read the world. Add, change, load and serialize entities in the worker. Your own messages
    to the worker arrive in order with the steps, so send a tick's commands before its `stepWorld`.
*   The page needs `SharedArrayBuffer`, which browsers only have on pages served with
    `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp`.
*   Change strings, objects and arrays through `world(Component, eid)`. As with deltas, writes to `.store` and edits
    to an object kept from an earlier step are not noticed.
*   A frame drawn during a step can show some entities one step ahead of others. The simulation is not affected.

`npm run example:stress` starts a map of water seen from above on http://localhost:5847, where each of its millions of
cells is an entity. It can also simulate millions of units. http://localhost:5847/two.html has two players on the same
map, connected over WebRTC. They only exchange commands, and the whole world once when a player joins.

## Managing Worlds

Worlds manage the state of your entities and components.

```ts
const world = createWorld();
const entity = addEntity(world);

addComponent(world, Position, entity);
addComponent(world, Velocity, entity, {
  x: 30,
  y: 30,
});

console.log({ ...world(Position, entity) }); // { x: 0, y: 0, type: "Position" }

stepWorld(world);
console.log({ ...world(Position, entity) }); //  { x: 30, y: 30, type: "Position" }

```

`snapshot` returns plain-object copies of component values, several times faster than spreading; use it in hot paths such as per-frame snapshots:

```ts
snapshot(world, Position, entity); // { x: 30, y: 30, type: "Position" }, same as the spread above
snapshot(world, entity); // { Position: { x: 30, y: 30, type: "Position" }, Velocity: { ... } }
snapshot(world); // { [entity]: { Position: { ... }, Velocity: { ... } }, ... }
```

## Queries

Queries provide a way to retrieve and check entities matching a set of components.

```ts
const movementQuery = defineQuery([Position, Velocity]);

// Get all matching entities
const entities = movementQuery(world);

// Check if a specific entity matches
const isMatch = movementQuery.has(world, entity);

// Read from UI, network or debug code without affecting the simulation
const visible = movementQuery.peek(world);
```

Calling `movementQuery(world)` can change the order in which entities are later iterated. In a lockstep
game, only call it from code that every peer runs on the same frame, and use `peek` everywhere else.

## Serialization

minECS supports multiple serialization formats: JSON, Binary, and base64. This feature allows you to save and restore game states easily:

```ts
const json = serializeWorld(SerialMode.JSON, world);
const buffer = serializeWorld(SerialMode.BINARY, world);
const base64 = serializeWorld(SerialMode.BASE64, world);

const newWorld = deserializeWorld(buffer);
```

A peer that joins from a binary or base64 snapshot continues exactly like the host. JSON text cannot hold
`NaN`, `Infinity`, `-0`, `Map` or `Set`.

An object held in several places is still one object after a snapshot or a delta. Objects that contain
themselves work in every format except JSON text. Do not store a component accessor or its fixed-length
array inside an object, other peers only get a copy.

### Delta Serialization
Delta serialization tracks changes to component properties, allowing you to transmit only what has changed since the last sync.

```ts
const delta = createDeltaSerializer(world);

// First call creates a full baseline
const fullBuffer = delta.serialize();

// Subsequent calls produce delta buffers
const patchBuffer = delta.serialize();

// Apply the delta to a target world
applyDelta(patchBuffer, remoteWorld);

// Zero-copy variant: a Uint8Array view over the serializer's scratch buffer.
// Valid only until the next serialize call, so send or copy it right away.
socket.send(delta.serializeView());
```

A world can have several delta serializers, and a world that receives deltas can have its own to relay them.

Apply every delta, in order. Entity and query lists are sent as changes to the previous delta, so `applyDelta`
throws when one was skipped, even one in which nothing changed. Load a full snapshot to recover: the next
delta after `serializeWorld` carries whole lists again.

Changes are tracked through component accessors. Deltas miss writes made directly to `component.store`, or
through an array or object that was read from an accessor before the previous delta.

`serializeWorldView(world)` is the matching zero-copy variant of `serializeWorld(SerialMode.BINARY, world)`.
`deserializeWorld` and `applyDelta` accept either an `ArrayBuffer` or a `Uint8Array`.

### World size and large worlds

`createWorld(size)` allocates every component store for `size` entities (default 1000), and a world
holds at most `size` entities. Binary payloads use 16-bit entity ids for worlds of up to 65,535
entities and switch to 32-bit ids above that, so worlds of millions of entities serialize normally.
The serializer's buffer grows as needed.

`deserializeWorld(payload)` without a target creates a world sized for the payload. A target world
must have been created at least as large as the payload's world; otherwise `deserializeWorld` throws
before changing it.

`npm run stress` builds, steps, serializes and deltas a 4,000,000-entity world and writes the timings
to `benchmark_stress.txt` (set `MINECS_STRESS_N` to run another size).

## Additional Features

### System Execution Control
The `depth` property determines the execution order. Systems with lower depth run first.
*   **Manual Execution**: Systems with a depth less than `0` do not run automatically in `stepWorld`. They must be triggered manually via `system.runAll(world)` or `system.run(world, entity)`.

```ts
@System(...)
class ManualSystem extends SystemImpl {
  static depth = -1;
}
```

### Frame Modulation
Systems can be throttled to run every N frames or at a specific offset. By using frameModOffset heavy systems can be chained and not overload the engine.

```ts
@System(...)
class OptimizedSystem extends SystemImpl {
  static frameMod = 10; // Runs every 10 frames
  static frameModOffset = 2; // Runs on frames 3, 13, 23...
}
```


### System Timing
You can monitor the performance of your systems using timing functions.

```ts
// Runs the world step and captures performance data
stepWorldTiming(world);

if (world.timing) {
  console.log(`Total time: ${world.timing.totalTime}ms`);
  world.timing.systems.forEach(s => {
    console.log(`${s.name}: ${s.totalTime}ms`);
  });
}

// Clears timing data and restores original run methods
clearWorldTiming(world);
```

### System Initialization

Systems can have an initialization function that runs once when a new entity that matches the system's criteria is added:

```ts
@System(...)
class SomeInitializationSystem extends SystemImpl {
  init = (world: World, eid: number) => {
    // Initialization code here
  };
}
```

### System Cleanup

Systems can define a cleanup function that executes when a component is removed or an entity is deleted. This helps in managing state cleanup reliably:

```ts
@System(...)
class SomeCleanupSystem extends SystemImpl {
  cleanup = (world: World, eid: number) => {
    // Called when Position is removed or entity is deleted
  };
}
```

### Advanced Component Types

Enhance your components with nested structures, nullable options, and various data types for more complex scenarios:

```ts
@Component()
class Complex extends Schema {
  @type(Position)
  position: Position;

  @type("string")
  @defaultValue("hello")
  message: string;

  @type(["number"])
  numbers: number[];

  @type("boolean")
  @defaultValue(true)
  flag: boolean;

  @type("object")
  obj: any;

  @type("string")
  @nullable()
  nullableString: string | null;
}

@Component()
class NestedComplex extends Schema {
  @type(Complex)
  complex: Complex;

  @type([Complex])
  complexes: Complex[];
}
```

### Entity and Component Management

The library provides comprehensive functions to manage entities and components dynamically:

```ts
const world = createWorld();
const entity = addEntity(world);
addComponent(world, SomeComponent, entity);
removeComponent(world, SomeComponent, entity);
removeEntity(world, entity); // Cleans up all components associated with the entity
```

These functions give you full control over the entities and components in the system, ensuring that you can dynamically adjust the game world as needed.
