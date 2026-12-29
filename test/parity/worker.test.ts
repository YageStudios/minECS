import { afterEach, describe, expect, test, vi } from "vitest";
import {
  addComponent,
  addEntity,
  applyDelta,
  Component,
  createDeltaSerializer,
  createWorld,
  defaultValue,
  defineQuery,
  deleteWorld,
  deserializeWorld,
  disableComponent,
  DrawSystemImpl,
  hasComponent,
  type ReadOnlyWorld,
  removeComponent,
  removeEntity,
  Schema,
  SerialMode,
  serializeWorld,
  stepWorld,
  stepWorldDraw,
  stepWorldTiming,
  System,
  SystemImpl,
  type,
  workerWorld,
  type World,
} from "../../src";
import { expectSame, join, show, SNAPSHOT_MODES } from "./helpers";

const env: Record<string, string | undefined> = (globalThis as any).process.env;
const SEEDS = Number(env.PARITY_SEEDS ?? 25);
const FIRST_SEED = Number(env.PARITY_FIRST_SEED ?? 0);
const SIZE = 60;

@Component()
class WkPos extends Schema {
  @type("number")
  x!: number;

  @type("int16")
  @defaultValue(3)
  y!: number;

  @type("boolean")
  on!: boolean;
}

@Component()
class WkVec extends Schema {
  @type(["float32", 3])
  v!: Float32Array;
}

@Component()
class WkText extends Schema {
  @type("string")
  @defaultValue("q")
  s!: string;

  @type("uint8")
  n!: number;
}

@Component()
class WkTag extends Schema {}

const extras: (typeof Schema)[] = [];
for (let i = 0; i < 30; i++) {
  class Extra extends Schema {}
  Component(`WkExtra${String(i).padStart(2, "0")}`)(Extra);
  extras.push(Extra);
}

// The last extra is in the second mask generation
const all: (typeof Schema)[] = [WkPos, WkVec, WkText, WkTag, extras[29]];

@System(WkPos, WkVec)
class WkMove extends SystemImpl {
  run = (world: World, eid: number) => {
    const pos = world(WkPos, eid);
    pos.x += 0.5 + eid;
    pos.on = !pos.on;
    world(WkVec, eid).v[eid % 3] = -pos.x;
  };
}

@System(WkPos, WkTag)
class WkChurn extends SystemImpl {
  run = (world: World, eid: number) => {
    if (world(WkPos, eid).x > 90) removeComponent(world, WkTag, eid);
  };
}
void WkMove;
void WkChurn;

let drawn: string[] = [];
let hooks: string[] = [];

@System(WkPos, WkTag)
class WkDraw extends DrawSystemImpl<ReadOnlyWorld> {
  init = (_: World, eid: number) => void hooks.push(`init ${eid}`);
  cleanup = (_: World, eid: number) => void hooks.push(`cleanup ${eid}`);
  run = (world: ReadOnlyWorld, eid: number) => {
    const { x, y, on } = world(WkPos, eid) as WkPos;
    drawn.push(`${eid} ${x} ${y} ${on}`);
  };
}

@System(WkText, WkTag)
class WkDrawText extends DrawSystemImpl<ReadOnlyWorld> {
  run = (world: ReadOnlyWorld, eid: number) => {
    const { s, n } = world(WkText, eid) as WkText;
    drawn.push(`text ${eid} ${show(s)} ${n}`);
  };
}

@System(WkVec)
class WkDrawVec extends DrawSystemImpl<ReadOnlyWorld> {
  run = (world: ReadOnlyWorld, eid: number) => {
    drawn.push(`vec ${eid} ${show((world(WkVec, eid) as WkVec).v)}`);
  };
}

// Manual systems, whose queries are created first and in the order of their depth and components
@System(WkVec, WkTag)
class WkManualDraw extends DrawSystemImpl<ReadOnlyWorld> {
  static depth = -3;
}

@System(WkText, WkTag)
class WkManual extends SystemImpl {
  static depth = -3;
}

@System(WkText, WkVec)
class WkManualLater extends SystemImpl {
  static depth = -2;
}

@System(WkPos, WkText)
class WkManualDrawLast extends DrawSystemImpl<ReadOnlyWorld> {
  static depth = -1;
}
void [WkDraw, WkDrawText, WkDrawVec, WkManualDraw, WkManual, WkManualLater, WkManualDrawLast];

const pageQuery = defineQuery([WkPos]);
const cleanups: (() => void)[] = [];
afterEach(() => {
  cleanups.splice(0).forEach((cleanup) => cleanup());
  vi.unstubAllGlobals();
});

const open = async (size = SIZE) => {
  const { port1, port2 } = new MessageChannel();
  cleanups.push(() => (port1.close(), port2.close()));
  const started = workerWorld({ port: port2 as any });
  const page = createWorld(size, { worker: port1 });
  return { page, worker: await started, port1, port2 };
};

const arrived = () => new Promise((resolve) => setTimeout(resolve, 5));

const draw = (world: World) => {
  drawn = [];
  stepWorldDraw(world);
  return drawn;
};

