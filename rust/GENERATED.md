# Generating native minECS bindings

[`minecs-codegen`](crates/minecs-codegen/src/lib.rs) accepts the same
`Schema` descriptors as the runtime. Its `emit` function returns a Rust module
with typed component addresses, complete row constructors and field accessors.
Only `minecs` is needed by the generated game. No Rust macro, Node process or
JavaScript runtime runs during gameplay.

Run these commands from the repository root.

```sh
cargo run --locked --manifest-path rust/Cargo.toml -p minecs --example handwritten
cargo run --locked --manifest-path rust/Cargo.toml -p minecs --example generated
cargo test --locked --manifest-path rust/Cargo.toml -p minecs-codegen
node parity/run.mjs --fixture parity/fixtures/movement.json
node parity/run.mjs --fixture parity/fixtures/numeric-add.json
npm run test:parity:lockstep
node rust/wasm.mjs
```

The [handwritten example](crates/minecs/examples/handwritten.rs) binds a
`u16` health field, mutates a query and applies a delta to a second world.
The [generated example](crates/minecs/examples/generated.rs) and
[trace adapter](crates/minecs-interop/src/generated.rs) use the same
[emitted bindings](crates/minecs/examples/generated/movement.rs) and
[movement system body](crates/minecs/examples/generated/game.rs). The
[movement trace](../parity/fixtures/movement.json) runs against the
[decorated TypeScript classes](../parity/typescript/movement.ts).
It checks self-aliasing, two distinct entities, a timed step, a reversed
query and continuing from a snapshot in another world.

## Regenerate checked-in modules

The [fixture definitions](crates/minecs-codegen/fixtures/mod.rs) use native
schema metadata, including the [shared movement descriptors](crates/minecs/examples/generated/schema.rs).
After editing those definitions, run the following commands.

```sh
cargo run --locked --manifest-path rust/Cargo.toml -p minecs-codegen --example regenerate
cargo test --locked --manifest-path rust/Cargo.toml -p minecs-codegen
```

Regeneration writes the movement and benchmark modules, the numeric replay
bindings and a test module containing unusual names, mixed schemas and tags.
It leaves TypeScript and recorded reference outputs untouched. The
[integration tests](crates/minecs-codegen/tests/generation.rs) compile all
four modules and compare their exact source bytes with freshly emitted code.

## Use the emitter in a game

The TypeScript declaration below corresponds to a native descriptor containing
two `Number` fields.

```ts
@Component()
class Position extends Schema {
  @type("number") @defaultValue(0) x: number;
  @type("number") @defaultValue(0) y: number;
}
```

Register the descriptors once at runtime. To generate source in a Cargo
`build.rs` script, include `minecs` and `minecs-codegen` as build dependencies
and `minecs` as an ordinary dependency. A project can share its descriptor
function between the build script and the runtime, as the movement example does.

```rust
use minecs::{Field, FieldType, Registry, Schema};
use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut registry = Registry::new();
    for name in ["Velocity", "Position"] {
        registry.register(Schema::new(name)
            .field(Field::new("x", FieldType::Number).default_value(0))
            .field(Field::new("y", FieldType::Number).default_value(0)))?;
    }
    let source = minecs_codegen::emit(registry.component_list())?;
    let out = PathBuf::from(env::var("OUT_DIR")?);
    fs::write(out.join("components.rs"), source)?;
    Ok(())
}
```

Include the resulting file in its own module. The runtime registry may
contain other components, in any registration order.

```rust
pub mod components {
    include!(concat!(env!("OUT_DIR"), "/components.rs"));
}

fn spawn(world: &mut minecs::World) -> minecs::Result<u32> {
    let p = components::Position::bind(world)?;
    let v = components::Velocity::bind(world)?;
    let player = world.add_entity()?;
    p.add(world, player, components::PositionRow { x: 0., y: 0. })?;
    v.add(world, player, components::VelocityRow { x: 30., y: 30. })?;
    let x = p.get_x(world, player) + v.get_x(world, player);
    p.set_x(world, player, x);
    assert_eq!(world.get(p.handle_x(), player), 30.);
    Ok(player)
}
```

- `emit(&[Schema])` sorts components by UTF-16 name, matching the registry.
  It rejects duplicates and plain top-level schemas. Nested plain schemas
  are supported inside a component.
- Component names become ASCII PascalCase and fields become snake_case.
  Keywords and leading digits receive a prefix. Colliding names get numeric
  suffixes, including collisions with a generated row type. Lookups retain
  the original escaped strings. Regenerate and recompile consumers after
  changing the declarations.
- `bind` resolves the component ID and verifies names, physical column order,
  scalar types and fixed widths. Validation rules and default values remain
  the responsibility of the registered runtime schema. Keep each binding with
  the registry that created it. A bit position or wire property number is local
  to a world and can change on load.
- The binding is `Copy` and holds no world borrow. Bind outside inner loops.
  An excluded component can be bound before its first addition. The direct
  scalar methods require allocated columns and a valid entity slot.
- Emit [original decorator order](SCHEMA.md) and spelling, including leading
  underscores. A declared `type` property uses the reserved-key validation
  rules. The accessor still exposes the read-only component name.

## Constructors and validation

The row struct uses `f64` for every typed numeric scalar, `bool` for a
boolean and `minecs::Value` for dynamic data, fixed arrays and the reserved
`type` key. `Int64`, `Uint64`, enums and entity references are dynamic in
the reference runtime. Even an optional field must be present in a complete
row. Use `add_value` when the source omits properties.

