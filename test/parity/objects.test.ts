import { afterEach, describe, expect, test, vi } from "vitest";
import { Component, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { SerialMode, type World } from "../../src/Types";
import { addComponent, addEntity, createWorld, removeComponent } from "../../src/World";
import { createDeltaSerializer, serializeWorld } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
import { join, link, show, SNAPSHOT_MODES } from "./helpers";

@Component()
class ObAny extends Schema {
  @type("object")
  o: any;
}

@Component()
class ObMixed extends Schema {
  @type("boolean")
  flag: boolean;
  @type("number")
  n: number;
  @type(["float32", 3])
  v: number[];
  @type("object")
  o: any;
}

const spawn = (world: World, o: any) => {
  const eid = addEntity(world);
  addComponent(world, ObAny, eid);
  world(ObAny, eid).o = o;
  return eid;
};

const range = <T>(length: number, of: (i: number) => T) => Array.from({ length }, (_, i) => of(i));
const record = (count: number, prefix: string, value: any = 1) =>
  Object.fromEntries(range(count, (i) => [`${prefix}${i}`, value]));

/** Loads `values` from a snapshot, then from a delta, and checks both. */
const roundTrip = (values: any[]) => {
  const world = createWorld(1000);
  const ids = values.map((value) => spawn(world, value));
  const copy = join(world, "binary");
  ids.forEach((eid, i) => expect(show(copy(ObAny, eid).o)).toBe(show(values[i])));

  const late = createWorld(1000);
  const serializer = createDeltaSerializer(late);
  const replica = deserializeWorld(serializer.serialize(), createWorld(1000));
  values.forEach((value) => spawn(late, value));
  applyDelta(serializer.serialize(), replica);
  ids.forEach((eid, i) => expect(show(replica(ObAny, eid).o)).toBe(show(values[i])));
  return copy;
};

afterEach(() => vi.unstubAllGlobals());

describe("objects with the same keys", () => {
  test.each([0, 1, 31, 32, 33, 100])("%i keys", (count) => {
    roundTrip([record(count, `n${count}_`), record(count, `n${count}_`, "text")]);
  });

  test("more key lists than fit in the shape block, each used again", () => {
    const values = range(300, (i) => ({ [`many${i}`]: i, id: i }));
    roundTrip([...values, ...values.map((value) => ({ ...value }))]);
  });

  test("the same keys in another order, and keys that start another list", () => {
    roundTrip([
      { oa: 1, ob: 2 },
      { ob: 2, oa: 1 },
      { oa: 1 },
      { oa: 1, ob: 2, oc: 3 },
      { oa: 1, ob: 2 },
      { oa: 3 },
      { ob: 3, oa: 1 },
    ]);
  });

  const odd = (i: number) => {
    const value: any = { "a b": i, '"quoted"\n': -0, "": undefined, 2: "two", 1: "one", "\u2028é世": null };
    Object.defineProperty(value, "__proto__", { value: { i }, writable: true, enumerable: true, configurable: true });
    return value;
  };

  test("hundreds of objects, with keys that are no identifiers", () => {
    roundTrip(range(200, odd));
    roundTrip(range(200, (i) => ({ "a b": i, '"quoted"\n': -0, "": undefined, 2: "two", 1: { nested: i } })));
  });

  test("code generation is blocked", () => {
    vi.stubGlobal("Function", function () {
      throw new EvalError("blocked");
    });
    roundTrip(range(200, (i) => ({ blocked: i, nested: { blocked2: [i] } })));
  });

  test("references inside, between and around hundreds of objects", () => {
    const shared = { shared: true };
    const world = createWorld(1000);
    const ids = range(200, (i) => {
      const value: any = { refs: i, shared, own: { again: null } };
      value.own.again = value;
      return spawn(world, value);
    });
    const { sync, replica } = link(world);
    sync();
    for (const copy of [join(world, "binary"), replica]) {
      const first = copy(ObAny, ids[0]).o.shared;
      ids.forEach((eid) => {
        const { o } = copy(ObAny, eid);
        expect(o.shared).toBe(first);
        expect(o.own.again).toBe(o);
      });
    }
    world(ObAny, ids[150]).o.own.more = 1;
    world(ObAny, ids[3]).o.refs = "changed";
    sync();
  });

  test("values that grow, shrink and come back between deltas", () => {
    const world = createWorld(100);
    const ids = range(40, (i) => spawn(world, { grows: i }));
    const { sync } = link(world);
    sync();
    for (let step = 1; step < 12; step++) {
      ids.forEach((eid, i) => {
        if ((i + step) % 3) world(ObAny, eid).o = { grows: "x".repeat(((i * step) % 7) * 40), [`k${step % 4}`]: [i] };
      });
      sync();
    }
  });

  test("two serializers that saw the key lists in another order", () => {
    const world = createWorld(100);
    const [a, b] = [spawn(world, { first: 1 }), spawn(world, null)];
    const one = createDeltaSerializer(world);
    const replicaOne = deserializeWorld(one.serialize(), createWorld(100));
    world(ObAny, a).o = { second: 1 };
    const two = createDeltaSerializer(world);
    const replicaTwo = deserializeWorld(two.serialize(), createWorld(100));
    world(ObAny, b).o = { first: 2 };
    applyDelta(one.serialize(), replicaOne);
    applyDelta(two.serialize(), replicaTwo);
    for (const replica of [replicaOne, replicaTwo]) {
      expect(replica(ObAny, a).o).toEqual({ second: 1 });
      expect(replica(ObAny, b).o).toEqual({ first: 2 });
    }
  });
});

describe("objects with toJSON", () => {
  test.each([1, 7, 8, 9, 30])("held twice, with %i objects in the result", (count) => {
    const world = createWorld(100);
    const o = { toJSON: () => range(count, (i) => ({ i })) };
    const [a, b] = [spawn(world, o), spawn(world, [o, o])];
    const copy = join(world, "binary");
    expect(copy(ObAny, a).o).toHaveLength(count);
    expect(copy(ObAny, b).o[0]).toBe(copy(ObAny, a).o);
    expect(copy(ObAny, b).o[1]).toBe(copy(ObAny, a).o);
  });
});

describe("broken payloads", () => {
  test("cut off anywhere", () => {
    const world = createWorld(20);
    range(3, (i) => spawn(world, { cut: i, list: [{ cut: "text" }, null] }));
    const bytes = serializeWorld(SerialMode.BINARY, world);
    // The 3 byte header alone is an empty world.
    for (let end = 4; end < bytes.byteLength; end++) {
      expect(() => deserializeWorld(bytes.slice(0, end), createWorld(20)), `${end}`).toThrow();
    }
  });

  test.each(SNAPSHOT_MODES)("a world still loads after one failed (%s)", (mode) => {
    const world = createWorld(20);
    const eid = spawn(world, { after: { failure: 1 } });
    const bytes = serializeWorld(SerialMode.BINARY, world);
    expect(() => deserializeWorld(bytes.slice(0, bytes.byteLength - 3), createWorld(20))).toThrow();
    expect(join(world, mode)(ObAny, eid).o).toEqual({ after: { failure: 1 } });
  });
});

test("short texts that outgrow the buffer", () => {
  const world = createWorld(40000);
  range(40000, (i) => spawn(world, `${i}`.padStart(60, "-")));
  const copy = join(world, "binary");
  const wrong = range(40000, (i) => i).filter((i) => copy(ObAny).store.o[i] !== `${i}`.padStart(60, "-"));
  expect(wrong).toEqual([]);
});

test("an object deleted from the end of a value, then used elsewhere", () => {
  const world = createWorld(20);
  const [x, y] = [{ x: 1 }, { y: 1 }];
  const [a, b] = [spawn(world, { a: x, b: y }), spawn(world, null)];
  const { sync, replica } = link(world);
  sync();
  delete world(ObAny, a).o.b;
  sync();
  world(ObAny, b).o = { c: y };
  sync();
  expect(replica(ObAny, b).o).toEqual({ c: { y: 1 } });
});

describe("the contents of a JSON snapshot", () => {
  const entity = (world: World): any => (serializeWorld(SerialMode.JSON, world) as any).entities[0].components;

  test("holes in arrays", () => {
    const world = createWorld(20);
    const holes = [1, 2, 3];
    delete holes[1];
    const eid = spawn(world, holes);
    const copy = join(world, "json");
    expect(show(copy(ObAny, eid).o)).toBe(show(holes));
    expect(1 in copy(ObAny, eid).o).toBe(false);
  });

  test("undefined values are left out", () => {
    const world = createWorld(20);
    spawn(world, undefined);
    expect(Object.keys(entity(world).ObAny)).toEqual([]);
  });

  test.each([true, false])("a boolean is %s", (flag) => {
    const world = createWorld(20);
    addComponent(world, ObMixed, addEntity(world), { flag, n: 1, v: [1, 2, 3], o: {} });
    expect(entity(world).ObMixed.flag).toBe(flag);
  });

  test("values left behind by a removed component, without the zeros", () => {
    const world = createWorld(20);
    const eid = addEntity(world);
    addComponent(world, ObMixed, eid, { flag: false, n: 5, v: [0, 0, 0], o: {} });
    removeComponent(world, ObMixed, eid);
    const { residual } = serializeWorld(SerialMode.JSON, world) as any;
    expect(residual).toHaveLength(1);
    expect(residual[0].components.ObMixed.n).toBe(5);
    expect(residual[0].components.ObMixed).not.toHaveProperty("v");
  });
});
