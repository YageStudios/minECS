# minECS snapshots and delta packets

The Rust runtime writes the version 6 format from [Serialize.ts](../src/Serialize.ts). It reads versions 4, 5 and 6 as in [Deserialize.ts](../src/Deserialize.ts). Both ends must supply matching [component descriptors](SCHEMA.md). Payloads identify components by name and carry mask locations. Field types, fixed lengths and physical field order come from the local descriptors.

## Choosing the API

| TypeScript | Rust |
| --- | --- |
| `serializeWorld(SerialMode.BINARY, world)` | `world.serialize_binary()?` returns `Vec<u8>` |
| `serializeWorldView(world, initialBytes)` | `world.serialize_world_view(&mut scratch)?` borrows a caller-owned `Vec<u8>` |
| `serializeWorld(SerialMode.BASE64, world)` | `world.serialize_base64()?` |
| `serializeWorld(SerialMode.JSON, world)` | `world.serialize_json()?` returns an independent graph |
| `JSON.stringify(serializeWorld(SerialMode.JSON, world))` | `world.serialize_json()?.stringify()?` |
| `deserializeWorld(data, options)` | `registry.deserialize_binary(bytes, options)?`, `deserialize_base64` or `deserialize_world` |
| `deserializeWorld(data, world)` | `world.load_binary(bytes)?`, `load_base64`, `load_json` or `deserialize_world` |
| `createDeltaSerializer(world)` | `DeltaSerializer::new()` binds on the first successful send |
| `stream.serialize()`, `stream.serializeView()`, `stream.reset()` | `stream.serialize(&mut host)?`, `stream.serialize_view(&mut host)?`, `stream.reset()` |
| `applyDelta(bytes, peer)` | `peer.apply_delta(bytes)?` |

The generic `world.serialize_world(mode)?` returns the matching `SerializedWorld` variant. A binary view accepts an offset slice such as `&packet[17..]`. Rust borrows the scratch buffer until the last use of the view, preventing accidental reuse. Supply `Vec::with_capacity(n)` to preallocate space for full snapshots. Both view methods grow their buffers on demand. The delta serializer owns its scratch space across calls.

A stream starts with a full snapshot. Load it once and apply the remaining packets in order. This example assumes both worlds have the same position descriptor.

```typescript
const stream = createDeltaSerializer(host);
const peer = deserializeWorld(stream.serializeView());
host(Position, player).x = 42;
applyDelta(stream.serializeView(), peer);
```

```rust
let mut stream = DeltaSerializer::new();
let mut peer = registry.deserialize_binary(stream.serialize_view(&mut host)?, Default::default())?;
host.set_number(position, player, x, 42.0);
peer.apply_delta(stream.serialize_view(&mut host)?)?;
```

[The Rust API example](crates/minecs/src/wire/mod.rs) includes registration and runs as a doctest. For separate consumers, create a serializer for each independent send schedule. A serializer may be reused with another world after `reset()`.

## Encoding conventions

[BinaryIO.ts](../src/BinaryIO.ts) and [io.rs](crates/minecs/src/wire/io.rs) use big-endian fixed-width numbers without alignment padding. `V` below means unsigned LEB128, seven bits per byte, least significant group first. A high continuation bit announces another group. `I` means an unsigned entity index in the packet's width.

A string starts with `V(2 × length + wide)`, counting UTF-16 code units. If every unit fits in one byte, `wide = 0` and each unit is one Latin-1 byte. Otherwise `wide = 1` and each unit occupies two big-endian bytes. Empty strings, NULs, surrogate pairs and unpaired code units in values round-trip. `Value::Wtf16` preserves unpaired units. Component names, query keys and object keys require valid Rust strings.

The Base64 writer emits standard padded text of the complete binary snapshot. Loading also accepts missing padding, URL-safe characters, whitespace and stray punctuation, matching the reference fallback decoder for these spellings.

## Version 6 packet order

### Prefix

| Field | Width | Meaning |
| --- | --- | --- |
| Version | u16 | 6 |
| Mode | u8 | 0 full, 1 delta with whole lists, 2 delta with list patches |
| Index width | u8 | 2 through world size and cursor 65,535, otherwise 4 |
| Sequence | V | Only in modes 1 and 2 |

Deltas also use four-byte indices whenever the sender's original capacity exceeds 65,535. A sender can load a smaller snapshot and still need to clear high slots on its replicas. The frame counter and sequence number have separate meanings. A sequence advances on each successful delta, survives serializer reset and fits the JavaScript exact integer range through `2^53 − 1` on both desktop and wasm32.

### Whole lists and layout, modes 0 and 1

