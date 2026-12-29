// Random lockstep sessions: all peers get the same commands and must stay identical.
// PARITY_SEEDS / PARITY_FIRST_SEED widen the search.
import { describe, expect, test } from "vitest";
import { Component, defaultValue, nullable, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import { DrawSystemImpl, System, SystemImpl } from "../../src/System";
import type { ReadOnlyWorld, World } from "../../src/Types";
import { SerialMode } from "../../src/Types";
import {
  addComponent,
  addEntity,
  clearWorldTiming,
  createWorld,
  disableComponent,
  entityExists,
  hasComponent,
  removeComponent,
  removeEntity,
  stepWorld,
  stepWorldDraw,
  stepWorldTiming,
} from "../../src/World";
import { createDeltaSerializer, serializeWorld } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
import type { SnapshotMode } from "./helpers";
import { dump, expectSame, join, SNAPSHOT_MODES } from "./helpers";

const env: Record<string, string | undefined> = (globalThis as any).process.env;
const SEEDS = Number(env.PARITY_SEEDS ?? 25);
const FIRST_SEED = Number(env.PARITY_FIRST_SEED ?? 0);
const FRAMES = 60;
const SIZE = 40;

@Component()
class FzPos extends Schema {
  @type("number")
  x: number;

  @type("number")
  @defaultValue(7)
  y: number;
}

@Component()
class FzVec extends Schema {
  @type(["float32", 3])
  v: Float32Array;

  @type("int16")
  k: number;
}

@Component()
class FzData extends Schema {
  @type("string")
  @defaultValue("q")
  s: string;

  @type("object")
  o: any;

  @type("number")
  @nullable()
  n: number | null;

  @type(["number"])
  list: number[];
}

@Component()
class FzTag extends Schema {}

@Component()
class FzOther extends Schema {}

const extras: (typeof Schema)[] = [];
for (let i = 0; i < 30; i++) {
  class Extra extends Schema {}
  Component(`FzExtra${String(i).padStart(2, "0")}`)(Extra);
  extras.push(Extra);
}

// The last extras are in the second mask generation
const all: (typeof Schema)[] = [FzPos, FzVec, FzData, FzTag, FzOther, extras[0], extras[28], extras[29]];

let trace: string[] = [];
let rand: () => number = () => 0;

const traced = (name: string, components: (typeof Schema)[], run?: (world: World, eid: number) => void) => {
  const K = {
    [name]: class extends SystemImpl {
      init(_w: World, eid: number) {
        trace.push(`init ${name} ${eid}`);
      }
      cleanup(_w: World, eid: number) {
        trace.push(`cleanup ${name} ${eid}`);
      }
      run(w: World, eid: number) {
        trace.push(`run ${name} ${eid}`);
        run?.(w, eid);
      }
    },
  }[name];
  (System as any)(...components)(K);
};

traced("FzMove", [FzPos, FzVec], (w, eid) => {
  const pos = w(FzPos, eid);
  pos.x += w(FzVec, eid).k;
  w(FzVec, eid).v[eid % 3] = -pos.x;
});
// Structural changes inside a running system
traced("FzChurn", [FzPos, FzTag], (w, eid) => {
  if (w(FzPos, eid).x > 60) removeComponent(w, FzTag, eid);
  else if (w(FzPos, eid).x < -60) addComponent(w, FzOther, eid);
});
traced("FzKill", [FzOther, extras[29]], (w, eid) => removeEntity(w, eid));
traced("FzText", [FzData], (w, eid) => {
  w(FzData, eid).s = `${w.frame % 7}é日${eid}`;
});

const drawQuery = defineQuery([FzPos, FzTag]);
const drawOnly = defineQuery([FzVec, FzTag, FzOther]);
const simQuery = defineQuery([FzPos]);
const simQuery2 = defineQuery([FzData, extras[28]]);

let drawing = false;
@System(FzPos, FzTag)
class FzDraw extends DrawSystemImpl<ReadOnlyWorld> {
  static runEmpty = true;
  runAll(world: ReadOnlyWorld) {
    if (!drawing) return;
    drawQuery(world).sort((a, b) => b - a);
    drawOnly(world);
    simQuery2(world);
  }
}
void FzDraw;

const mulberry = (seed: number) => () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

type Command = { op: number; at: number; c: number; v: number; reset: boolean };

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
    "text\u{1f600}",
    [[], {}, null, Infinity],
  ][Math.abs(v) % 8];

