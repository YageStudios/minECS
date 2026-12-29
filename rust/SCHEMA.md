# Components, columns and dynamic values

Use `minecs::Schema` to describe a class once, before creating a world. A descriptor contains logical field types, defaults, required and nullable flags, category, declaration order and physical column order. Every world owns its own columns. Handles are indices into a frozen registry, so reuse them only in worlds with the same registry layout.

## Declaring a component

```typescript
@Component()
class Position extends Schema {
  @type("number") @defaultValue(0) x: number;
  @type("number") @defaultValue(0) y: number;
}
```

```rust
use minecs::{Field, FieldType, Registry, Schema, Value};

fn example() -> minecs::Result<()> {
    let mut registry = Registry::new();
    registry.register(Schema::new("Position")
        .field(Field::new("x", FieldType::Number).default_value(0))
        .field(Field::new("y", FieldType::Number).default_value(0)))?;
    let mut world = registry.world()?;
    let position = world.component_id("Position")?;
    let x = world.schema(position).handle::<f64>(position, "x")?;
    let a = world.add_entity()?;
    world.add_component(position, a, &Value::object([("x", 3.into())]), true)?;

    // Both source expressions can point to the same slot.
    let b = a;
    let sum = world.get(x, a) + world.get(x, b);
    world.set(x, a, sum);
    assert_eq!(world.get(x, a), 6.0);
    Ok(())
}
```

A generated module can emit a marker struct and `ComponentHandle::<Position>::new(id)`. Resolve ids after registration and sorting. `Schema::handle::<T>` checks the scalar field name and storage type once. `FieldHandle::<T>::new(id, column)` also supports constant addresses for known layouts. These handles carry no world borrow. Load the left operand of a compound assignment first, evaluate the right operand, then store the result. The generated code can use that sequence for both equal and distinct entity ids.

For JS arithmetic on narrow fields, use `World::number` and `set_number` with `f64` intermediates. For fixed numeric arrays, `World::element` inspects raw storage without marking the column. `World::read_element` tracks an accessor read and returns `Result<Option<f64>>`, with `None` for an out-of-range index. `set_element` writes and marks the slot dirty. The direct numeric paths assume a valid entity slot and matching physical field. Use `read` and `write` for dynamic values, JS coercion or a live array view.

## Field mapping

| TypeScript | Rust field or builder | Column behavior |
| --- | --- | --- |
| `@Component()` | `Schema::new(name)`, optional `.category(n)` | A class with no fields is a tag. Component snapshots include its type name. |
| Nested class without `@Component` | `Schema::new(name).plain()` | No implicit component `type` property. |
| `@type("number")`, `"float64"` | `Number`, `Float64` | Contiguous `f64`. |
| `"float32"` | `Float32` | Rounds to `f32` on store. |
| `"int8"`, `"uint8"`, `"int16"`, `"uint16"`, `"int32"`, `"uint32"` | `Int8`, `Uint8`, `Int16`, `Uint16`, `Int32`, `Uint32` | Native integer widths. Truncate toward zero and wrap modulo the storage width. Non-finite inputs become zero. |
| `"boolean"` | `Boolean` | Raw `u8`. The accessor returns true for any nonzero stored byte. |
| `"int64"`, `"uint64"` | `Int64`, `Uint64` | Dynamic JS numbers. Fractions remain fractions. |
| `"Entity"`, `"EntityArray"`, `["Entity"]` | `Entity`, `EntityArray`, `Array(Box::new(Entity))` | Dynamic number or array. Listed by `Schema::entity_types`. |
| `"string"`, `"object"` | `String`, `Object` | Dynamic value. Strings can contain unpaired UTF-16 surrogates. |
| `[T]` | `Array(Box::new(t))` | Dynamic array, including for numeric element types. |
| `[T, n]` | `Fixed(Box::new(t), n)` | Native numeric types and booleans use fixed contiguous storage. Other types, including `int64`, behave like variable arrays. |
| Class, array of classes, `{set: T}` | `Nested(Box::new(schema))`, `Array(...)`, `Map(Box::new(t))` | Nested data occupies one dynamic column. Map schemas check enumerable object properties. |
| Numeric TypeScript enum | `Enum(Vec<(String, f64)>)` | Dynamic numeric member. `string_to_enum` also handles numeric reverse keys. |
| `@defaultValue`, `@required`, `@nullable` | `.default_value(v)`, `.required()`, `.nullable()` or `.nullable_before_type()` | Preserve decorator order as described below. `Any` describes an unconstrained property. `.or_type(t)` merges alternatives. |

