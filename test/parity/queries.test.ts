// Which queries an entity is in after a component was added or removed.
import { afterEach, expect, test } from "vitest";
import { Component, type } from "../../src/Decorators";
import { defineQuery } from "../../src/Query";
import { Schema } from "../../src/Schema";
import { System, SystemImpl } from "../../src/System";
import type { World } from "../../src/Types";
import { addComponent, addEntity, createWorld, removeComponent } from "../../src/World";

@Component()
class QmA extends Schema {}

@Component()
class QmB extends Schema {}

@Component()
class QmLong extends Schema {
  @type(["float32", 40])
  values: number[];
}

@Component()
class QmShort extends Schema {
  @type(["float32", 4])
  values: number[];
}

// Puts QmZLast in the second mask generation
const fillers = Array.from({ length: 32 }, (_, i) => {
  class Filler extends Schema {}
  Component(`QmFill${i}`)(Filler);
  return Filler;
});

@Component()
class QmZLast extends Schema {}

// Two components with one name
class First extends Schema {}
Component("QmSame")(First);
class Second extends Schema {}
Component("QmSame")(Second);

let onInit: ((world: World, eid: number) => void) | null = null;

@System(QmA)
class QmASystem extends SystemImpl {
  init = (world: World, eid: number) => onInit?.(world, eid);
}

@System(QmA, QmB)
class QmABSystem extends SystemImpl {
  init = (world: World, eid: number) => onInit?.(world, eid);
}

const queryA = defineQuery([QmA]);
const queryAB = defineQuery([QmA, QmB]);
const queryALast = defineQuery([QmA, QmZLast]);
const all = { components: [QmA, QmB, QmLong, QmShort, ...fillers, QmZLast], systems: [QmASystem, QmABSystem] };

afterEach(() => {
  onInit = null;
});

test("a query over two mask generations needs the components of both", () => {
  // Without systems, whose hooks would make addComponent check every query in full
  const world = createWorld(20, { ...all, systems: [] });
  const [a, b] = [addEntity(world), addEntity(world)];
  queryALast(world);
  addComponent(world, QmA, a);
  addComponent(world, QmZLast, b);
  expect([...queryALast(world)]).toEqual([]);
  addComponent(world, QmZLast, a);
  addComponent(world, QmA, b);
  expect([...queryALast(world)]).toEqual([a, b]);
  removeComponent(world, QmA, a);
  removeComponent(world, QmZLast, b);
  expect([...queryALast(world)]).toEqual([]);
});

test("an init hook that removes the component again keeps the entity out of the other queries", () => {
  const world = createWorld(20, all);
  const eid = addEntity(world);
  addComponent(world, QmB, eid);
  onInit = (w, e) => removeComponent(w, QmA, e);
  addComponent(world, QmA, eid);
  expect([...queryA(world)]).toEqual([]);
  expect([...queryAB(world)]).toEqual([]);
});

test("a component registered later under the same name does not end a match", () => {
  // First is the last of the first mask generation, Second starts the next
  const world = createWorld(20, { components: [First, ...fillers.slice(0, 30)], systems: [] });
  const query = defineQuery([First]);
  const eid = addEntity(world);
  addComponent(world, First, eid);
  query(world);
  addComponent(world, Second, eid);
  expect(world.componentMap.get(First)!.generationId).toBe(0);
  expect(world.componentMap.get(Second)!.generationId).toBe(1);
  expect([...query(world)]).toEqual([eid]);
});

test("a pending removal of an entity that is not in the query is dropped", () => {
  const world = createWorld(20, all);
  const eid = addEntity(world);
  queryAB(world);
  const query = world.queryMap.get("QmA|QmB")!;
  query.toRemove.add(eid);
  addComponent(world, QmB, eid);
  expect([...query.toRemove.dense]).toEqual([]);
});

test("long arrays are reset as well", () => {
  const world = createWorld(20, all);
  const [eid, after] = [addEntity(world), addEntity(world)];
  const values = Array.from({ length: 40 }, (_, i) => i + 1);
  addComponent(world, QmLong, eid, { values });
  addComponent(world, QmLong, after, { values });
  removeComponent(world, QmLong, eid);
  addComponent(world, QmLong, eid);
  expect([...world(QmLong, eid).values]).toEqual(new Array(40).fill(0));
  expect([...world(QmLong, after).values]).toEqual(values);
});

test("a short array keeps to its own entity and leaves the rest at zero", () => {
  const world = createWorld(20, all);
  const [before, eid, after] = [addEntity(world), addEntity(world), addEntity(world)];
  const full = Array.from({ length: 4 }, (_, i) => i + 1);
  for (const id of [before, eid, after]) addComponent(world, QmShort, id, { values: full });
  removeComponent(world, QmShort, eid);
  addComponent(world, QmShort, eid, { values: [9, 8] });
  expect([before, eid, after].map((id) => [...world(QmShort, id).values])).toEqual([full, [9, 8, 0, 0], full]);
  removeComponent(world, QmShort, eid);
  addComponent(world, QmShort, eid);
  expect([before, eid, after].map((id) => [...world(QmShort, id).values])).toEqual([full, [0, 0, 0, 0], full]);
});

test("an array longer than its column is refused", () => {
  const world = createWorld(20, all);
  const [eid, after] = [addEntity(world), addEntity(world)];
  addComponent(world, QmShort, after, { values: [1, 2, 3, 4] });
  expect(() => addComponent(world, QmShort, eid, { values: [1, 2, 3, 4, 5] })).toThrow();
  expect([...world(QmShort, after).values]).toEqual([1, 2, 3, 4]);
});