// Shares an object between entities, or edits one in place
const shareOrEdit = (world: World, eid: number, at: number, v: number) => {
  const holders = world.entitySparseSet.dense.filter((e) => hasComponent(world, FzData, e));
  if (!holders.length) return;
  if (!hasComponent(world, FzData, eid)) eid = holders[at % holders.length];
  const other = holders[(at >> 5) % holders.length];
  const data = world(FzData, eid);
  const from = world(FzData, other);
  switch ((at >> 2) % 7) {
    case 0:
      data.o = from.o;
      return;
    case 1:
      data.list = from.list;
      return;
    case 2:
      data.o = { list: from.list, inner: from.o };
      return;
    case 3:
      data.o = from.o = objects(v);
      return;
    case 4:
      // Ends the sharing without changing a value
      if (Array.isArray(data.list)) data.list = [...data.list];
      return;
    default: {
      if (Array.isArray(data.list)) data.list.push(v);
      let o = data.o;
      if (o && typeof o === "object" && o.inner && typeof o.inner === "object" && v % 2) o = o.inner;
      if (Array.isArray(o)) o.push(v % 5 ? v : o);
      else if (o instanceof Map) o.set(v, o.get("é"));
      else if (o instanceof Set) o.add(v % 5 ? v : data.list);
      else if (o && typeof o === "object") o.a = v % 5 ? v : o;
    }
  }
};

const commands = (): Command[] =>
  Array.from({ length: 4 }, () => ({
    op: rand(),
    at: Math.floor(rand() * 1e6),
    c: Math.floor(rand() * all.length),
    v: Math.floor(rand() * 200) - 100,
    reset: rand() < 0.6,
  }));

const execute = (world: World, list: Command[]) => {
  for (const { op, at, c, v, reset } of list) {
    const live = world.entitySparseSet.dense;
    if (op < 0.3) {
      if (live.length < SIZE - 2) {
        const eid = addEntity(world);
        addComponent(world, FzPos, eid, { x: v });
        addComponent(world, all[c], eid);
        if (at % 2) addComponent(world, FzData, eid);
      }
      continue;
    }
    if (!live.length) continue;
    const eid = live[at % live.length];
    if (op < 0.42) removeEntity(world, eid);
    else if (op < 0.62) addComponent(world, all[c], eid, undefined, reset);
    else if (op < 0.76) removeComponent(world, all[c], eid);
    else if (op < 0.8) disableComponent(world, all[c], eid);
    else if (op < 0.86) {
      if (hasComponent(world, FzVec, eid)) world(FzVec, eid).k = v;
    } else if (op < 0.95) {
      if (at % 4 > 1) shareOrEdit(world, eid, at, v);
      else if (hasComponent(world, FzData, eid)) {
        const data = world(FzData, eid);
        data.o = objects(v);
        data.n = v % 3 ? v : null;
        data.list = [v, -0];
      }
    } else if (at % 2) simQuery(world);
    else simQuery2(world);
  }
};

// Runs one frame and returns the hooks it ran
const frame = (world: World, list: Command[], step: (world: World) => void = stepWorld) => {
  trace = [];
  execute(world, list);
  step(world);
  world.queryMap.forEach((q) => {
    for (const eid of q.dense) {
      if (!q.toRemove.has(eid) && !entityExists(world, eid)) throw new Error(`dead id ${eid} in ${q.queryKey}`);
    }
  });
  return trace;
};

const eachSeed = (run: (seed: number) => void) => {
  for (let seed = FIRST_SEED; seed < FIRST_SEED + SEEDS; seed++) {
    rand = mulberry(seed);
    try {
      run(seed);
    } catch (e: any) {
      e.message = `seed ${seed}: ${e.message}`;
      throw e;
    }
  }
};