Pass the original property name to `Field::new`. Use `add_field` to extend or override a cloned descriptor. `declared_fields()` supplies property order for validation and nested defaults. `fields` and `field_index()` supply physical addresses, with typed columns first and dynamic columns second. Canonical integer property names sort first within each group in ascending order. `json_schema()` exposes logical validation metadata. To resolve actual column widths use `FieldType::numeric()` and `Column::length()`.

## Leading underscores

`@type` and `@defaultValue` strip one leading underscore. `@required` and `@nullable` retain the original key. For example, `Field::new("_z", FieldType::String).required().nullable_before_type()` creates two properties. The optional `z` accepts strings and the required `_z` accepts only null. If `@nullable` is absent, the required literal key has no declaration, so validation fails even when the caller supplies `z`. A second declaration named `__z` can supply the missing type for `_z`.

`FieldType::Null` represents a literal property created solely by `@nullable`. Generated code should use the original field and decorator builders so the descriptor can determine both property positions. Required keys retain decorator insertion order independently of physical columns. The [hidden-key fixture](../parity/fixtures/hidden-keys.json) covers these cases, nested defaults and the JSON restore error when a component rejects an empty input.

## The component name and the `type` key

The TypeScript accessor exposes the component name as a read-only string. Use `world.accessor(cid, eid)?.read_named(&mut world, "type")` to read it, including on an empty tag. Snapshots append this key after the stored fields. Use `write_named` for assignments by name. Writing the component name returns an error.

An explicit `type` or `_type` declaration contributes ordinary validation rules, including required keys, defaults and enum membership. The component decorator merges a string alternative into that declaration. A dynamic `type` property has no backing column, even if the declaration is required. Plain nested classes have no implicit component name and treat `type` as ordinary data.

Numeric, boolean and fixed-width declarations can create a raw `type` column. The reference excludes it from override and default writes but applies the ordinary reset rules. A scalar with a default can therefore retain a raw value across removal and re-addition. `World::read` still returns the component name at that column index. `read_raw`, the direct numeric and array operations, JSON serialization and binary serialization use the backing data. For generated code, lower an accessor expression such as `row.type[i]` to string indexing on the component name, even when raw storage contains a fixed array. See the [reserved-key fixture](../parity/fixtures/reserved-type.json).

## Nullable decorator order

TypeScript applies property decorators from bottom to top. When generating a descriptor, apply any bottommost `@defaultValue` before the nullable builder. The [nullable fixture](../parity/fixtures/nullable-order.json) exercises both declarations.

| Source order | Field builder | Parity field option |
| --- | --- | --- |
| `@type(T) @nullable()` | `.nullable_before_type()` | `"nullable": true` |
| `@nullable() @type(T)` | `.nullable()` | `"nullable": "aboveType"` |

The array, nested schema and map decorators overwrite an earlier type declaration. These fields reject null in the first order. In the second order they accept null during validation. Writing null into a fixed numeric array then fails at the storage assignment. Scalar decorators, including plain `"object"` and `"Entity"`, merge null with their existing type. Numeric enum membership still excludes null in both orders.

## Validation and storage lifetime

- Validation rejects unknown properties for ordinary component and nested schemas. Empty tags bypass validation.
- A default makes its field required and fills absent or explicitly undefined values. Each entity gets an independent copy of object defaults. Validating a nonempty property bag may add defaults to the caller's object. An array-typed override that supplies a typed array is converted on a shallow copy.
- Nullable values pass through the storage conversion. Null becomes zero in a typed number and false in a boolean. A dynamic column can retain null. An absent field and a present undefined field can produce different writes.
- Validation happens before resetting columns. Overlong fixed array writes fail later with `offset is out of bounds`. Earlier writes in the same addition can remain visible. Short writes replace a prefix. Resetting zeroes fixed storage and clears dynamic slots. Removal alone leaves stored values accessible. Passing `reset = false` retains untouched fields when reusing a slot.
- A fixed array occupies `eid * width .. (eid + 1) * width` in its column. `Column::read` copies that range. `read_live` creates an alias on demand, and subsequent reads return the same object. Reset and load can change the contents observed by an old view. For a dynamic slot that already holds a typed array, accessor assignment copies into the array, while loading with `Column::replace` installs a new value.

