// Drawing, UI reads, profiling and the locale must not change the simulation
import { afterEach, describe, expect, test, vi } from "vitest";
import { Component, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import { DrawSystemImpl, System, SystemImpl } from "../../src/System";
import type { ReadOnlyWorld, World } from "../../src/Types";
import {
  addComponent,
  addEntity,
  clearWorldTiming,
  createWorld,
  removeComponent,
  removeEntity,
  stepWorld,
  stepWorldDraw,
  stepWorldTiming,
} from "../../src/World";
import { createDeltaSerializer } from "../../src/Serialize";
import { dump, expectSame, join } from "./helpers";

@Component()
class OrA extends Schema {
  @type("number")
  x: number;
}

@Component()
class OrB extends Schema {}

@Component()
class OrLate extends Schema {}

const qA = defineQuery([OrA]);
const qLate = defineQuery([OrA, OrLate]);

let onDraw: ((world: World) => void) | null = null;
const drawn: number[][] = [];

@System(OrA)
class OrDraw extends DrawSystemImpl<ReadOnlyWorld> {
  static runEmpty = true;
  runAll(world: ReadOnlyWorld) {
    drawn.push([...this.query(world)]);
    onDraw?.(world);
  }
}

const drawRun: number[] = [];
@System(OrB)
class OrDrawEach extends DrawSystemImpl<ReadOnlyWorld> {
  run(_world: ReadOnlyWorld, eid: number) {
    drawRun.push(eid);
  }
}

let onEmpty: ((world: World) => void) | null = null;
@System(OrB)
class OrEmpty extends SystemImpl {
  static runEmpty = true;
  runAll(world: World) {
    onEmpty?.(world);
  }
}

afterEach(() => {
  onDraw = onEmpty = null;
  drawn.length = drawRun.length = 0;
});

// Entities 0..4 in OrA and OrB, two of them pending removal
const pending = () => {
  const world = createWorld(100);
  for (let i = 0; i < 5; i++) {
    const eid = addEntity(world);
    addComponent(world, OrA, eid, { x: i });
    addComponent(world, OrB, eid);
  }
  removeComponent(world, OrA, 0);
  removeComponent(world, OrB, 0);
  removeEntity(world, 2);
  return world;
};

// Iteration order after re-adding id 0
const finish = (world: World) => {
  addComponent(world, OrA, 0, { x: 9 });
  addComponent(world, OrB, 0);
  return [...qA(world)];
};

describe("drawing", () => {
  test("does not commit pending removals", () => {
    const world = pending();
    const before = dump(world);
    stepWorldDraw(world as ReadOnlyWorld);
    expect(dump(world)).toEqual(before);
    expect(finish(world)).toEqual(finish(pending()));
  });

  test("draw systems still see the committed members, in committed order", () => {
    const world = pending();
    stepWorldDraw(world as ReadOnlyWorld);
    const committed = pending();
    const expected = [...qA(committed)];
    expect(expected.length).toBe(3);
    expect(drawn).toEqual([expected]);
    expect(drawRun).toEqual([...expected]);
  });

  test("calling a draw system's runAll directly does not commit either", () => {
    const world = pending();
    const before = dump(world);
    world.drawSystems.forEach((s) => s.runAll(world));
    expect(dump(world)).toEqual(before);
  });

  test("sorting the query result while drawing does not reorder the simulation", () => {
    onDraw = (w) => qA(w).sort((a, b) => b - a);
    const world = pending();
    const before = dump(world);
    stepWorldDraw(world as ReadOnlyWorld);
    expect(dump(world)).toEqual(before);
    const clean = createWorld(100);
    for (let i = 0; i < 5; i++) addComponent(clean, OrA, addEntity(clean), { x: i });
    stepWorldDraw(clean as ReadOnlyWorld);
    expect([...qA(clean)]).toEqual([0, 1, 2, 3, 4]);
  });

  test("a query first used while drawing does not exist for the simulation", () => {
    const seen: number[][] = [];
    onDraw = (w) => seen.push([...qLate(w)]);
    const run = (draw: boolean) => {
      const world = createWorld(100);
      for (let i = 0; i < 4; i++) {
        const eid = addEntity(world);
        addComponent(world, OrA, eid, { x: i });
        addComponent(world, OrLate, eid);
      }
      if (draw) stepWorldDraw(world as ReadOnlyWorld);
      removeComponent(world, OrLate, 0);
      if (draw) stepWorldDraw(world as ReadOnlyWorld);
      addComponent(world, OrLate, 0);
      if (draw) stepWorldDraw(world as ReadOnlyWorld);
      return { state: dump(world), order: [...qLate(world)] };
    };
    const plain = run(false);
    expect(run(true)).toEqual(plain);
    expect(seen).toEqual([
      [0, 1, 2, 3],
      [1, 2, 3],
      [0, 1, 2, 3],
    ]);
  });

  test("a query first used while drawing is not part of snapshots", () => {
    onDraw = (w) => void qLate(w);
    const world = pending();
    stepWorldDraw(world as ReadOnlyWorld);
    const clone = join(world);
    expectSame(clone, world);
    expect(clone.queryMap.has("OrA|OrLate")).toBe(false);
  });

  test("has() while drawing agrees with the committed members and creates nothing", () => {
    const seen: boolean[][] = [];
    onDraw = (w) => {
      seen.push([0, 1, 2, 3, 4].map((eid) => qA.has(w, eid)));
      seen.push([0, 1].map((eid) => qLate.has(w, eid)));
    };
    const world = pending();
    addComponent(world, OrLate, 1);
    const before = dump(world);
    stepWorldDraw(world as ReadOnlyWorld);
    expect(seen).toEqual([
      [false, true, false, true, true],
      [false, true],
    ]);
    expect(dump(world)).toEqual(before);
  });

  test("a step started by a draw system is an ordinary step", () => {
    const run = (step: (world: World) => void) => {
      const world = pending();
      const orders: number[][] = [];
      onEmpty = (w) => orders.push([...qA(w)], [...qLate(w)]);
      step(world);
      return { orders, state: dump(world), order: finish(world) };
    };
    const plain = run((world) => stepWorld(world));
    const nested = run((world) => {
      onDraw = (w) => stepWorld(w);
      stepWorldDraw(world as ReadOnlyWorld);
    });
    expect(nested).toEqual(plain);
  });

  test("a throwing draw system does not leave the world in drawing mode", () => {
    onDraw = () => {
      throw new Error("draw failed");
    };
    const world = pending();
    expect(() => stepWorldDraw(world as ReadOnlyWorld)).toThrow("draw failed");
    qA(world);
    expect(world.dirtyQueries.size).toBe(0);
  });
});

describe("query.peek", () => {
  test("returns what query(world) would, without committing", () => {
    const world = pending();
    const before = dump(world);
    const seen = [...qA.peek(world)];
    expect(dump(world)).toEqual(before);
    expect(seen).toEqual([...qA(world)]);
  });

  test("a query the simulation never created", () => {
    const world = pending();
    const before = dump(world);
    addComponent(world, OrLate, 3);
    const members = [...qLate.peek(world)];
    expect(members).toEqual([3]);
    removeComponent(world, OrLate, 3);
    expect([...qLate.peek(world)]).toEqual([]);
    expect(dump(world)).toEqual(before);
    expect(world.queryMap.has("OrA|OrLate")).toBe(false);
  });

  test("the result is the caller's own array", () => {
    const world = pending();
    (qA.peek(world) as number[]).length = 0;
    expect(qA(world).length).toBe(3);
    (qA.peek(world) as number[]).length = 0;
    expect(qA(world).length).toBe(3);
  });

  test("matches a commit for many random removal patterns", () => {
    let seed = 1;
    const rnd = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
    for (let round = 0; round < 200; round++) {
      const world = createWorld(64);
      for (let i = 0; i < 20; i++) addComponent(world, OrA, addEntity(world), { x: i });
      for (let i = rnd(20); i > 0; i--) {
        const eid = rnd(20);
        if (rnd(3)) removeComponent(world, OrA, eid);
        else addComponent(world, OrA, eid);
      }
      const peeked = [...qA.peek(world)];
      expect(peeked).toEqual([...qA(world)]);
    }
  });
});

test("profiling with stepWorldTiming runs the simulation exactly like stepWorld", () => {
  const run = (step: (w: World) => void) => {
    const seen: string[][] = [];
    onEmpty = (w) => {
      seen.push(dump(w));
      if (w.frame === 1) finish(w);
    };
    const world = pending();
    step(world);
    removeComponent(world, OrA, 4);
    step(world);
    clearWorldTiming(world);
    return { seen, state: dump(world) };
  };
  expect(run(stepWorldTiming)).toEqual(run(stepWorld));
});

test("a delta serializer running on one peer only does not change its simulation", () => {
  const plain = pending();
  const tracked = pending();
  const serializer = createDeltaSerializer(tracked);
  serializer.serialize();
  expect(finish(tracked)).toEqual(finish(plain));
  serializer.serialize();
  expect(dump(tracked)).toEqual(dump(plain));
});

describe("peers with different locales", () => {
  // Names that sort differently per locale
  const NAMES = ["LcCzech", "LcChat", "LcHotel", "LcZebra", "LcÄpple", "Lcapple", "Lc_first", "LcApple"];

  // Loads a private copy of the library with localeCompare fixed to `locale`
  const peer = async (locale: string) => {
    const original = String.prototype.localeCompare;
    const spy = vi.spyOn(String.prototype, "localeCompare").mockImplementation(function (this: string, other: string) {
      return original.call(this, other, locale);
    });
    vi.resetModules();
    try {
      const lib = await import("../../src/index");
      const order: string[] = [];
      const classes = NAMES.map((name) => {
        class C extends lib.Schema {}
        lib.Component(name)(C as any);
        return C as any;
      });
      const log = (label: string) => {
        class S extends lib.SystemImpl<any> {
          init() {
            order.push(`init ${label}`);
          }
          cleanup() {
            order.push(`cleanup ${label}`);
          }
          runAll() {
            order.push(`run ${label}`);
          }
        }
        return S;
      };
      classes.forEach((C, i) => {
        lib.System(C)(log(NAMES[i]));
        if (i) lib.System(classes[0], C)(log(`${NAMES[0]}+${NAMES[i]}`));
      });
      const world = lib.createWorld(10);
      const eid = lib.addEntity(world);
      classes.forEach((C) => lib.addComponent(world, C, eid));
      lib.stepWorld(world);
      const components = Array.from(world.componentMap.values(), (c: any) => `${c.type}:${c.bitflag}`);
      const queries = Array.from(world.componentMap.values(), (c: any) => c.queries.map((q: any) => q.queryKey));
      lib.removeEntity(world, eid);
      return { components, queries, order, bytes: lib.serializeWorld(lib.SerialMode.BASE64, world) };
    } finally {
      spy.mockRestore();
      vi.resetModules();
    }
  };

  test("agree on component bits, query order, system order and snapshot bytes", async () => {
    const en = await peer("en");
    const cs = await peer("cs");
    const sv = await peer("sv");
    expect(cs.components).toEqual(en.components);
    expect(sv.components).toEqual(en.components);
    expect(cs.queries).toEqual(en.queries);
    expect(sv.queries).toEqual(en.queries);
    expect(cs.order).toEqual(en.order);
    expect(sv.order).toEqual(en.order);
    expect(cs.bytes).toBe(en.bytes);
    expect(sv.bytes).toBe(en.bytes);
  });

  test("order is by UTF-16 code unit", async () => {
    const { components } = await peer("en");
    expect(components.map((c) => c.split(":")[0])).toEqual([...NAMES].sort());
  });
});