const random = (seed: number) => () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

type Command = (world: World) => void;

const command = (world: World, rand: () => number): Command => {
  const ids = world.entitySparseSet.dense;
  const eid = ids[Math.floor(rand() * ids.length)];
  const schema = all[Math.floor(rand() * all.length)];
  const roll = rand();
  if (eid === undefined || (roll < 0.35 && ids.length < SIZE - 5)) {
    const picked = all.filter(() => rand() < 0.6);
    return (w) => {
      const id = addEntity(w);
      picked.forEach((c) => addComponent(w, c, id));
    };
  }
  if (roll < 0.5) return (w) => removeEntity(w, eid);
  if (roll < 0.7) return (w) => void (hasComponent(w, schema as any, eid) || addComponent(w, schema, eid));
  if (roll < 0.85) return (w) => void (hasComponent(w, schema as any, eid) && removeComponent(w, schema, eid));
  if (roll < 0.9) return (w) => void (hasComponent(w, schema as any, eid) && disableComponent(w, schema, eid));
  const value = Math.floor(rand() * 200) - 100;
  return (w) => {
    if (hasComponent(w, WkPos, eid)) w(WkPos, eid).x = value;
    if (hasComponent(w, WkText, eid)) w(WkText, eid).s = `é${value}`;
  };
};