| Input | Generated path |
| --- | --- |
| Complete numeric row | `add` passes a stack array to `World::add_numbers` in physical column order. Numeric required, nullable and defaulted fields accept complete numeric inputs. |
| Complete numeric property bag | `add_value` uses the same constructor for a live entity with a registered, absent component when reset is enabled. It checks the exact key set and numeric values, independent of input order. |
| Invalid entity, unregistered store or duplicate addition | `add_value` delegates to `add_component` before inspecting the bag. This preserves the exception, late registration or no-op even when the input is already mutably borrowed. |
| Missing, extra, null, undefined or incompatible value | Pass the original bag to `World::add_component`. This preserves validation errors and any defaults written into the caller's object. |
| Frozen, sealed or non-extensible inputs | Apply [the bag restriction](SCHEMA.md#frozen-and-sealed-inputs) before calling `add_value`. Complete numeric inputs need no writes to the bag. Partial inputs follow ordinary property and default rules. |
| Mixed fields, reserved keys, an unbound requirement or a tag | Use the general path for validation and assignment. |
| `reset = false` | `add_value` preserves the flag, including untouched columns in a reused slot. |

Direct constructors avoid a temporary property bag. A dynamic bag already
exists at the call site and must be inspected before selecting a path.
All input borrows end before lifecycle callbacks run. The
[numeric trace](../parity/fixtures/numeric-add.json) compares generated and
ordinary paths, including callback mutations, precision boundaries, component
removal, recycling and cross-language packets. The [lockstep replay](../parity/generators/lockstep.mjs)
compares the caller's input after each attempted insertion and sends a
delta from each path after every action, including each simulation step.

## Systems

```ts
@System(Position, Velocity)
class MovementSystem extends SystemImpl {
  run = (world: World, eid: number) => {
    const p = world(Position, eid);
    const v = world(Velocity, eid);
    p.x += v.x;
    p.y += v.y;
  };
}
```

The generator handles constructors and properties. The example supplies
the source system body explicitly. The full TypeScript compiler remains
separate. Its output can use the same lowering.

```rust
let x = p.get_x(world, entity) + v.get_x(world, entity);
p.set_x(world, entity, x);
let y = p.get_y(world, entity) + v.get_y(world, entity);
p.set_y(world, entity, y);
```

Use one factory per system, preserving registration and requirement order.
Set schedule fields on the descriptor. Emit `init`, `cleanup` and `destroy`
for source hooks. Call explicit teardown before dropping the world if the
game does so. The receiver can be reentered by a component change. For
instance state, use short updates to a `Cell` or a narrowly scoped borrow
that ends before user code. Register immutable renderers with
`SystemDescriptor::draw`. Access declarations include compound reads and
possible structural changes. They are descriptive. Scheduling stays sequential.

A custom `run_all` receives the bound query index. Iterate live state with
`world.for_each(index, |world, eid| { ... })`. For a standalone query use
`query.for_each(&mut world, ...)` or `query.execute(&mut world)?` for a
borrowed slice. A materialized copy freezes iteration, which changes results
if callbacks add members or commit removals. Use `query.peek(&world)?` for
a read-only preview. When a source class has hooks but no `run` method,
its inherited batch skips query resolution. Emit an explicit `run_all`
returning `Ok(())` for this case. The [manual and runEmpty trace](../parity/fixtures/hooks-only.json)
shows an exit still pending after both batches and an explicit destroy.

Lower `q.has(world, eid)` to `q.try_has(world, eid)?` if a draw might
query a component excluded from the world. An unresolved draw query
short-circuits missing entities before resolving masks. For
`system.query(world)` and `system.query.has(world, eid)`, use
`world.system_entities(name)?` and `world.system_has(name, eid)?`.
These respect the renderer's read-only query even between frames.

## Values and aliasing

Lower a scalar accessor to a component handle and evaluated entity id.
Do not keep a mutable reference across another accessor or a callback.
For `a.x += b.x`, evaluate the receiver and field once, load the left value,
evaluate the right side with any effects, then write back.

```rust
let left = p.get_x(world, a);
let right = p.get_x(world, b);
p.set_x(world, a, left + right);
```

This doubles the original value when both ids are equal. The trace starts
at zero, moves by 30, doubles the player's x, adds another entity's −1.5,
then moves again. The player's coordinates are (88.5, 60) after frame 2.
A slot handle continues to address that id after recycling. A captured
dynamic object handle keeps the original object when a slot is reassigned.
The [narrow assignment trace](../parity/fixtures/numeric-alias.json)
checks signed and unsigned wrapping, f32 rounding, overflow, safe integer
limits, missing fields and both transfer directions.

| Expression | Lowering |
| --- | --- |
| Number arithmetic | Keep intermediate values in `f64`. With narrow storage, load via `World::number` and use `set_number` once per assignment. Avoid saturating Rust casts, fused multiply-add and early rounding. |
| Signed and unsigned bitwise operations | Use `to_int32` and `to_uint32`, mask shift counts with 31, and use an unsigned left operand for `>>>`. Convert the result back to a JS number. |
| Boolean getter | Use a `bool` handle. Raw storage is a byte. |
| Fixed array | `read_element` marks the accessor read. Map `None` to undefined. `set_element` writes through. `element` is a raw inspection. Use `read` when the view can escape. |
| Dynamic field | `read` and `write` track the row. A cloned `Value` can share a graph. Release explicit object guards before callbacks or a second conflicting access. |
| Access by string | `Accessor::read_named` and `write_named` include the implicit read-only component name `type`. |
| Optional or sparse data | Distinguish a missing key, `Value::Undefined`, `Value::Null` and `Value::Hole`. Preserve unpaired UTF-16 code units in string values with `Value::from_utf16`. |

The compiler still owns JavaScript expression evaluation, user class behavior
and the lowering of custom getters and projections. The runtime provides the
state, storage conversions and side effects needed at the ECS boundary.
