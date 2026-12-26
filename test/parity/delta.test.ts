import { describe, expect, test } from "vitest";
import { Component, defaultValue, nullable, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import type { World } from "../../src/Types";
import {
  addComponent,
  addEntity,
  createWorld,
  disableComponent,
  hasComponent,
  removeComponent,
  removeEntity,
} from "../../src/World";
import { createDeltaSerializer, serializeWorld } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
import { SerialMode } from "../../src/Types";
import { dump, expectSame, join, link, show } from "./helpers";

@Component()
class DtPos extends Schema {
  @type("number")
  x: number;

  @type("number")
  @defaultValue(7)
  y: number;
}

@Component()
class DtTag extends Schema {}

@Component()
class DtVec extends Schema {
  @type(["float32", 3])
  v: Float32Array;

  @type("float32")
  w: number;
}

@Component()
class DtData extends Schema {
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

const fillers: (typeof Schema)[] = [];
for (let i = 0; i < 35; i++) {
  class Filler extends Schema {}
  Component(`DtFill${String(i).padStart(2, "0")}`)(Filler);
  fillers.push(Filler);
}

const posQuery = defineQuery([DtPos]);
const tagQuery = defineQuery([DtTag]);

const setup = (size = 64) => {
  const world = createWorld(size);
  posQuery(world);
  tagQuery(world);
  return world;
};

const spawn = (world: World, x = 1) => {
  const eid = addEntity(world);
  addComponent(world, DtPos, eid, { x });
  return eid;
};

// Removes `eid` and makes the next addEntity reuse it
const recycle = (world: World, eid: number) => {
  const filler = addEntity(world);
  removeEntity(world, filler);
  removeEntity(world, eid);
  const next = addEntity(world);
  expect(next).toBe(eid);
  return next;
};

describe("delta: component membership", () => {
  test("removeComponent reaches the replica", () => {
    const world = setup();
    const eid = spawn(world);
    const { replica, send } = link(world);
    send();
    removeComponent(world, DtPos, eid);
    send();
    expect(hasComponent(replica, DtPos, eid)).toBe(false);
    expectSame(replica, world);
  });

  test("removing a tag reaches the replica", () => {
    const world = setup();
    const eid = spawn(world);
    addComponent(world, DtTag, eid);
    const { replica, send } = link(world);
    send();
    removeComponent(world, DtTag, eid);
    send();
    expect(hasComponent(replica, DtTag, eid)).toBe(false);
    expectSame(replica, world);
  });

  test("disableComponent reaches the replica", () => {
    const world = setup();
    const eid = spawn(world);
    const { replica, send } = link(world);
    send();
    disableComponent(world, DtPos, eid);
    send();
    expect(hasComponent(replica, DtPos, eid)).toBe(false);
    expectSame(replica, world);
  });

  test("an id reused in a later frame with the same values has its component on the replica", () => {
    const world = setup();
    const eid = spawn(world, 5);
    const filler = addEntity(world);
    const { replica, send } = link(world);
    send();
    removeEntity(world, filler);
    removeEntity(world, eid);
    send();
    expect(addEntity(world)).toBe(eid);
    addComponent(world, DtPos, eid, { x: 5 });
    send();
    expect(hasComponent(replica, DtPos, eid)).toBe(true);
    expect(replica(DtPos, eid).x).toBe(5);
    expectSame(replica, world);
  });

  test("an id reused within one frame does not keep the old entity's components", () => {
    const world = setup();
    const eid = spawn(world);
    addComponent(world, DtTag, eid);
    addComponent(world, DtVec, eid, { v: [1, 2, 3], w: 4 });
    const { replica, send } = link(world);
    send();
    recycle(world, eid);
    addComponent(world, DtPos, eid, { x: 9 });
    send();
    expect(hasComponent(replica, DtTag, eid)).toBe(false);
    expect(hasComponent(replica, DtVec, eid)).toBe(false);
    expectSame(replica, world);
  });

  test("remove and re-add in one frame, with the same and with other values", () => {
    const world = setup();
    const eid = spawn(world, 3);
    const { send, replica } = link(world);
    send();
    removeComponent(world, DtPos, eid);
    addComponent(world, DtPos, eid, { x: 3 });
    send();
    expectSame(replica, world);
    removeComponent(world, DtPos, eid);
    addComponent(world, DtPos, eid, { x: 3, y: 8 });
    send();
    expectSame(replica, world);
  });

  test("a component re-added in a later frame has every column right on the replica", () => {
    const world = setup();
    const eid = spawn(world, 3);
    world(DtPos, eid).y = 11;
    const { send, replica } = link(world);
    send();
    removeComponent(world, DtPos, eid);
    send();
    addComponent(world, DtPos, eid, { x: 4, y: 11 });
    send();
    expect(show([replica(DtPos, eid).x, replica(DtPos, eid).y])).toBe("[4,11]");
    expectSame(replica, world);
  });

  test("re-adding with reset=false brings back the same values on both sides", () => {
    const world = setup();
    const eid = spawn(world, 3);
    addComponent(world, DtVec, eid, { v: [1, 2, 3], w: 4 });
    const { send, replica } = link(world);
    send();
    removeComponent(world, DtVec, eid);
    removeComponent(world, DtPos, eid);
    send();
    expectSame(replica, world);
    for (const w of [world, replica]) {
      addComponent(w, DtVec, eid, undefined, false);
      addComponent(w, DtPos, eid, undefined, false);
    }
    expectSame(replica, world);
  });

  test("a write through the accessor while the component is absent is replicated", () => {
    const world = setup();
    const eid = spawn(world, 3);
    const { send, replica } = link(world);
    send();
    removeComponent(world, DtPos, eid);
    world(DtPos, eid).x = 21;
    send();
    expectSame(replica, world);
    for (const w of [world, replica]) addComponent(w, DtPos, eid, undefined, false);
    expect(replica(DtPos, eid).x).toBe(21);
  });

  test("components past the first 31 (second mask generation)", () => {
    const world = setup();
    const eid = spawn(world);
    fillers.forEach((F) => addComponent(world, F as any, eid));
    const { send, replica } = link(world);
    send();
    expect(world.entityMasks.length).toBeGreaterThan(1);
    fillers.forEach((F, i) => i % 2 && removeComponent(world, F, eid));
    send();
    fillers.forEach((F, i) => expect(hasComponent(replica, F as any, eid)).toBe(i % 2 === 0));
    recycle(world, eid);
    addComponent(world, fillers[1] as any, eid);
    send();
    expectSame(replica, world);
  });

  test("removed entity with pending query removals", () => {
    const world = setup();
    const ids = [spawn(world), spawn(world), spawn(world), spawn(world)];
    const { send, replica } = link(world);
    send();
    removeEntity(world, ids[1]);
    removeComponent(world, DtPos, ids[2]);
    send();
    expectSame(replica, world);
    expect([...posQuery(replica)]).toEqual([...posQuery(world)]);
    expectSame(replica, world);
  });
});

describe("delta: values", () => {
  test.each([
    ["0 to -0 in a fixed array", (w: World, e: number) => (w(DtVec, e).v[1] = -0)],
    ["0 to -0 in a scalar", (w: World, e: number) => (w(DtVec, e).w = -0)],
    ["NaN in a fixed array", (w: World, e: number) => (w(DtVec, e).v[0] = NaN)],
    ["nested 0 to -0", (w: World, e: number) => (w(DtData, e).o = { a: -0, b: 1 })],
    ["object key order", (w: World, e: number) => (w(DtData, e).o = { b: 1, a: 0 })],
    ["a key set to undefined", (w: World, e: number) => (w(DtData, e).o = { a: 0, b: undefined })],
    ["value set to undefined", (w: World, e: number) => ((w(DtData, e) as any).o = undefined)],
    ["string set to undefined", (w: World, e: number) => ((w(DtData, e) as any).s = undefined)],
    ["number set to null", (w: World, e: number) => (w(DtData, e).n = null)],
    ["number set to undefined", (w: World, e: number) => ((w(DtData, e) as any).n = undefined)],
    ["non-Latin1 string", (w: World, e: number) => (w(DtData, e).s = "日本語 🎮")],
    ["long string", (w: World, e: number) => (w(DtData, e).s = "a".repeat(300))],
    ["-0 in a variable array", (w: World, e: number) => (w(DtData, e).list = [-0, 2])],
  ])("%s", (_name, change) => {
    const world = setup();
    const eid = spawn(world);
    addComponent(world, DtVec, eid);
    addComponent(world, DtData, eid, { s: "s", o: { a: 0, b: 1 }, n: 1, list: [0, 2] });
    const { send, replica } = link(world);
    send();
    expectSame(replica, world);
    change(world, eid);
    send();
    expectSame(replica, world);
  });

  test("Map and Set order changes", () => {
    const world = setup();
    const eid = spawn(world);
    const make = (keys: string[]) => ({ m: new Map(keys.map((k) => [k, 1])), s: new Set(keys) });
    addComponent(world, DtData, eid, { o: make(["a", "b"]) });
    const { send, replica } = link(world);
    send();
    expectSame(replica, world);
    world(DtData, eid).o = make(["b", "a"]);
    send();
    expectSame(replica, world);
  });

  test("a nested value edited in place", () => {
    const world = setup();
    const eid = spawn(world);
    addComponent(world, DtData, eid, { o: { deep: [{ n: 1 }] }, list: [1] });
    const { send, replica } = link(world);
    send();
    world(DtData, eid).o.deep[0].n = 2;
    world(DtData, eid).list.push(5);
    send();
    expectSame(replica, world);
    expect(replica(DtData, eid).o).not.toBe(world(DtData, eid).o);
  });

  test("an idle frame writes no entity data", () => {
    const world = setup();
    for (let i = 0; i < 10; i++) spawn(world, i);
    const { sync } = link(world);
    sync();
    sync();
    const idle = sync();
    world(DtPos, 3).x = 77;
    expect(sync()).toBeGreaterThan(idle);
    expect(sync()).toBe(idle);
  });
});

describe("delta: several serializers and reloaded worlds", () => {
  test("two serializers on one world both see every change", () => {
    const world = setup();
    const eid = spawn(world);
    const a = link(world);
    const b = link(world);
    a.send();
    b.send();
    world(DtPos, eid).x = 50;
    a.send();
    b.send();
    expect([a.replica(DtPos, eid).x, b.replica(DtPos, eid).x]).toEqual([50, 50]);
    expectSame(a.replica, world);
    expectSame(b.replica, world);
  });

  test("starting a second serializer does not lose the first one's pending changes", () => {
    const world = setup();
    const eid = spawn(world);
    const a = link(world);
    a.send();
    world(DtPos, eid).x = 60;
    removeComponent(world, DtPos, eid);
    const b = link(world);
    b.send();
    a.send();
    expectSame(a.replica, world);
    expectSame(b.replica, world);
  });

  test("serializers that send at different rates", () => {
    const world = setup();
    const ids = [spawn(world), spawn(world), spawn(world)];
    const fast = link(world);
    const slow = link(world);
    fast.send();
    slow.send();
    for (let f = 0; f < 12; f++) {
      world(DtPos, ids[f % 3]).x = f + 100;
      if (f === 5) removeEntity(world, ids[1]);
      if (f === 7) ids[1] = spawn(world, 1);
      if (f === 5) ids[1] = ids[0];
      fast.send();
      expectSame(fast.replica, world);
      if (f % 4 === 3) {
        slow.send();
        expectSame(slow.replica, world);
      }
    }
  });

  test("reset() starts over with a full payload and leaves other serializers alone", () => {
    const world = setup();
    const eid = spawn(world);
    const a = link(world);
    const b = createDeltaSerializer(world);
    a.send();
    b.serialize();
    world(DtPos, eid).x = 70;
    b.reset();
    a.send();
    expectSame(a.replica, world);
    const full = b.serialize();
    expect(new DataView(full).getUint8(2)).toBe(0);
    expectSame(deserializeWorld(full, createWorld(64)), world);
  });

  test("loading a snapshot into a tracked world is replicated by the next delta", () => {
    const world = setup();
    const eid = spawn(world, 1);
    addComponent(world, DtData, eid, { s: "old", o: { a: 1 } });
    const saved = serializeWorld(SerialMode.BINARY, world);
    const a = link(world);
    a.send();
    world(DtPos, eid).x = 2;
    removeComponent(world, DtData, eid);
    spawn(world, 3);
    a.send();
    expectSame(a.replica, world);
    deserializeWorld(saved, world);
    a.send();
    expect(hasComponent(a.replica, DtData, eid)).toBe(true);
    expect(a.replica(DtPos, eid).x).toBe(1);
    expectSame(a.replica, world);
  });

  test("a JSON snapshot loaded into a tracked world is replicated by the next delta", () => {
    const world = setup();
    const eid = spawn(world, 1);
    const saved = serializeWorld(SerialMode.JSON, world);
    const a = link(world);
    a.send();
    world(DtPos, eid).x = 2;
    a.send();
    deserializeWorld(saved, world);
    a.send();
    expect(a.replica(DtPos, eid).x).toBe(1);
    expectSame(a.replica, world);
  });

  test("a replica can relay deltas onwards", () => {
    const world = setup();
    const eid = spawn(world, 1);
    addComponent(world, DtVec, eid, { v: [1, 2, 3] });
    const first = link(world);
    first.send();
    const second = link(first.replica);
    second.send();
    expectSame(second.replica, world);
    world(DtPos, eid).x = 5;
    world(DtVec, eid).v[2] = 9;
    first.send();
    second.send();
    expect(second.replica(DtPos, eid).x).toBe(5);
    removeComponent(world, DtVec, eid);
    const other = spawn(world, 8);
    first.send();
    second.send();
    expect(hasComponent(second.replica, DtVec, eid)).toBe(false);
    expect(hasComponent(second.replica, DtPos, other)).toBe(true);
    expectSame(second.replica, world);
  });

  test("a joiner from a full snapshot equals a replica fed by deltas", () => {
    const world = setup();
    const ids = [spawn(world), spawn(world), spawn(world)];
    const a = link(world);
    a.send();
    removeEntity(world, ids[0]);
    removeComponent(world, DtPos, ids[1]);
    a.send();
    expect(dump(join(world))).toEqual(dump(a.replica));
  });

  test("a payload for a larger world than the replica currently has", () => {
    const big = setup(64);
    const small = setup(8);
    const replica = createWorld(64);
    join(small, "binary", replica);
    expect(replica.size).toBe(8);
    const ids = Array.from({ length: 40 }, () => spawn(big));
    const serializer = createDeltaSerializer(big);
    serializer.serialize();
    removeEntity(big, ids[2]);
    const late = spawn(big, 4);
    addComponent(big, DtTag, 39);
    applyDelta(serializer.serialize(), replica);
    expect(hasComponent(replica, DtTag, 39)).toBe(true);
    expect(hasComponent(replica, DtPos, late)).toBe(true);
  });

  test("hundreds of changes in one frame", () => {
    const world = setup(1000);
    const { sync, replica } = link(world);
    sync();
    const ids = Array.from({ length: 500 }, (_, i) => spawn(world, i));
    sync();
    for (const eid of ids) {
      world(DtPos, eid).x += 1000;
      if (eid % 2) addComponent(world, DtTag, eid);
    }
    sync();
    expect(ids.map((eid) => replica(DtPos, eid).x)).toEqual(ids.map((_, i) => i + 1000));
    expect(ids.map((eid) => hasComponent(replica, DtTag, eid))).toEqual(ids.map((eid) => eid % 2 === 1));
  });
});
