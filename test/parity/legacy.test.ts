// Payloads written by 0.2.4 (version 5) and version 4 must stay readable
import { describe, expect, test } from "vitest";
import { Component, defaultValue, nullable, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import { createDeltaSerializer } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
import { addEntity, createWorld, hasComponent } from "../../src/World";
import { expectSame } from "./helpers";

@Component()
class LgPos extends Schema {
  @type("number")
  x: number;

  @type("number")
  @defaultValue(7)
  y: number;
}

@Component()
class LgVec extends Schema {
  @type(["float32", 3])
  v: Float32Array;
}

@Component()
class LgTag extends Schema {}

@Component()
class LgData extends Schema {
  @type("string")
  s: string;

  @type("object")
  o: any;

  @type("number")
  @nullable()
  n: number | null;

  @type(["number"])
  list: number[];
}

const query = defineQuery([LgPos, LgTag]);

const FULL =
  "AAUAAgAEAAAAAQAEAAMAAQACAAUAMgAAABAAAAAMAAQABkxnRGF0YQAAAAAAAAABAAVMZ1BvcwAAAAAAAAACAAVMZ1RhZwAAAAAAAAAEAAVMZ1ZlYwAAAAAAAAAIAAEAC0xnUG9zfExnVGFnAAMAAAACAAQAAQACAAtMZ1Bvc3xMZ1RhZwABAAAAAEAYAAAAAAAAAAEAAAAAAAAAAAABAAtMZ1Bvc3xMZ1RhZwAAAOEAAAAAAAEAAAADAAAAAAAAAAAAAQAAAAEAAAADAAVo6WxsbwACAAAAAQAAAAMAAAMAAAABAAAAAwAAAgBAEAAAAAAAAABAFAAAAAAAAAAEAAAABAAAAAA/4AAAAAAAAAAAAAE/+AAAAAAAAAAAAARAEgAAAAAAAAAAAANADAAAAAAAAAAFAAAABAAAAABAHAAAAAAAAAAAAAFAHAAAAAAAAAAAAARAHAAAAAAAAAAAAANAHAAAAAAAAAAGAAAAAgAAAAAAAAAEAAcAAAABAAAAAQMAP4AAAAFAAAAAAkBAAAAAAAAweyIzIjp7IkxnRGF0YSI6eyJvIjp7ImEiOlsxLHsiYiI6Mn1dLCJtIjoieCJ9fX19";
const DELTA =
  "AAUBAgAFAAAAAQAEAAMABQABAAIABgAyAAAAEAAAAA0ABAAGTGdEYXRhAAAAAAAAAAEABUxnUG9zAAAAAAAAAAIABUxnVGFnAAAAAAAAAAQABUxnVmVjAAAAAAAAAAgAAQALTGdQb3N8TGdUYWcAAwAAAAIABAABAAIAC0xnUG9zfExnVGFnAAEAAAAAQBgAAAAAAAAAAQAAAAAAAAAAAAEAC0xnUG9zfExnVGFnAAAAOwABAAAAAQAAAAMAA2J5ZQAEAAAAAQAAAABAWMAAAAAAAAAGAAAAAQAAAAUABwAAAAEAAAABAQHBAAAAAAAAAnt9";

const bytes = (base64: string) => Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));

// Version 4 is version 5 without the index width byte
const asV4 = (payload: Uint8Array) => {
  const v4 = new Uint8Array(payload.length - 1);
  v4.set(payload.subarray(0, 3));
  v4.set(payload.subarray(4), 3);
  new DataView(v4.buffer).setUint16(0, 4);
  return v4;
};

describe.each([
  ["5", (payload: Uint8Array) => payload],
  ["4", asV4],
])("version %s payloads", (_version, convert) => {
  const load = () => deserializeWorld(convert(bytes(FULL)).buffer as ArrayBuffer, createWorld(50));

  test("full snapshot", () => {
    const world = load();
    expect(world.frame).toBe(12);
    expect([...world.entitySparseSet.dense]).toEqual([0, 1, 4, 3]);
    expect([...world.removed]).toEqual([2]);
    expect([0, 1, 3, 4].map((eid) => [world(LgPos, eid).x, world(LgPos, eid).y])).toEqual([
      [0.5, 7],
      [1.5, 7],
      [3.5, 7],
      [4.5, 7],
    ]);
    expect([0, 1, 2, 3, 4].map((eid) => hasComponent(world, LgTag, eid))).toEqual([true, false, false, false, true]);
    expect(Array.from(world(LgVec, 1).v)).toEqual([1, 2, 3]);
    const data = world(LgData, 3);
    expect([data.s, data.o, data.n, data.list]).toEqual(["héllo", { a: [1, { b: 2 }], m: "x" }, 0, [4, 5]]);
    expect([...query(world)]).toEqual([0, 4]);
  });

  test("delta", () => {
    const world = load();
    applyDelta(convert(bytes(DELTA)).buffer as ArrayBuffer, world);
    expect(world.frame).toBe(13);
    expect(world(LgPos, 0).x).toBe(99);
    expect(Array.from(world(LgVec, 1).v)).toEqual([1, -8, 3]);
    expect(world(LgData, 3).s).toBe("bye");
    expect(hasComponent(world, LgTag, 5)).toBe(true);
    expect(addEntity(world)).toBe(6);
  });

  test("an old payload loaded into a tracked world reaches that world's replicas", () => {
    const world = createWorld(50);
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(50));
    deserializeWorld(convert(bytes(FULL)).buffer as ArrayBuffer, world);
    applyDelta(serializer.serialize(), replica);
    expectSame(replica, world);
    applyDelta(convert(bytes(DELTA)).buffer as ArrayBuffer, world);
    applyDelta(serializer.serialize(), replica);
    expectSame(replica, world);
  });
});
