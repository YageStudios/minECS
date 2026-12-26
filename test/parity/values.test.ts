// Strings, objects and arrays must read the same on the page as in the worker
import { afterEach, describe, expect, test } from "vitest";
import { Component, defaultValue, nullable, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { DrawSystemImpl, System } from "../../src/System";
import type { ReadOnlyWorld, World } from "../../src/Types";
import {
  addComponent,
  addEntity,
  createWorld,
  deleteWorld,
  hasComponent,
  removeComponent,
  removeEntity,
  stepWorld,
  stepWorldDraw,
  workerWorld,
} from "../../src/World";
import { createDeltaSerializer } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
import { join, show, SNAPSHOT_MODES } from "./helpers";

const env: Record<string, string | undefined> = (globalThis as any).process.env;
const SEEDS = Number(env.PARITY_SEEDS ?? 25);
const FIRST_SEED = Number(env.PARITY_FIRST_SEED ?? 0);
const SIZE = 40;

@Component()
class VaData extends Schema {
  @type("string")
  @defaultValue("q")
  s: string;

  @type("object")
  o: any;

  @type("number")
  @nullable()
  n: number | null;

  @type(["number"])
  list: any;
}

@Component()
class VaOther extends Schema {
  @type("object")
  o: any;

  @type("int16")
  k: number;
}

@Component()
class VaDefault extends Schema {
  @type(["number"])
  @defaultValue([1, 2])
  list: number[];
}

const all: (typeof Schema)[] = [VaData, VaOther, VaDefault];

let drawn: string[] = [];
let duringDraw: ((world: ReadOnlyWorld, eid: number) => void) | null = null;
@System(VaData)
class VaDraw extends DrawSystemImpl<ReadOnlyWorld> {
  run = (world: ReadOnlyWorld, eid: number) => {
    if (duringDraw) return duringDraw(world, eid);
    const { s, o, n, list } = world(VaData, eid) as VaData;
    drawn.push(`${eid} ${show([s, o, n, list])}`);
  };
}
void VaDraw;

const cleanups: (() => void)[] = [];
afterEach(() => (duringDraw = null));
afterEach(() => cleanups.splice(0).forEach((cleanup) => cleanup()));

const open = async (size = SIZE) => {
  const { port1, port2 } = new MessageChannel();
  cleanups.push(() => (port1.close(), port2.close()));
  const started = workerWorld({ port: port2 as any });
  const page = createWorld(size, { worker: port1 });
  return { page, worker: await started };
};

const draw = (world: World) => {
  drawn = [];
  stepWorldDraw(world);
  return drawn;
};

const flushed = () => new Promise((resolve) => setTimeout(resolve, 1));

// Every value of every live entity. Objects that come up again are shown as references.
const values = (world: World, from: World, read: (schema: any, key: string, eid: number) => any) => {
  const seen = new Map<object, number>();
  const out: string[] = [];
  for (const schema of all) {
    for (const eid of from.entitySparseSet.dense) {
      if (!hasComponent(world, schema as any, eid)) continue;
      for (const key of Object.keys((from(schema) as any).store)) {
        const value = read(schema, key, eid);
        out.push(`${schema.type}.${key}[${eid}] ${show(value, seen)}`);
      }
    }
  }
  return out;
};

const raw = (world: World) => (schema: any, key: string, eid: number) => (world(schema) as any).store[key][eid];

const expectShared = (page: World, worker: World) => {
  const expected = values(worker, worker, raw(worker));
  expect(values(page, worker, raw(page))).toEqual(expected);
  expect(values(page, worker, (schema, key, eid) => (page(schema, eid) as any)[key])).toEqual(expected);
};

const expectedDraw = (worker: World) => {
  const read = raw(worker);
  const ids = worker.entitySparseSet.dense.filter((eid) => hasComponent(worker, VaData, eid));
  return ids.map((eid) => `${eid} ${show(["s", "o", "n", "list"].map((key) => read(VaData, key, eid)))}`).sort();
};

const spawn = (world: World, data: any = {}) => {
  const eid = addEntity(world);
  addComponent(world, VaData, eid);
  Object.assign(world(VaData, eid), data);
  return eid;
};

const random = (seed: number) => () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

const objects = (v: number): any =>
  [
    { a: v, b: -0 },
    { b: -0, a: v },
    { a: undefined, list: [v, NaN, undefined] },
    new Map<any, any>([
      ["é", v],
      [v, { deep: "日本" }],
    ]),
    new Set([v, "x"]),
    undefined,
    { t: new Date(v), f: new Float32Array([v, 0.5]) },
    [[], {}, null, Infinity],
    // eslint-disable-next-line no-sparse-arrays
    [v, , "hole"],
    { long: "x".repeat(300 + v) },
  ][Math.abs(v) % 10];

const command = (world: World, rand: () => number) => {
  const live = world.entitySparseSet.dense;
  const v = Math.floor(rand() * 200) - 100;
  const roll = rand();
  if (!live.length || (roll < 0.2 && live.length < SIZE - 5)) {
    const eid = addEntity(world);
    addComponent(world, VaData, eid, { s: `é${v}` });
    if (v % 2) addComponent(world, VaOther, eid, { k: v });
    return;
  }
  const eid = live[Math.floor(rand() * live.length)];
  const other = live[Math.floor(rand() * live.length)];
  const schema = all[Math.floor(rand() * all.length)];
  if (roll < 0.26) return removeEntity(world, eid);
  if (roll < 0.34) return void addComponent(world, schema, eid, undefined, v % 2 === 0);
  if (roll < 0.4) return void (hasComponent(world, schema as any, eid) && removeComponent(world, schema, eid));
  if (!hasComponent(world, VaData, eid) || !hasComponent(world, VaData, other)) return;
  const data = world(VaData, eid);
  const from = world(VaData, other);
  switch (Math.floor(rand() * 12)) {
    case 0:
      data.s = v % 3 ? `日${v}` : "";
      return;
    case 1:
      data.n = v % 3 ? v : null;
      return;
    case 2:
      data.list = [v, -0];
      return;
    case 3:
      data.o = objects(v);
      return;
    case 4:
      data.o = from.o;
      return;
    case 5:
      data.list = from.list;
      return;
    case 6:
      data.o = { list: from.list, inner: from.o };
      return;
    case 7:
      if (hasComponent(world, VaOther, other)) world(VaOther, other).o = data.o;
      return;
    case 8:
      data.o = from.o = objects(v);
      return;
    default: {
      if (Array.isArray(data.list)) data.list.push(v);
      let o = data.o;
      if (o?.inner && typeof o.inner === "object" && v % 2) o = o.inner;
      if (Array.isArray(o)) o.push(v % 5 ? v : o);
      else if (o instanceof Map) o.set(v, o.get("é"));
      else if (o instanceof Set) o.add(v % 5 ? v : data.list);
      else if (o) {
        if (v % 7) o.a = v % 5 ? v : o;
        else delete o.a;
      }
    }
  }
};

describe("strings, objects and arrays on the page", () => {
  test("are the same as in the worker after every frame of random sessions", async () => {
    for (let seed = FIRST_SEED; seed < FIRST_SEED + SEEDS; seed++) {
      const rand = random(seed);
      const { page, worker } = await open();
      const source = createWorld(SIZE);
      try {
        for (let frame = 0; frame < 50; frame++) {
          for (let i = Math.floor(rand() * 8); i > 0; i--) command(worker, rand);
          if (rand() < 0.7) stepWorld(worker);
          else await flushed();
          if (frame % 17 === 16) {
            // Another world, then back to a copy of its own
            for (let i = 0; i < 10; i++) command(source, rand);
            const own = join(worker, SNAPSHOT_MODES[seed % 3]);
            join(source, SNAPSHOT_MODES[(seed + 1) % 3], worker);
            if (worker.entitySparseSet.dense.length) expectShared(page, worker);
            join(own, SNAPSHOT_MODES[seed % 3], worker);
          }
          if (!worker.entitySparseSet.dense.length || rand() < 0.3) continue;
          if (rand() < 0.5) expect(draw(page).slice().sort()).toEqual(expectedDraw(worker));
          expectShared(page, worker);
        }
      } catch (e: any) {
        e.message = `seed ${seed}: ${e.message}`;
        throw e;
      }
      [page, worker, source].forEach(deleteWorld);
    }
  });

  test("are the same on a page whose worker follows deltas", async () => {
    for (let seed = FIRST_SEED; seed < FIRST_SEED + SEEDS; seed++) {
      const rand = random(seed);
      const { page, worker } = await open();
      const source = createWorld(SIZE);
      spawn(source);
      const deltas = createDeltaSerializer(source);
      deserializeWorld(deltas.serialize(), worker);
      for (let frame = 0; frame < 40; frame++) {
        for (let i = Math.floor(rand() * 8); i > 0; i--) command(source, rand);
        applyDelta(deltas.serialize(), worker);
        if (worker.entitySparseSet.dense.length) expectShared(page, worker);
      }
      [page, worker, source].forEach(deleteWorld);
    }
  });

  test("a draw system gets them", async () => {
    const { page, worker } = await open();
    const eid = spawn(worker, { s: "日本", o: { a: [1, { b: 2 }] }, n: 5, list: [3] });
    stepWorld(worker);
    expect(draw(page)).toEqual([`${eid} ${show(["日本", { a: [1, { b: 2 }] }, 5, [3]])}`]);
  });

  test("defaults and values given to addComponent are there without a step", async () => {
    const { page, worker } = await open();
    const eid = addEntity(worker);
    addComponent(worker, VaDefault, eid);
    addComponent(worker, VaData, eid, { s: "now", o: { a: 1 } });
    expect(page(VaDefault, eid).list).toEqual([1, 2]);
    expect(page(VaData, eid).s).toBe("now");
    expect(page(VaData, eid).o).toEqual({ a: 1 });
  });

  test("an edit in place arrives, in the same object", async () => {
    const { page, worker } = await open();
    const o = { hp: 1, bag: ["a"] };
    const [a, b] = [spawn(worker, { o }), spawn(worker, { o })];
    stepWorld(worker);
    const before = page(VaData, a).o;
    expect(page(VaData, b).o).toBe(before);
    worker(VaData, b).o.bag.push("b");
    stepWorld(worker);
    expect(page(VaData, a).o).toBe(before);
    expect(before).toEqual({ hp: 1, bag: ["a", "b"] });
  });

  test("an edit arrives when the value it was made through lets go of the object", async () => {
    const { page, worker } = await open();
    class Money {
      constructor(public amount: number) {}
      toJSON() {
        return { euro: this.amount };
      }
    }
    const [x, y, z] = [{ hp: 1 }, { hp: 1 }, new Money(1)];
    const holder = { y, z };
    const [a, b] = [spawn(worker, { o: x, list: [y, z] }), spawn(worker, { o: x, list: holder })];
    stepWorld(worker);
    worker(VaData, b).o.hp = 2;
    worker(VaData, b).o = "none";
    worker(VaData, b).list.y.hp = 2;
    worker(VaData, b).list.z.amount = 2;
    worker(VaData, b).list.y = worker(VaData, b).list.z = null;
    stepWorld(worker);
    expect(page(VaData, a).o).toEqual({ hp: 2 });
    expect(page(VaData, a).list).toEqual([{ hp: 2 }, { euro: 2 }]);
    expect(page(VaData, b).list).toEqual({ y: null, z: null });
  });

  test("an edit arrives when the object it was made through lets go of it", async () => {
    const { page, worker } = await open();
    const x = { hp: 1 };
    const outer: any = { x };
    const [a, b, c] = [spawn(worker, { o: x }), spawn(worker, { o: outer }), spawn(worker, { o: outer })];
    stepWorld(worker);
    worker(VaData, b).o.x.hp = 2;
    worker(VaData, b).o.x = null;
    stepWorld(worker);
    expect(page(VaData, a).o).toEqual({ hp: 2 });
    expect(page(VaData, c).o).toEqual({ x: null });
  });

  test("a class with toJSON that gets another holder is written again for the ones it has", async () => {
    const { page, worker } = await open();
    const money = { amount: 1, toJSON: () => ({ euro: money.amount }) };
    const [a, b] = [spawn(worker, { o: money }), spawn(worker)];
    stepWorld(worker);
    money.amount = 2;
    worker(VaData, b).o = money;
    stepWorld(worker);
    expect([page(VaData, a).o, page(VaData, b).o]).toEqual([{ euro: 2 }, { euro: 2 }]);
  });

  test("a load during a draw does not take away the values of the entities being drawn", async () => {
    const { page, worker } = await open();
    const ids = [1, 2, 3].map((v) => spawn(worker, { s: `s${v}`, o: { v } }));
    stepWorld(worker);
    const smaller = createWorld(SIZE);
    addEntity(smaller);
    const seen: any[] = [];
    duringDraw = (world, eid) => {
      if (!seen.length) join(smaller, SNAPSHOT_MODES[0], worker);
      seen.push([eid, (world(VaData) as any).store.s[eid], (world(VaData) as any).store.o[eid]]);
    };
    draw(page);
    expect(seen).toEqual(ids.map((eid, i) => [eid, `s${i + 1}`, { v: i + 1 }]));
    deleteWorld(smaller);
  });

  test("an object is the same one until it changes", async () => {
    const { page, worker } = await open();
    const eid = spawn(worker, { o: { hp: 1 }, list: [1] });
    stepWorld(worker);
    const { o, list } = page(VaData, eid);
    worker(VaData, eid).o.hp = 1;
    worker(VaData, eid).s = "other";
    stepWorld(worker);
    expect(page(VaData, eid).o).toBe(o);
    expect(page(VaData, eid).list).toBe(list);
  });

  test("objects that hold themselves and each other", async () => {
    const { page, worker } = await open();
    const x: any = { name: "x" };
    const y: any = { name: "y", x };
    x.y = y;
    x.self = x;
    const [a, b] = [spawn(worker, { o: x }), spawn(worker, { o: y })];
    stepWorld(worker);
    expectShared(page, worker);
    const seen = page(VaData, a).o;
    expect(seen.self).toBe(seen);
    expect(seen.y).toBe(page(VaData, b).o);
    expect(seen.y.x).toBe(seen);
  });

  test("classes with toJSON are what they write, wherever they are held", async () => {
    const { page, worker } = await open();
    class Money {
      constructor(public amount: number) {}
      toJSON() {
        return { euro: this.amount };
      }
    }
    const money = new Money(5);
    const [a, b] = [spawn(worker, { o: money }), spawn(worker, { o: { money } })];
    stepWorld(worker);
    expect(page(VaData, a).o).toEqual({ euro: 5 });
    worker(VaData, a).o.amount = 6;
    stepWorld(worker);
    expect(page(VaData, a).o).toEqual({ euro: 6 });
    expect(page(VaData, b).o).toEqual({ money: { euro: 6 } });
  });

  test("a value that cannot be written does not hold up the others", async () => {
    const { page, worker } = await open();
    const broken = {
      toJSON() {
        throw new Error("no json");
      },
    };
    const [a, b] = [spawn(worker, { s: "a" }), spawn(worker, { s: "b" })];
    stepWorld(worker);
    worker(VaData, a).o = broken;
    worker(VaData, b).s = "c";
    expect(() => stepWorld(worker)).toThrow("no json");
    expect(page(VaData, b).s).toBe("c");
    worker(VaData, a).o = { fine: 1 };
    stepWorld(worker);
    expect(page(VaData, a).o).toEqual({ fine: 1 });
  });

  test("values larger than the first block of memory, many times over", async () => {
    const { page, worker } = await open();
    const eid = spawn(worker);
    for (let i = 0; i < 40; i++) {
      worker(VaData, eid).s = "é日".repeat(20000 + i * 3000);
      worker(VaData, eid).list = Array.from({ length: 5000 + i }, (_, j) => i * j);
      stepWorld(worker);
      if (i % 5 === 0) expectShared(page, worker);
    }
    expectShared(page, worker);
  });

  test("more shapes than there are cells for", async () => {
    const { page, worker } = await open(400);
    const ids = Array.from({ length: 350 }, (_, i) => spawn(worker, { o: { [`key${i}`]: i, all: true } }));
    stepWorld(worker);
    expectShared(page, worker);
    ids.forEach((eid, i) => (worker(VaData, eid).o[`key${i}`] = "x"));
    stepWorld(worker);
    expectShared(page, worker);
  });

  test("the page cannot write them", async () => {
    const { page, worker } = await open();
    const eid = spawn(worker, { s: "a" });
    stepWorld(worker);
    expect(() => (page(VaData, eid).s = "b")).toThrow();
    expect(() => ((page(VaData) as any).store.s[eid] = "b")).toThrow();
    expect(page(VaData, eid).s).toBe("a");
  });

  test("spread gives all fields", async () => {
    const { page, worker } = await open();
    const eid = spawn(worker, { s: "a", o: { b: 1 }, list: [2], n: 4 });
    stepWorld(worker);
    expect({ ...page(VaData, eid) }).toEqual({ type: "VaData", s: "a", o: { b: 1 }, list: [2], n: 4 });
  });
});
