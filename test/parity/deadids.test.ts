// disableComponent leaves an entity in its queries, removeEntity must still take it out of all of them.
import { afterEach, describe, expect, test } from "vitest";
import { Component, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import { System, SystemImpl } from "../../src/System";
import type { World } from "../../src/Types";
import {
  addComponent,
  addEntity,
  createWorld,
  disableComponent,
  entityExists,
  hasComponent,
  removeComponent,
  removeEntity,
  stepWorld,
} from "../../src/World";
import { dump, expectSame, join, link, SNAPSHOT_MODES } from "./helpers";

@Component()
class DdA extends Schema {
  @type("number")
  x: number;
}

@Component()
class DdB extends Schema {}

@Component()
class DdC extends Schema {}

// Puts DdLast in the second mask generation
for (let i = 0; i < 32; i++) Component(`DdFill${i}`)(class extends Schema {});

@Component("DdZLast")
class DdLast extends Schema {}

const log: string[] = [];
let onCleanup: ((world: World, eid: number) => void) | null = null;

@System(DdA)
class DdSysA extends SystemImpl {
  run(world: World, eid: number) {
    addComponent(world, DdC, eid);
  }
  cleanup(world: World, eid: number) {
    log.push(`A${eid}`);
    onCleanup?.(world, eid);
  }
}
void DdSysA;

@System(DdB)
class DdSysB extends SystemImpl {
  cleanup(_world: World, eid: number) {
    log.push(`B${eid}`);
  }
}
void DdSysB;

@System(DdA, DdB)
class DdSysAB extends SystemImpl {
  cleanup(_world: World, eid: number) {
    log.push(`AB${eid}`);
  }
}
void DdSysAB;

const qA = defineQuery([DdA]);
const qC = defineQuery([DdC]);
const qLast = defineQuery([DdLast]);

afterEach(() => {
  log.length = 0;
  onCleanup = null;
});

// Three entities in DdA, the middle one disabled
const disabled = () => {
  const world = createWorld(64);
  const eids = Array.from({ length: 3 }, () => addEntity(world));
  for (const eid of eids) addComponent(world, DdA, eid, { x: eid });
  disableComponent(world, DdA, eids[1]);
  return { world, eids };
};

const deadIds = (world: World) => {
  const dead: string[] = [];
  world.queryMap.forEach((q) => {
    for (const eid of q.dense) {
      if (!q.toRemove.has(eid) && !entityExists(world, eid)) dead.push(`${q.queryKey}:${eid}`);
    }
  });
  return dead;
};

describe("removing an entity with a disabled component", () => {
  test("takes it out of the component's query", () => {
    const { world, eids } = disabled();
    removeEntity(world, eids[1]);
    expect([...qA(world)]).toEqual([eids[0], eids[2]]);
    expect(qA.has(world, eids[1])).toBe(false);
  });

  test("is deferred like any other removal", () => {
    const { world, eids } = disabled();
    qA(world);
    removeEntity(world, eids[1]);
    const query = world.queryMap.get("DdA")!;
    expect([...query.dense]).toEqual(eids);
    expect([...query.toRemove.dense]).toEqual([eids[1]]);
    expect(qA.peek(world)).toEqual([eids[0], eids[2]]);
  });

  test("a system can change every entity it is given", () => {
    const { world, eids } = disabled();
    removeEntity(world, eids[1]);
    expect(() => stepWorld(world)).not.toThrow();
    expect([...qC(world)]).toEqual([eids[0], eids[2]]);
  });

  test("a new entity that reuses the id is not in the query", () => {
    const { world, eids } = disabled();
    qA(world);
    // ids are only reused once enough are free
    removeEntity(world, addEntity(world));
    removeEntity(world, eids[1]);
    expect(addEntity(world)).toBe(eids[1]);
    expect(hasComponent(world, DdA, eids[1])).toBe(false);
    expect([...qA(world)]).toEqual([eids[0], eids[2]]);
  });

  test("runs cleanup hooks once, in the usual order", () => {
    const usual = (() => {
      const world = createWorld(64);
      const eid = addEntity(world);
      addComponent(world, DdA, eid);
      addComponent(world, DdB, eid);
      removeEntity(world, eid);
      return log.splice(0);
    })();
    expect(usual.length).toBe(3);
    for (const parts of [[DdA], [DdB], [DdA, DdB]]) {
      const world = createWorld(64);
      const eid = addEntity(world);
      addComponent(world, DdA, eid);
      addComponent(world, DdB, eid);
      for (const part of parts) disableComponent(world, part, eid);
      expect(log).toEqual([]);
      removeEntity(world, eid);
      expect(log.splice(0)).toEqual(usual);
      expect(deadIds(world)).toEqual([]);
    }
  });

  test("a component past the first 31", () => {
    const world = createWorld(64);
    const eid = addEntity(world);
    addComponent(world, DdLast, eid);
    expect(world.componentMap.get(DdLast)!.generationId).toBeGreaterThan(0);
    qLast(world);
    disableComponent(world, DdLast, eid);
    removeEntity(world, eid);
    expect([...qLast(world)]).toEqual([]);
  });

  test("a component that was disabled and then removed", () => {
    const { world, eids } = disabled();
    removeComponent(world, DdA, eids[1]);
    removeEntity(world, eids[1]);
    expect([...qA(world)]).toEqual([eids[0], eids[2]]);
  });

  test("a component that a cleanup hook adds and disables", () => {
    const world = createWorld(64);
    qC(world);
    const eid = addEntity(world);
    addComponent(world, DdA, eid);
    onCleanup = (w, e) => {
      onCleanup = null;
      addComponent(w, DdC, e);
      disableComponent(w, DdC, e);
    };
    removeEntity(world, eid);
    expect(entityExists(world, eid)).toBe(false);
    expect([...qC(world)]).toEqual([]);
  });
});

describe("peers", () => {
  test.each(SNAPSHOT_MODES)("one that joined (%s) after the disable does the same", (mode) => {
    const { world, eids } = disabled();
    const joiner = join(world, mode);
    const run = (w: World) => {
      removeEntity(w, eids[1]);
      return { log: log.splice(0), order: [...qA(w)], state: dump(w) };
    };
    const host = run(world);
    expect(host.order).toEqual([eids[0], eids[2]]);
    expect(run(joiner)).toEqual(host);
    stepWorld(world);
    stepWorld(joiner);
    expectSame(joiner, world);
  });

  test("a replica that takes over after the disable came in a delta does the same", () => {
    const world = createWorld(64);
    const eids = Array.from({ length: 3 }, () => addEntity(world));
    for (const eid of eids) addComponent(world, DdA, eid, { x: eid });
    const { replica, sync } = link(world);
    sync();
    disableComponent(world, DdA, eids[1]);
    sync();
    removeEntity(world, eids[1]);
    removeEntity(replica, eids[1]);
    expect([...qA(replica)]).toEqual([eids[0], eids[2]]);
    expect([...qA(world)]).toEqual([eids[0], eids[2]]);
    expectSame(replica, world);
  });
});

describe("unchanged", () => {
  test("disabling alone keeps the entity in its queries, and runs no hooks", () => {
    const { world, eids } = disabled();
    expect([...qA(world)]).toEqual(eids);
    expect(hasComponent(world, DdA, eids[1])).toBe(false);
    addComponent(world, DdA, eids[1], { x: 7 });
    expect([...qA(world)]).toEqual(eids);
    expect(log).toEqual([]);
  });
});