[header.rs](crates/minecs/src/wire/header.rs) reads and writes this section. A list starts with `I(length)` followed by each `I(id)`. In dense lists all-one bits represent a missing slot. Rust uses `u32::MAX` for that sentinel. The removed-id list carries ordinary ids in reuse order.

1. Entity dense list and removed-id list.
2. Entity cursor and world size as `I`, then the next component bit and frame as `u32`.
3. `u16` component count, then each component name, mask generation `u32` and bit `u32` in the sender's component map order.
4. `u16` query count. Each record holds the name, dense list, deferred removal list, query key, mask map and generation list. The map uses a `u16` count and pairs of `u32` generation and `f64` mask. The generation list uses a `u16` count and `f64` elements.
5. `u16` dirty query count and dirty names in query map order.

Loading applies the transmitted order. Additional local components follow it with fresh bits. Their local component handles remain stable. Sparse indices are rebuilt from dense order. Loading preserves per-world system instances and avoids replaying ordinary membership hooks.

### List patches, mode 2

[lists.rs](crates/minecs/src/wire/lists.rs) writes `V(cursor)`, `V(size)`, the next bit and frame as `u32`, then patches for the entity list, removed list and each query's two lists. Finally it writes one `V(0)` or `V(1)` dirty flag per query.

An unchanged list is just `V(0)`. A changed list begins with `V(new length + 1)`, followed by runs of `V(count)`, `V(skipped positions since the previous run)` and `count` entries of `V(id + 1)`. Zero represents the missing id. A zero count ends the list. A pure truncation therefore needs only the biased length and a terminator. The reference includes gaps of up to two unchanged entries in a run when another changed entry follows.

Patches apply to a private copy of the previous received lists. Local sorting and committing deferred removals between packets cannot change this baseline. Mode 2 accepts the next sequence or an immediate duplicate. A gap is an error. Mode 1 sends new lists and can establish a new list baseline, but still relies on earlier component state. Recover a lost packet by replaying missing packets in order or sending a new full snapshot.

### Masks and columns, all modes

1. The mask section starts with a `u16` generation count. Each generation has a `u32` entry count and that many pairs of `I(id)` and `u32` mask.
2. The column section begins with an absolute `u32` shape-table offset from the start of this packet, or zero when absent, followed by a `u16` count of emitted columns.
3. Each column has a `u16` physical column number and a `u32` number of entries. An entry starts with `I(id)` and the value encoding below.
4. The optional shape table follows all values.

Columns follow the transmitted component order, then physical field order within each component. A tag consumes one column number but emits no value. Masks and stored values are independent. A full scan covers the slots below the cursor, including removed and disabled data. Zero masks, positive numeric zero and undefined dynamic values are implicit. This retains data for a later `add_component(..., false)`. A full load starts with cleared indexed storage.

Snapshots and a serializer's first baseline skip untouched dynamic pages.
The writer [visits page indices in ascending order](crates/minecs/src/storage/column/dynamic.rs)
to preserve object numbering and residual rows even when a higher id was
written first. Later resyncs can require explicit undefined values for
previously populated slots. They use the full candidate scan. See
[page order and resync](../parity/fixtures/dynamic-page-order.json).

| Storage | Per-entry encoding |
| --- | --- |
| Numeric scalar | Its native column width. `number` uses binary64, `float32` uses binary32 and booleans use their raw byte. |
| Fixed numeric array | `V(changed count)` followed by all elements in order if fully changed. Otherwise each element is preceded by an index. Indices occupy 1 byte through length 256, 2 through 65,536 and 4 above. |
| Dynamic value | One tagged value, independent of the logical schema after an accessor write. |

### Tagged values

[ValueCodec.ts](../src/ValueCodec.ts) and [codec](crates/minecs/src/codec.rs) number objects in preorder across the packet. Containers reserve their number before their children, allowing cycles. The following table gives the bytes after each one-byte tag.

| Tag | Meaning | Body |
| --- | --- | --- |
| 0, 1, 2, 3 | Undefined, null, false, true | Empty |
| 4 | Number | `f64`, including negative zero and non-finite values |
| 5 | Text | Encoded string |
| 6 | Array | `V(length)`, one tagged item per slot |
| 7 | Plain object | `V(count)`, then key text and value for each property |
| 8 | Map | `V(count)`, then tagged key and value pairs in insertion order |
| 9 | Set | `V(count)`, then tagged members in insertion order |
| 10 | Typed array | Kind byte, `V(length)` and elements in big-endian order |
| 11 | Date | `f64` milliseconds |
| 12 | BigInt | Decimal string |
| 13 | Array hole | Empty, valid only as an array slot |
| 14 | REF | `V(distance back from next object number)` |
| 15 | HELD | `V(column)`, `V(entity)`, `V(object number within that unchanged value)` |
| 16 | Shaped object | `V(shape number)` and values in shape key order |