describe("lockstep fuzz", () => {
  test("two peers from frame 0, one of which also draws, peeks, profiles and serializes", () => {
    eachSeed(() => {
      const plain = createWorld(SIZE);
      const busy = createWorld(SIZE);
      const local = mulberry(1);
      let delta = createDeltaSerializer(busy);
      for (let f = 0; f < FRAMES; f++) {
        const list = commands();
        const expected = frame(plain, list);
        const profile = local() < 0.3;
        const actual = frame(busy, list, profile ? stepWorldTiming : stepWorld);
        if (profile) clearWorldTiming(busy);
        expect(actual).toEqual(expected);
        if (local() < 0.6) {
          drawing = true;
          stepWorldDraw(busy as unknown as ReadOnlyWorld);
          drawing = false;
        }
        if (local() < 0.4) drawQuery.peek(busy);
        if (local() < 0.3) drawOnly.peek(busy);
        if (local() < 0.3) serializeWorld(SerialMode.JSON, busy);
        if (local() < 0.3) delta.serialize();
        if (local() < 0.1) delta = createDeltaSerializer(busy);
        expectSame(busy, plain);
      }
      expect(serializeWorld(SerialMode.BINARY, busy)).toEqual(serializeWorld(SerialMode.BINARY, plain));
    });
  });

  test.each(SNAPSHOT_MODES)("a peer that joins from a %s snapshot at any frame", (mode: SnapshotMode) => {
    eachSeed((seed) => {
      const host = createWorld(SIZE);
      const joinAt = Math.floor(rand() * FRAMES * 0.7);
      let peer: World | null = null;
      for (let f = 0; f < FRAMES; f++) {
        const list = commands();
        const expected = frame(host, list);
        if (peer) {
          expect(frame(peer, list)).toEqual(expected);
          expectSame(peer, host);
        }
        if (f === joinAt) {
          // Every other seed joins into a used world
          const target = createWorld(SIZE);
          if (seed % 2) for (let i = 0; i < 5; i++) frame(target, commands());
          peer = join(host, mode, target);
          expectSame(peer, host);
        }
      }
      expect(serializeWorld(SerialMode.BINARY, peer!)).toEqual(serializeWorld(SerialMode.BINARY, host));
    });
  });

  test.each(SNAPSHOT_MODES)("%s snapshots taken inside frames, whose peers then follow running deltas", (mode) => {
    eachSeed(() => {
      const host = createWorld(SIZE);
      const deltas = createDeltaSerializer(host);
      let peers = [deserializeWorld(deltas.serialize(), createWorld(SIZE))];
      for (let f = 0; f < FRAMES; f++) {
        execute(host, commands());
        const joiner = rand() < 0.2 ? join(host, mode, createWorld(SIZE)) : null;
        frame(host, commands());
        if (joiner) peers = [peers[0], joiner];
        const delta = deltas.serialize();
        for (const peer of peers) {
          applyDelta(delta, peer);
          expectSame(peer, host);
          // Reading a query commits removals on the replica only
          if (rand() < 0.3) simQuery(peer);
        }
      }
    });
  });

  test("delta replicas at different send rates, a relay, and a replica that takes over", () => {
    eachSeed(() => {
      const host = createWorld(SIZE);
      const everyFrame = createDeltaSerializer(host);
      const sometimes = createDeltaSerializer(host);
      const replica = deserializeWorld(everyFrame.serialize(), createWorld(SIZE));
      const slow = deserializeWorld(sometimes.serialize(), createWorld(SIZE));
      const relay = createDeltaSerializer(replica);
      const relayed = deserializeWorld(relay.serialize(), createWorld(SIZE));
      for (let f = 0; f < FRAMES; f++) {
        frame(host, commands());
        applyDelta(everyFrame.serialize(), replica);
        expectSame(replica, host);
        applyDelta(relay.serialize(), relayed);
        expectSame(relayed, host);
        if (rand() < 0.3) {
          applyDelta(sometimes.serialize(), slow);
          expectSame(slow, host);
        }
      }
      // The host drops out and the replicas carry on
      const joiner = join(host);
      for (let f = 0; f < 15; f++) {
        const list = commands();
        const expected = frame(host, list);
        for (const peer of [replica, relayed, joiner]) {
          expect(frame(peer, list)).toEqual(expected);
          expectSame(peer, host);
        }
      }
      expect(dump(replica).length).toBeGreaterThan(3);
    });
  });
});
