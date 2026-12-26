import { describe, expect, test } from "vitest";
import { Component, defaultValue, nullable, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import { SerialMode, type World } from "../../src/Types";
import {
  addComponent,
  addEntity,
  createWorld,
  disableComponent,
  hasComponent,
  removeComponent,
  removeEntity,
} from "../../src/World";
import { serializeWorld } from "../../src/Serialize";
import { deserializeWorld } from "../../src/Deserialize";
import { SNAPSHOT_MODES, dump, expectSame, join, link, show } from "./helpers";

@Component()
class SnPos extends Schema {
  @type("number")
  x: number;

  @type("number")
  @defaultValue(7)
  y: number;
}

@Component()
class SnVec extends Schema {
  @type(["float32", 3])
  v: Float32Array;
}

@Component()
class SnWide extends Schema {
  @type(["uint8", 256])
  bytes: Uint8Array;
}

@Component()
class SnText extends Schema {
  @type("string")
  s: string;

  @type("string")
  @defaultValue("fallback")
  d: string;
}

@Component()
class SnObj extends Schema {
  @type("object")
  o: any;
}

@Component()
class SnList extends Schema {
  @type(["number"])
  nums: number[];

  @type(["string"])
  strs: string[];
}

class SnInner extends Schema {
  @type("number")
  @nullable()
  a: number | null;

  @type("object")
  @nullable()
  extra: any;
}

@Component()
class SnNested extends Schema {
  @type(SnInner)
  one: SnInner;

  @type([SnInner])
  many: SnInner[];
}

// Field names the JSON writer also uses
@Component()
class SnNames extends Schema {
  @type("string")
  id: string;

  @type("number")
  store: number;
}

const qPos = defineQuery([SnPos]);
const qPosVec = defineQuery([SnPos, SnVec]);

const setup = (size = 32) => {
  const world = createWorld(size);
  qPos(world);
  qPosVec(world);
  return world;
};

describe.each(SNAPSHOT_MODES)("%s snapshot", (mode) => {
  const withObject = (o: any) => {
    const world = setup();
    addComponent(world, SnObj, addEntity(world), {});
    (world(SnObj).store as any).o[0] = o;
    return join(world, mode)(SnObj, 0).o;
  };

  test.each([
    ["empty", ""],
    ["Latin1", "é ÿ"],
    ["CJK", "日本語"],
    ["emoji", "🎮 ok"],
    ["lone surrogate", "a\ud800b"],
    ["NUL", "a\0b"],
    ["255 chars", "a".repeat(255)],
    ["256 chars", "b".repeat(256)],
    ["300 chars", "c".repeat(300)],
    ["70000 chars", "d".repeat(70000)],
    ["70000 wide chars", "日".repeat(70000)],
  ])("string field: %s", (_name, s) => {
    const world = setup();
    const eid = addEntity(world);
    const after = addEntity(world);
    addComponent(world, SnText, eid, { s });
    addComponent(world, SnText, after, { s: "after" });
    const clone = join(world, mode);
    expect(clone(SnText, eid).s === s).toBe(true);
    expect(clone(SnText, after).s).toBe("after");
  });

  test.each<[string, any]>([
    ["non-Latin1 text", { 名: "日本", list: ["🎮"] }],
    ["NaN and infinities", { a: NaN, b: Infinity, c: -Infinity }],
    ["negative zero", { a: -0, b: [-0, 0] }],
    ["undefined members", { a: undefined, b: [undefined, 1, null] }],
    ["Map and Set", { m: new Map<any, any>([["a", new Map([[1, 2]])]]), s: new Set([3, "x"]) }],
    ["object that looks like an encoded Map", { dataType: "Map", value: [["a", 1]] }],
    ["object that looks like an encoded Set", { dataType: "Set", value: [1] }],
    ["key order", { z: 1, a: 2, m: 3 }],
    ["typed array member", { bytes: new Uint8Array([1, 2, 255]), f: new Float32Array([0.5, -0]) }],
    ["__proto__ key", JSON.parse('{"__proto__":{"a":1},"b":2}')],
    ["empty containers", { a: {}, b: [], c: "" }],
  ])("object field: %s", (_name, value) => {
    const result = withObject(value);
    expect(show(result)).toBe(show(value));
    expect(result).not.toBe(value);
  });

  test("top-level null, undefined and falsy object values", () => {
    for (const value of [null, undefined, 0, false, "", [], [[]]]) {
      expect(show(withObject(value))).toBe(show(value));
    }
  });

  test("a default overwritten with undefined stays undefined", () => {
    const world = setup();
    const eid = addEntity(world);
    addComponent(world, SnText, eid, { s: "a" });
    (world(SnText, eid) as any).d = undefined;
    const clone = join(world, mode);
    expect((clone(SnText, eid) as any).d).toBe(undefined);
    expectSame(clone, world);
  });

  test("nullable nested objects keep their contents", () => {
    const world = setup();
    const eid = addEntity(world);
    addComponent(world, SnNested, eid, {
      one: { a: 1, extra: { deep: [1, { x: 2 }] } } as any,
      many: [{ a: null, extra: { k: "v" } } as any, { a: 2, extra: null } as any],
    });
    expectSame(join(world, mode), world);
  });

  test("a fixed array with 256 elements", () => {
    const world = setup();
    const eid = addEntity(world);
    const bytes = Array.from({ length: 256 }, (_, i) => 255 - i);
    addComponent(world, SnWide, eid, { bytes });
    addComponent(world, SnPos, eid, { x: 4 });
    const clone = join(world, mode);
    expect(Array.from(clone(SnWide, eid).bytes)).toEqual(bytes);
    expectSame(clone, world);
  });

  test("an array with more than 65535 items", () => {
    const world = setup();
    const eid = addEntity(world);
    const nums = Array.from({ length: 70000 }, (_, i) => i);
    addComponent(world, SnList, eid, { nums, strs: ["日", "x".repeat(400)] });
    const clone = join(world, mode);
    expect(clone(SnList, eid).nums.length).toBe(70000);
    expect(show(clone(SnList, eid).nums) === show(nums)).toBe(true);
    expect(clone(SnList, eid).strs).toEqual(["日", "x".repeat(400)]);
  });

  test("fields named id and store", () => {
    const world = setup();
    const eid = addEntity(world);
    addComponent(world, SnNames, eid, { id: "hero", store: 3 } as any);
    const clone = join(world, mode);
    expect(show({ ...clone(SnNames, eid) })).toBe(show({ ...world(SnNames, eid) }));
    expectSame(clone, world);
  });

  test("values left behind by removeComponent come back with reset=false", () => {
    const world = setup();
    const eid = addEntity(world);
    addComponent(world, SnPos, eid, { x: 9 });
    addComponent(world, SnVec, eid, { v: [1, 2, 3] });
    addComponent(world, SnObj, eid, { o: { a: 1 } });
    removeComponent(world, SnPos, eid);
    removeComponent(world, SnVec, eid);
    removeComponent(world, SnObj, eid);
    const clone = join(world, mode);
    expectSame(clone, world);
    for (const w of [world, clone]) {
      addComponent(w, SnPos, eid, undefined, false);
      addComponent(w, SnVec, eid, undefined, false);
      addComponent(w, SnObj, eid, undefined, false);
    }
    expect(clone(SnPos, eid).x).toBe(9);
    expect(Array.from(clone(SnVec, eid).v)).toEqual([1, 2, 3]);
    expectSame(clone, world);
  });

  test("values left behind by disableComponent and removeEntity", () => {
    const world = setup();
    const a = addEntity(world);
    const b = addEntity(world);
    addComponent(world, SnPos, a, { x: 9 });
    addComponent(world, SnPos, b, { x: 12 });
    disableComponent(world, SnPos, a);
    removeEntity(world, b);
    const clone = join(world, mode);
    expectSame(clone, world);
    for (const w of [world, clone]) {
      expect(addEntity(w)).toBe(b);
      addComponent(w, SnPos, a, undefined, false);
      addComponent(w, SnPos, b, undefined, false);
    }
    expect(clone(SnPos, b).x).toBe(12);
    expectSame(clone, world);
  });

  test("a joiner serializes to the same bytes, whichever queries it had created before", () => {
    const world = createWorld(32);
    qPos(world);
    qPosVec(world);
    const eid = addEntity(world);
    addComponent(world, SnPos, eid, { x: 1 });
    addComponent(world, SnVec, eid);
    const target = createWorld(32);
    qPosVec(target);
    qPos(target);
    const clone = join(world, mode, target);
    expectSame(clone, world);
    expect(serializeWorld(SerialMode.BASE64, clone)).toBe(serializeWorld(SerialMode.BASE64, world));
  });

  test("a joiner runs cleanup hooks and query updates in the source's query order", () => {
    const world = createWorld(32);
    qPos(world);
    qPosVec(world);
    const target = createWorld(32);
    qPosVec(target);
    qPos(target);
    const clone = join(world, mode, target);
    expect([...clone.queryMap.keys()]).toEqual([...world.queryMap.keys()]);
    expect([...clone.queries].map((q) => q.queryKey)).toEqual([...world.queries].map((q) => q.queryKey));
  });

  test("the joiner does not share memory with the source", () => {
    const world = setup();
    const eid = addEntity(world);
    addComponent(world, SnObj, eid, { o: { a: [1] } });
    const clone = join(world, mode);
    clone(SnObj, eid).o.a.push(2);
    expect(show(world(SnObj, eid).o)).toBe(show({ a: [1] }));
  });

  test("loading over a used world leaves nothing of it behind", () => {
    const used = setup();
    for (let i = 0; i < 10; i++) {
      const eid = addEntity(used);
      addComponent(used, SnPos, eid, { x: 100 + i });
      addComponent(used, SnObj, eid, { o: { i } });
      addComponent(used, SnVec, eid, { v: [i, i, i] });
    }
    const world = setup();
    addComponent(world, SnPos, addEntity(world), { x: 1 });
    addEntity(world);
    join(world, mode, used);
    expectSame(used, world);
    expect(hasComponent(used, SnObj, 1)).toBe(false);
    const eid = addEntity(used);
    addComponent(used, SnPos, eid, undefined, false);
    expect(used(SnPos, eid).x).toBe(0);
  });
});

describe("JSON text", () => {
  test("survives JSON.stringify / JSON.parse for JSON-shaped data", () => {
    const world = setup();
    const a = addEntity(world);
    const b = addEntity(world);
    addComponent(world, SnPos, a, { x: 2 });
    addComponent(world, SnVec, a, { v: [1, 2, 3] });
    addComponent(world, SnText, b, { s: "日本" });
    (world(SnText, b) as any).d = undefined;
    removeComponent(world, SnPos, a);
    removeEntity(world, b);
    const text = JSON.stringify(serializeWorld(SerialMode.JSON, world));
    expectSame(deserializeWorld(JSON.parse(text), createWorld(32)), world);
  });

  test("a component with a missing field still gets the field's default", () => {
    const world = setup();
    addComponent(world, SnText, addEntity(world), { s: "a", d: "b" });
    const json = JSON.parse(JSON.stringify(serializeWorld(SerialMode.JSON, world)));
    delete json.entities[0].components.SnText.d;
    expect(deserializeWorld(json, createWorld(32))(SnText, 0).d).toBe("fallback");
  });
});

describe("values whose type differs from the schema (writes are not validated)", () => {
  test.each<[string, any]>([
    ["number in a string field", 5],
    ["object in a string field", { a: 1 }],
    ["array in a string field", ["日"]],
    ["boolean in a string field", true],
  ])("%s", (_name, value) => {
    const world = setup();
    const eid = addEntity(world);
    addComponent(world, SnText, eid, { s: "a" });
    const { replica, send } = link(world);
    send();
    (world(SnText, eid) as any).s = value;
    send();
    expect(show(replica(SnText, eid).s)).toBe(show(value));
    expectSame(join(world), world);
  });

  test("extra and missing members of a nested schema object", () => {
    const world = setup();
    const eid = addEntity(world);
    addComponent(world, SnNested, eid, { one: { a: 1, extra: null } as any });
    (world(SnNested, eid) as any).one = { extra: null, bonus: [1] };
    const clone = join(world);
    expect(show(clone(SnNested, eid).one)).toBe(show({ extra: null, bonus: [1] }));
  });
});

test("dump() itself sees what toEqual would miss", () => {
  const world: World = setup();
  const eid = addEntity(world);
  addComponent(world, SnPos, eid, { x: 0 });
  const before = dump(world);
  world(SnPos, eid).x = -0;
  expect(dump(world)).not.toEqual(before);
});