Typed-array kind ids 0 through 10 correspond to Int8, Uint8, Uint8Clamped, Int16, Uint16, Int32, Uint32, Float32, Float64, BigInt64 and BigUint64. The last two preserve all 64 bits. A logical `int64` or `uint64` component field follows the reference's dynamic number mapping.

A shape describes an ordered key list. Lists of 1 through 32 keys can receive numbers in order of first use, up to 256 distinct lists. Other objects carry keys inline. A stream retains its numbering across sends. Each packet includes the definitions it uses, in encounter order. The table contains `V(count)` followed by `V(shape number)`, `V(key count)` and that many encoded keys per definition.

## Tracking and recovery

[DeltaTracking.ts](../src/DeltaTracking.ts), [tracking.rs](crates/minecs/src/wire/tracking.rs) and [values.rs](crates/minecs/src/wire/values.rs) implement ordered candidate lists and per-consumer copies of last-sent data.

- A scalar write, mutable view read or object read records the slot. Use `world.read` to obtain a mutable value in the same send interval as the edit. Mutating a previously retained alias after a send without another tracked access can bypass tracking, as in TypeScript. Reading raw storage bypasses the mark.
- After the initial snapshot the first incremental send carries whole lists. Subsequent sends can use patches. An unchanged first delta can therefore be much larger than an unchanged later delta.
- The first mark fixes the candidate's position in a batch. Every consumer receives batches since its prior send. If a consumer's pending list grows beyond capacity, it scans the complete column. Numeric checks distinguish both zeros and treat repeated NaNs as unchanged.
- Each dynamic graph is compared both by bytes and by identity. Updating one holder follows other aliases, including aliases of objects just released. Equal copies can therefore start or stop sharing. A HELD lookup resolves only against unchanged slots, in the current column order.
- Serializing a full snapshot forces each existing consumer's next packet to carry whole lists and resend its pending slots. This handles edits that return to their previous values after a new peer joined. Loading a snapshot requests a full comparison on the next send. A relay marks individual incoming v6 delta edits.
- If the first send fails, the next attempt starts from a full snapshot. A failed delta keeps pending changes and forces whole lists and a retry of affected values. The sequence advances only after success.
- Rust rejects a serializer used with another world before publishing that world's pending batch. This prevents an invalid call from introducing duplicate forced writes.

A malformed packet can fail after partially modifying the target, as in the reference. Version, mode, capacity and list sequence checks precede applying state. For untrusted input, set an application packet-size limit and use a preallocated world or inspect `payload_size` before allocating. The convenience registry loader sizes a world from the declared capacity. Rust additionally rejects impossible lengths, indices, unsupported shape counts and nesting deeper than 128 levels. Treat a failed partial load as requiring a fresh snapshot.

## Earlier versions and JSON

[legacy.rs](crates/minecs/src/wire/legacy.rs) reads v4 and v5 snapshots and deltas. Version 4 always uses narrow indices. Version 5 adds the width byte. Both use Latin-1 names prefixed by a `u16` length, whole lists and no delta sequence. A three-byte version and mode header alone clears entity state. Legacy rows imply membership and use 32-bit entity ids. Numeric values and fixed-array index/value pairs occur inline. Logical values can use null and undefined markers, schema-guided inline records, or a trailing Latin-1 JSON section with Map and Set revival. Removed ids have their masks cleared before a legacy delta. Subsequent sends use v6.

[In-memory JSON snapshots](crates/minecs/src/json.rs) carry component records, layout, queries, dirty names, entity lists, cursor, size and frame. `residual` captures stored values outside live membership, `unset` keeps explicit undefined defaults, `shared` links aliased paths and `queryOrder` preserves numeric-looking names. JSON text inherits JavaScript's representational limits. Use binary to send arbitrary graphs, cycles, BigInts, sparse holes, dynamic typed arrays and non-finite numbers.

There is a reference quirk when restoring exactly 31 or 62 components into a world with the identical subset. A JSON load drops the empty trailing mask generation. Lazily registering one more component then reuses bit 1 of the last full generation. Entities with that earlier bit appear to have the new component too. Binary and Base64 retain the trailing row. Both direct probes check all three modes at both boundaries. The native port preserves this behavior.

## Reproduction and regression coverage

Run these from the repository root. Regenerate the direct byte comparison using `--record` only when intentionally updating the TypeScript capture.

```sh
node rust/crates/minecs/tests/wire_golden.mjs
cargo test --locked --manifest-path rust/Cargo.toml -p minecs --lib wire::
cargo test --locked --manifest-path rust/Cargo.toml -p minecs --test wire
cargo test --locked --manifest-path rust/Cargo.toml -p minecs --doc wire::
node parity/run.mjs
```