describe("a world with a worker", () => {
  test("random sessions are the same as without one, on both sides", async () => {
    for (let seed = FIRST_SEED; seed < FIRST_SEED + SEEDS; seed++) {
      const rand = random(seed);
      const plain = createWorld(SIZE);
      const { page, worker } = await open();
      const members = new Set<string>();
      for (let frame = 0; frame < 40; frame++) {
        for (let i = Math.floor(rand() * 6); i > 0; i--) {
          const run = command(plain, rand);
          run(plain);
          run(worker);
        }
        stepWorld(plain);
        stepWorld(worker);
        if (frame === 20) {
          const mode = SNAPSHOT_MODES[seed % 3];
          join(plain, mode, plain);
          join(worker, mode, worker);
        }
        expectSame(worker, plain);
        if (rand() < 0.5) continue;
        const expected = draw(plain).slice();
        hooks = [];
        expect(draw(page)).toEqual(expected);
        for (const hook of hooks) {
          const [name, id] = hook.split(" ");
          // Every init follows a cleanup and the other way round
          expect(members.has(id)).toBe(name === "cleanup");
          if (name === "init") members.add(id);
          else members.delete(id);
        }
        const inQuery = expected.filter((line) => /^\d/.test(line)).map((line) => line.split(" ")[0]);
        expect([...members].sort()).toEqual(inQuery.sort());
        expect([page.frame, page.entityCursor, page.size]).toEqual([plain.frame, plain.entityCursor, plain.size]);
        expect([...page.entitySparseSet.dense]).toEqual([...plain.entitySparseSet.dense]);
        expect([...pageQuery.peek(page)].sort()).toEqual([...pageQuery.peek(plain)].sort());
        for (const id of plain.entitySparseSet.dense) {
          for (const c of all) expect(hasComponent(page, c as any, id)).toBe(hasComponent(plain, c as any, id));
        }
      }
      deleteWorld(plain);
      deleteWorld(page);
    }
  });

  test("an entity that left and came back between two draws gets both hooks", async () => {
    const { page, worker } = await open();
    const ids = [0, 1, 2].map(() => {
      const eid = addEntity(worker);
      addComponent(worker, WkPos, eid);
      addComponent(worker, WkTag, eid);
      return eid;
    });
    hooks = [];
    draw(page);
    expect(hooks).toEqual(["init 0", "init 1", "init 2"]);
    hooks = [];
    draw(page);
    expect(hooks).toEqual([]);
    removeComponent(worker, WkTag, ids[1]);
    addComponent(worker, WkTag, ids[1]);
    removeEntity(worker, ids[0]);
    draw(page);
    expect(hooks).toEqual(["cleanup 0", "cleanup 1", "init 1"]);
  });

  test("also when it left and came back through loads", async () => {
    for (const mode of [SerialMode.BINARY, SerialMode.JSON] as const) {
      const { page, worker } = await open();
      const eid = addEntity(worker);
      addComponent(worker, WkPos, eid);
      const without = serializeWorld(mode as any, worker);
      addComponent(worker, WkTag, eid);
      const withTag = serializeWorld(mode as any, worker);
      draw(page);
      hooks = [];
      deserializeWorld(without, worker);
      deserializeWorld(withTag, worker);
      draw(page);
      expect(hooks).toEqual(["cleanup 0", "init 0"]);
    }
  });

  test("and through deltas with whole lists", async () => {
    const source = createWorld(SIZE);
    const { page, worker } = await open();
    const eid = addEntity(source);
    addComponent(source, WkPos, eid);
    addComponent(source, WkTag, eid);
    const deltas = createDeltaSerializer(source);
    deserializeWorld(deltas.serialize(), worker);
    draw(page);
    // A delta after a snapshot carries whole lists
    removeComponent(source, WkTag, eid);
    serializeWorld(SerialMode.BINARY, source);
    applyDelta(deltas.serialize(), worker);
    addComponent(source, WkTag, eid);
    serializeWorld(SerialMode.BINARY, source);
    applyDelta(deltas.serialize(), worker);
    // Without those of the source
    hooks = [];
    draw(page);
    expect(hooks).toEqual(["cleanup 0", "init 0"]);
  });

  test("lists on the page stay as they are until the next draw", async () => {
    const { page, worker } = await open();
    const query = defineQuery([WkPos, WkVec]);
    const ids = [0, 1].map(() => {
      const eid = addEntity(worker);
      addComponent(worker, WkPos, eid);
      addComponent(worker, WkVec, eid);
      return eid;
    });
    draw(page);
    expect([...query.peek(page)]).toEqual(ids);
    expect([...page.entitySparseSet.dense]).toEqual(ids);
    removeEntity(worker, ids[1]);
    expect([...page.entitySparseSet.dense]).toEqual(ids);
    expect(page.entitySparseSet.has(ids[1])).toBe(false);
    addEntity(worker);
    draw(page);
    expect([...page.entitySparseSet.dense]).toEqual([...worker.entitySparseSet.dense]);
  });

  test("a step on the page runs in the worker", async () => {
    const { page, worker } = await open();
    const eid = addEntity(worker);
    addComponent(worker, WkPos, eid, { x: 1 });
    addComponent(worker, WkVec, eid);
    stepWorld(page);
    stepWorld(page);
    expect(worker.frame).toBe(0);
    await arrived();
    expect([worker.frame, page.frame, (page(WkPos, eid) as WkPos).x]).toEqual([2, 2, 2]);
    deleteWorld(page);
    await arrived();
    stepWorld(page);
    await arrived();
    expect(worker.frame).toBe(2);
  });

  test("two worlds on one port keep their own steps", async () => {
    const { port1, port2 } = new MessageChannel();
    cleanups.push(() => (port1.close(), port2.close()));
    const first = workerWorld({ port: port2 as any });
    const second = workerWorld({ port: port2 as any });
    const pages = [createWorld(5, { worker: port1 }), createWorld(9, { worker: port1 })];
    const workers = [await first, await second];
    expect(workers.map(({ size }) => size)).toEqual([5, 9]);
    stepWorld(pages[1]);
    await arrived();
    expect(workers.map(({ frame }) => frame)).toEqual([0, 1]);
  });

  test("a delta replica can be the world of a worker", async () => {
    const source = createWorld(SIZE);
    const { worker } = await open();
    const deltas = createDeltaSerializer(source);
    const rand = random(5);
    for (let frame = 0; frame < 30; frame++) {
      for (let i = 0; i < 4; i++) command(source, rand)(source);
      stepWorld(source);
      if (frame === 0) deserializeWorld(deltas.serialize(), worker);
      else applyDelta(deltas.serialize(), worker);
      expectSame(worker, source);
    }
  });

  test("the page cannot change or serialize the world", async () => {
    const { page, worker } = await open();
    const eid = addEntity(worker);
    addComponent(worker, WkPos, eid);
    addComponent(worker, WkTag, eid);
    const before = createWorld(SIZE);
    join(worker, "binary", before);
    const payload = serializeWorld(SerialMode.BINARY, worker);
    const attempts: (() => void)[] = [
      () => addEntity(page),
      () => removeEntity(page, eid),
      () => addComponent(page, WkVec, eid),
      () => removeComponent(page, WkPos, eid),
      () => disableComponent(page, WkPos, eid),
      () => void ((page(WkPos, eid) as WkPos).x = 4),
      () => stepWorldTiming(page),
      () => serializeWorld(SerialMode.BINARY, page),
      () => serializeWorld(SerialMode.JSON, page),
      () => createDeltaSerializer(page).serialize(),
      () => deserializeWorld(payload, page),
      () => deserializeWorld(serializeWorld(SerialMode.JSON, worker), page),
    ];
    attempts.forEach((attempt, i) => expect(attempt, `attempt ${i}`).toThrow("this world runs in a worker"));
    expectSame(worker, before);
    expect(page.removed).toEqual([]);
  });

  test("a payload with other components is refused before anything changes", async () => {
    const { worker } = await open();
    addComponent(worker, WkPos, addEntity(worker));
    const before = join(worker);
    const other = createWorld(SIZE, { components: [WkTag, WkPos] });
    for (const mode of [SerialMode.BINARY, SerialMode.JSON] as const) {
      expect(() => deserializeWorld(serializeWorld(mode as any, other), worker)).toThrow("with the same components");
      expectSame(worker, before);
    }
  });

  test("without SharedArrayBuffer the error says which headers are missing", () => {
    vi.stubGlobal("SharedArrayBuffer", undefined);
    expect(() => createWorld(5, { worker: { postMessage() {} } })).toThrow("Cross-Origin-Opener-Policy");
  });
});