`Store::from_layout` models the internal TypeScript `createStore` API. Supply a property object with raw keys such as `i16`, `eid` or `["f32", 3]`. Resolve nested paths using `raw_layout().unwrap().index(&["child", "x"])`. The private `eid` key is a physical `u32`. `zero_like` constructs same-width shadows. Rust owns the buffers and frees them on drop. Low-level growth reproduces two reference quirks. Fixed columns of the same key can shift when the old shared buffer is sliced at new offsets. Growing a nested raw layout sets the requested capacity before returning an error. Ordinary worlds have fixed capacity.

Out-of-range accessor reads of typed fields return undefined, or false for a boolean. Scalar writes to those slots have no effect. Fixed-array writes fail on the missing view. Dynamic fields are ordinary JavaScript arrays. Rust keeps writes beyond the last slot in a sparse list to avoid allocating up to an arbitrary id. These writes never create an entity. Only declared fields can be assigned through `write_named`. String indexing through `Value::get` returns a single UTF-16 code unit. See [accessor errors](../parity/fixtures/accessor-errors.json).

## Validated input and property names

Complete scalar bags in physical order lend their entries directly to the store.
For [shuffled rows](../parity/fixtures/rotated-row.json) with up to eight fields,
the runtime records one input index per column on the stack. It checks every
name and logical value before writing and never sorts the caller's object.
A partial bag can qualify after validation writes its missing defaults. Both
paths release their input borrow before lifecycle hooks. Wider shuffled rows,
nulls, fixed arrays and explicit `type` keys use the general path.

Three orders matter. Physical columns group typed fields before dynamic ones.
Explicit overrides visit `Schema::store_indices()`, including leading numeric
keys across both groups. Empty overrides use the validated default object's
declaration order. A [throwing fixed array](../parity/fixtures/override-order.json)
can expose the difference. Validation visits later siblings after an error,
so the [original override object](../parity/fixtures/override-effects.json)
can still receive nested defaults even when component membership stays clear.

When a field accepting an array receives a typed array, even as one option
in a union, the shallow copy starts processing
at the first store key. A previous projection can therefore project a second
time or supply another typed array. A callback that adds a missing key to the
original can affect a later key on the copy. The copy's existing keys win,
including explicit undefined. Compare the [TypeScript probe](../parity/override-projection.mjs)
and [native checks](crates/minecs/tests/overrides.rs).

### Frozen and sealed inputs

Use `Value::restrict_properties` on an ordinary property bag before passing it
to a constructor. The restriction remains on every alias to the same object.

| TypeScript | Rust argument | Default writes on the caller's bag |
| --- | --- | --- |
| `Object.preventExtensions(input)` | `PropertyIntegrity::NonExtensible` | Existing keys can change. No keys can be added. |
| `Object.seal(input)` | `PropertyIntegrity::Sealed` | Existing keys can change. Keys cannot be added or removed. |
| `Object.freeze(input)` | `PropertyIntegrity::Frozen` | Even an explicit `undefined` stays unchanged. |

If validation needs a missing default and the bag rejects the write,
`add_component` retries with a private shallow copy. The first pass can
still fill later writable keys. A projection or typed array conversion
can require copying before validation starts. Nested objects keep their
identity and can receive nested defaults. See the [protected input replay](../parity/fixtures/protected-input.json).

The [copy routine](crates/minecs/src/schema/overrides.rs) also models the
effect of assigning an own `__proto__` property into a plain JS object.
It materializes the visible data keys in the private copy for validation
and assignment. The original graph and ordinary wire objects keep their
own keys. See the [copied keys replay](../parity/fixtures/copied-keys.json).

Use `Value::set` and `Value::delete` for checked property updates.
Low-level `Object::write` grants raw node access. Deep clones and decoded
objects have fresh, unrestricted data properties. Property restrictions
apply only to plain property bags. JS class and accessor descriptors
still need to be lowered by the caller.

### Key representation

Use `Value::object` with borrowed or owned strings. In low-level
`Node::Object` entries a `PropertyName` stores short UTF-8 names inline
(up to 22 bytes on 64-bit systems or 10 on wasm32). Longer names use a
boxed string. Construct a key with `.into()` and inspect it with
`.as_str()`. Numbered keys sort first. Repeated names take their last
value without moving from their first position. The [allocation measurements](../parity/reports/construction-profile.json)
include both ordinary and generated workloads.