The [live producer](crates/minecs/tests/wire_golden.mjs) records 23 payloads
in [wire_golden.json](crates/minecs/tests/wire_golden.json).
[golden.rs](crates/minecs/tests/wire/golden.rs) exercises the original
captures and a sequence transition across 2³².
[numbers.rs](crates/minecs/tests/wire/numbers.rs) compares the eight
additional patches for sparse binary64 values in 65,535 and 65,537 slots.
They exercise both index widths with negative zero, the smallest subnormal,
negative infinity and a specific quiet NaN. The producer assigns the NaN
directly from a DataView value. Passing it through a JS number array can
change its bits before the component setter sees it. The
[shared operation harness](../parity/README.md) additionally injects each
runtime's payloads into the other runtime and runs both same-language paths.

The following regressions came from replay and manual boundary probes.

- Seed 0 at 500 decisions produced a redundant shape in TypeScript. An empty cached key list can alias the next visited list, even when that next value is unchanged. The direct `shape_alias` case first yielded 121 Rust bytes versus 128 TypeScript bytes and differed at offset 116. The writer preserves the extra definition. The [reduced trace](../parity/fixtures/delta-borrowed-shapes.json) exercises it separately.
- A validation error before a snapshot initially caused a 145-byte Rust delta versus 71 bytes from TypeScript. Marking now occurs only after validation and before writes. A later failing fixed-array copy still has to send the partial writes, producing 145 bytes in both runtimes. The two direct fixtures exercise both boundaries.
- A legacy delta that shrank a receiver from 64 slots to 50 while adding generations initially indexed the new, shorter mask rows with retired ids. TypeScript retained a 64-entry old row and two new 50-entry rows. The Rust loader now clears only existing slots. The regression repeats this case for versions 4 and 5.

| TypeScript suite | Native cases under [tests/wire](crates/minecs/tests/wire) |
| --- | --- |
| Serialization, Serialization.extended | `compatibility.rs`, `snapshots.rs`, `delta.rs` cover nested schemas, all snapshot modes, system and view identity, query state and changed fields |
| LargeWorld | `large.rs` covers width transitions, id 65,535, a 70,000-entity snapshot, high-id delta, target capacity, regrowth and scratch buffers |
| parity/legacy | `legacy.rs` replays 0.2.4 version 5, the width-free version 4 counterpart and an additional typed nested schema captured at commit 73e7fa2 |
| parity/sending | `numbers.rs`, `lists.rs` and `snapshots.rs` check scalar and fixed widths, odd offsets, Base64, zero capacity and a 500,000-id list run |
| parity/lists, parity/deadids | `lists.rs` checks sparse updates, local sorts, replay, late registration, joins, disabled members and deferred cleanup |
| parity/snapshot, parity/loading | `snapshots.rs`, `large.rs`, `malformed.rs` and [json.rs](crates/minecs/tests/json.rs) check strings, lists, sparse sentinels, defaults, isolation, failures and reloads |
| parity/delta | `delta.rs` checks generations, residual slots, order, multiple consumers, relay, retries and forced sends |
| parity/shared, parity/objects | `graphs.rs`, `shapes.rs` and [codec tests](crates/minecs/src/codec/tests.rs) cover aliases, cycles, projections, held numbers, shape limits and fallback keys |
| EdgeCases, Coverage.remaining, Coverage.tail | `compatibility.rs`, `numbers.rs`, `malformed.rs` check client-only bits, numeric limits and wrapping, malformed tags, truncation and recovery |

## Held-reference profile

One entity contains an array of separate objects. The next N entities acquire aliases into that array in reverse order. Each timed call generates a delta using a reusable buffer. The test applies the packet, checks identity and exact length, then sends a clearing delta outside the timed interval. It uses three warmups, eleven measured samples and `black_box`. Linux x86-64, AMD Ryzen 9 7950X, rustc 1.97.0, optimized release build.

| Aliases | Bytes | Median with repeated reverse scans | Median with per-packet index |
| ---: | ---: | ---: | ---: |
| 1,000 | 6,910 | 0.668 ms | 0.517 ms |
| 10,000 | 69,910 | 26.562 ms | 5.551 ms |
| 25,000 | 183,529 | 136.560 ms | 25.167 ms |

The measured path now builds an object-position index lazily for an unchanged graph with more than 16 objects, matching the reference threshold. Smaller graphs retain the short reverse scan. These measurements cover this workload only. Reproduce the current implementation with the [optional profile](crates/minecs/tests/wire/profile.rs).

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p minecs --test wire --release profile::held_positions -- --ignored --nocapture
```
