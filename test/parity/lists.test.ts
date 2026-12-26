import { describe, expect, test } from "vitest";
import { Component, defaultValue, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import type { World } from "../../src/Types";
import { SerialMode } from "../../src/Types";
import { addComponent, addEntity, createWorld, removeComponent, removeEntity } from "../../src/World";
import { createDeltaSerializer, serializeWorld, serializeWorldView } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
import { dump, expectSame, join, link, SNAPSHOT_MODES } from "./helpers";

@Component()
class LiA extends Schema {
  @type("number")
  @defaultValue(0)
  x: number;

  @type("object")
  o: any;
}

@Component()
class LiB extends Schema {
  @type(["float32", 2])
  v: Float32Array;
}

@Component()
class LiLate extends Schema {}

const both = defineQuery([LiA, LiB]);
const onlyA = defineQuery([LiA]);
const late = defineQuery([LiB]);

const spawn = (world: World) => {
  const eid = addEntity(world);
  addComponent(world, LiA, eid);
  addComponent(world, LiB, eid);
  return eid;
};

const filled = (count: number, size = count + 50) => {
  const world = createWorld(size, { components: [LiA, LiB], systems: [] });
  both(world);
  onlyA(world);
  for (let i = 0; i < count; i++) spawn(world);
  return world;
};

const target = (world: World) => createWorld(world.size, { components: [LiA, LiB], systems: [] });

describe("entity and query lists in deltas", () => {
  test("an idle delta does not grow with the world", () => {
    const sizes = [100, 60000, 70000].map((count) => {
      const world = filled(count);
      const { sync, send } = link(world, target(world));
      send();
      send();
      return count > 100 ? send() : sync();
    });
    expect(Math.max(...sizes)).toBeLessThan(100);
  });

  test.each([5000, 70000])("a spawn and a removal among %i entities cost a few bytes", (count) => {
    const world = filled(count);
    const { sync, send } = link(world, target(world));
    send();
    send();
    spawn(world);
    removeEntity(world, 40);
    expect(send()).toBeLessThan(200);
    onlyA(world);
    expect(sync()).toBeLessThan(200);
  });

  test("lists that grow, shrink, empty and get sorted", () => {
    const world = filled(30, 200);
    const { sync } = link(world, target(world));
    sync();
    sync();
    both(world).sort((a, b) => b - a);
    sync();
    for (let i = 0; i < 40; i++) spawn(world);
    sync();
    for (let i = 0; i < 70; i += 2) removeEntity(world, i);
    sync();
    both(world);
    sync();
    for (const eid of [...world.entitySparseSet.dense]) removeEntity(world, eid);
    sync();
    both(world);
    sync();
    spawn(world);
    sync();
  });

  test("a query and a component that appear between deltas", () => {
    const world = filled(5);
    const { sync, send, replica } = link(
      world,
      createWorld(world.size, { components: [LiA, LiB, LiLate], systems: [] }),
    );
    const queries = (w: World) => dump(w).filter((line) => line.startsWith("query"));
    send();
    send();
    late(world);
    send();
    expect(queries(replica)).toEqual(queries(world));
    spawn(world);
    send();
    expect(queries(replica)).toEqual(queries(world));
    // Only now do both have the same components
    addComponent(world, LiLate, 1);
    sync();
    removeEntity(world, 1);
    sync();
  });

  test("a world that loads a snapshot between deltas", () => {
    const world = filled(20);
    const { sync } = link(world, target(world));
    sync();
    sync();
    const other = filled(9, 30);
    removeEntity(other, 3);
    deserializeWorld(serializeWorld(SerialMode.BINARY, other), world);
    sync();
    spawn(world);
    sync();
  });

  test("a replica that changes its own lists between deltas", () => {
    const world = filled(10);
    const { sync, replica } = link(world, target(world));
    sync();
    sync();
    removeEntity(world, 2);
    removeEntity(world, 5);
    sync();
    // Reading a query commits its removals
    both(replica);
    sync();
    onlyA(replica).sort((a, b) => b - a);
    replica.removed.pop();
    spawn(world);
    sync();
    both(world);
    sync();
  });

  test("the same delta applied twice", () => {
    const world = filled(10);
    const { serializer, sync, replica } = link(world, target(world));
    sync();
    sync();
    removeEntity(world, 2);
    spawn(world);
    const delta = serializer.serialize();
    applyDelta(delta, replica);
    applyDelta(delta, replica);
    expectSame(replica, world);
    spawn(world);
    sync();
  });

  test.each([0, 1, 3])("a skipped delta is reported (after %i deltas)", (before) => {
    const world = filled(10);
    const { serializer, sync, replica } = link(world, target(world));
    sync();
    for (let i = 0; i < before; i++) sync();
    // The skipped one has whole lists
    if (before) join(world, "binary", target(world));
    spawn(world);
    serializer.serialize();
    spawn(world);
    const delta = serializer.serialize();
    const frame = replica.entitySparseSet.dense.slice();
    expect(() => applyDelta(delta, replica)).toThrow("was one skipped?");
    expect([...replica.entitySparseSet.dense]).toEqual(frame);
  });

  test("a delta that is retried after it failed", () => {
    const world = filled(10);
    const { serializer, sync, replica } = link(world, target(world));
    sync();
    sync();
    let fails = true;
    world(LiA, 1).o = {
      toJSON() {
        if (fails) throw new Error("not now");
        return "ok";
      },
    };
    spawn(world);
    removeEntity(world, 4);
    expect(() => serializer.serialize()).toThrow("not now");
    fails = false;
    spawn(world);
    applyDelta(serializer.serialize(), replica);
    expect([...replica.entitySparseSet.dense]).toEqual([...world.entitySparseSet.dense]);
    expect(replica(LiA, 1).o).toBe("ok");
    world(LiA, 1).o = null;
    sync();
  });
});

describe("a peer that joins from a snapshot and follows running deltas", () => {
  test.each([...SNAPSHOT_MODES, "view"] as const)(
    "lists that changed and changed back around a %s snapshot",
    (mode) => {
      const world = filled(10);
      const { serializer, sync } = link(world, target(world));
      sync();
      sync();
      const eid = spawn(world);
      const peer =
        mode === "view" ? deserializeWorld(serializeWorldView(world), target(world)) : join(world, mode, target(world));
      removeEntity(world, eid);
      both(world);
      for (let i = 0; i < 3; i++) {
        applyDelta(serializer.serialize(), peer);
        expectSame(peer, world);
        spawn(world);
      }
    },
  );

  test.each(SNAPSHOT_MODES)("values that changed and changed back around a %s snapshot", (mode) => {
    const world = filled(10);
    const shared = { hp: 1 };
    world(LiA, 3).o = shared;
    world(LiA, 4).o = [shared];
    world(LiA, 5).o = [[shared]];
    const { serializer, sync } = link(world, target(world));
    sync();
    sync();
    world(LiA, 1).x = 5;
    world(LiB, 1).v[0] = 5;
    world(LiA, 2).o = "x";
    world(LiA, 3).o.hp = 2;
    removeComponent(world, LiB, 6);
    const peer = join(world, mode, target(world));
    world(LiA, 1).x = 0;
    world(LiB, 1).v[0] = 0;
    world(LiA, 2).o = undefined;
    world(LiA, 3).o.hp = 1;
    addComponent(world, LiB, 6);
    applyDelta(serializer.serialize(), peer);
    expectSame(peer, world);
    world(LiA, 5).o[0][0].hp = 7;
    applyDelta(serializer.serialize(), peer);
    expectSame(peer, world);
  });

  test("a snapshot between two loads", () => {
    const world = filled(10);
    const { serializer, sync } = link(world, target(world));
    world(LiA, 1).o = { hp: 1 };
    sync();
    const before = serializeWorld(SerialMode.BINARY, world);
    const other = target(world);
    deserializeWorld(before, other);
    other(LiA, 1).o = { hp: 2 };
    other(LiA, 2).o = { hp: 3 };
    deserializeWorld(serializeWorld(SerialMode.BINARY, other), world);
    const peer = join(world, "binary", target(world));
    deserializeWorld(before, world);
    applyDelta(serializer.serialize(), peer);
    expectSame(peer, world);
  });

  test("a snapshot while a serializer has more pending changes than ids", () => {
    const world = filled(10, 20);
    const { serializer, sync } = link(world, target(world));
    sync();
    const second = createDeltaSerializer(world);
    second.serialize();
    for (let n = 0; n < 5; n++) {
      for (let i = 0; i < 10; i++) world(LiA, i).o = { n };
      second.serialize();
    }
    const peer = join(world, "binary", target(world));
    for (let i = 0; i < 10; i++) world(LiA, i).o = undefined;
    applyDelta(serializer.serialize(), peer);
    expectSame(peer, world);
  });

  test("the first payload of another serializer", () => {
    const world = filled(10);
    const { serializer, sync } = link(world, target(world));
    sync();
    sync();
    spawn(world);
    world(LiA, 1).x = 5;
    const second = createDeltaSerializer(world);
    const peer = deserializeWorld(second.serialize(), target(world));
    world(LiA, 1).x = 0;
    removeEntity(world, 2);
    applyDelta(serializer.serialize(), peer);
    expectSame(peer, world);
    spawn(world);
    applyDelta(serializer.serialize(), peer);
    expectSame(peer, world);
  });
});