A [dynamic column](DYNAMIC.md) keeps a compact page index. The first
concrete value allocates storage for its group of 16 slots. Untouched slots
read as undefined, including when a neighboring value populates the page.

## JS values and wire compatibility

Use `Value::object` for JS key order. `get` returns `None` for a missing property. A present `Value::Undefined`, `Value::Null` and a sparse array's `Value::Hole` remain distinct. `Value::same` follows `Object.is`, including the two signs of zero and NaN. `Value::from_utf16` retains unpaired code units in `Wtf16`. Object keys and schema names require valid Rust strings.

Cloning a dynamic object handle shares identity. `deep_clone` copies its graph while preserving cycles and aliases. Use one memo with `clone_shared` when copying multiple live roots. Dynamic nodes are local to one thread. Their short `Object::read` and `Object::write` guards must end before an incompatible borrow through an alias. Simple property operations can use `Value::get`, `set` and `delete`. Cyclic nodes use trial deletion when a handle drops. It counts incoming graph edges and preserves nodes reachable from any external owner.

The v6 binary codec retains arrays, objects, maps, sets, dates, decimal BigInt, all eleven JS typed array kinds, shared references and cycles. `Node::Projected` lets native code supply a `toJSON` function over explicit source state. JS prototypes, getters and symbols require explicit lowering by a caller. A binary value deeper than 128 nested levels returns an error to bound native stack usage. Shape tables support up to 256 shapes and 32 keys per shape.

Use `Value::stringify` for JSON text. `try_to_json` projects to the subset representable by `serde_json` and reports unsupported values such as unpaired surrogates or cycles. `to_json` returns JSON null on projection errors. Keep the graph or binary form when identity, non-finite numbers, holes or negative zero matter.

The conversion fixture checks raw DataView bits, including the cold V8 NaN payload produced by assigning undefined to a floating typed array on Node 26.15.1 x86-64. JavaScript does not specify one NaN payload. Optimized V8 execution can quiet this NaN.

## Verification

From the repository root, verify the TypeScript capture and run the scoped Rust tests.

```sh
node rust/crates/minecs/tests/schema-reference.mjs
cd rust
cargo test -p minecs --lib --test schema --test schema_reference --test storage --test value
```

Use `--record` on the Node command only when intentionally capturing the reference. The script bundles the source TypeScript directly and records results in [schema-reference.json](crates/minecs/tests/schema-reference.json).

| Reference area | Native checks |
| --- | --- |
| Component, Decorators, Schema and Types tests | [schema.rs](crates/minecs/tests/schema.rs) groups registration, inheritance by descriptor copy, metadata, defaults, strict validation, nested data, enum helpers and typed handles. |
| Storage tests and private raw layouts | [storage.rs](crates/minecs/tests/storage.rs) covers raw keys, nested paths, scalar widths, growth, resets, shadows, array boundaries and retained aliases. |
| Edge cases, overrides and conversion behavior | [schema_reference.rs](crates/minecs/tests/schema_reference.rs) compares physical order, enum keys, errors, values after failures and numeric bits to the captured TypeScript output. |
| Dynamic values, snapshots and sharing | [value.rs](crates/minecs/tests/value.rs) and [graph.rs](crates/minecs/src/value/graph.rs) check identity, sparse arrays, typed arrays, conversion, circular ownership and release. |
| ValueCodec and binary compatibility | [codec/tests.rs](crates/minecs/src/codec/tests.rs) compares bytes, shape definitions, object numbering, held references and projected values, then checks malformed inputs. |

The [entity key benchmark](crates/minecs/tests/value_benchmark.rs) isolates construction of snapshot objects. On a Ryzen 9 7950X with rustc 1.97.0, release build, one warm-up and seven measured runs, median time for 10,000 ordered keys changed from 81.321 ms with per-insert duplicate scans to 0.230 ms with one stable sort and deduplication. With 9,500 keys after 500 swap removals the same measurements were 86.187 ms and 0.351 ms. These times cover key conversion and object construction only. Reproduce the current version from `rust/` with `cargo test -p minecs --release --test value_benchmark -- --ignored --nocapture`.
