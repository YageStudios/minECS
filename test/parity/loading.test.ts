import { afterEach, describe, expect, test } from "vitest";
import { Component, defaultValue, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import { System, SystemImpl } from "../../src/System";
import { SerialMode, type World } from "../../src/Types";
import { addComponent, addEntity, createWorld, hasComponent, removeComponent, removeEntity } from "../../src/World";
import { createDeltaSerializer, serializeWorld } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
import { readLatin1 } from "../../src/BinaryIO";
import { dump, expectSame, join, link, SNAPSHOT_MODES } from "./helpers";

@Component()
class LdPos extends Schema {
  @type("number")
  x: number;

  @type(["float32", 3])
  v: Float32Array;
}

@Component()
class LdData extends Schema {
  @type("object")
  o: any;
}

@Component()
class LdDefaults extends Schema {
  @type("number")
  @defaultValue(7)
  n: number;

  @type(["float32", 3])
  @defaultValue([1, 2, 3])
  v: Float32Array;

  @type("object")
  @defaultValue({ hp: 1 })
  o: any;
}

@Component()
class LdTyped extends Schema {
  @type("object")
  @defaultValue(new Float32Array([1, 2, 3]))
  o: any;
}

@Component()
class LdZed extends Schema {}

@Component()
class LdAux extends Schema {}

@Component("7")
class LdSeven extends Schema {}

const log: string[] = [];

@System(LdPos, LdZed)
class LdFirst extends SystemImpl {
  init(world: World, eid: number) {
    log.push(`first ${eid} [${[...lazyZed(world)]}] [${[...lazyAux(world)]}]`);
  }
}
void LdFirst;

@System(LdZed)
class LdSecond extends SystemImpl {
  init(world: World, eid: number) {
    log.push(`second ${eid} [${[...lazyZed(world)]}] [${[...lazyAux(world)]}]`);
  }
}
void LdSecond;

// Would move if it were sorted in with the systems' queries
const lazyZed = defineQuery([LdAux, LdZed]);
const lazyAux = defineQuery([LdAux]);
const seven = defineQuery([LdSeven]);

describe.each(SNAPSHOT_MODES)("%s snapshots", (mode) => {
  test("ids are reused at the same moment when the joiner was created with more room", () => {
    const host = createWorld(100);
    for (let i = 0; i < 8; i++) addComponent(host, LdPos, addEntity(host), { x: i });
    const peer = join(host, mode, createWorld(4000));
    for (const world of [host, peer]) {
      for (const eid of [1, 3, 5]) removeEntity(world, eid);
    }
    const ids = (world: World) => [addEntity(world), addEntity(world), addEntity(world)];
    const expected = ids(host);
    expect(expected).toContain(5);
    expect(ids(peer)).toEqual(expected);
    expectSame(peer, host);
  });

  test("init hooks see queries created after the world in the same state", () => {
    const host = createWorld(32);
    lazyZed(host);
    lazyAux(host);
    const eid = addEntity(host);
    addComponent(host, LdPos, eid);
    addComponent(host, LdAux, eid);
    const peer = join(host, mode);
    const run = (world: World) => {
      log.length = 0;
      addComponent(world, LdZed, eid);
      return [...log];
    };
    const expected = run(host);
    expect(expected.length).toBe(2);
    expect(run(peer)).toEqual(expected);
    expectSame(peer, host);
  });

  test("queries keep their order when a name looks like a number", () => {
    const host = createWorld(32);
    lazyAux(host);
    seven(host);
    const peer = join(host, mode);
    expect([...peer.queryMap.keys()]).toEqual([...host.queryMap.keys()]);
    expect(serializeWorld(SerialMode.BINARY, peer)).toEqual(serializeWorld(SerialMode.BINARY, host));
  });

  test("two worlds loaded from one payload share nothing", () => {
    const host = createWorld(32);
    const eid = addEntity(host);
    addComponent(host, LdData, eid, { o: { list: [1, 2] } });
    const payload: any = serializeWorld(
      { binary: SerialMode.BINARY, base64: SerialMode.BASE64, json: SerialMode.JSON }[mode] as SerialMode.JSON,
      host,
    );
    const a = deserializeWorld(payload, createWorld(32));
    const b = deserializeWorld(payload, createWorld(32));
    a(LdData, eid).o.list.push(3);
    expect(b(LdData, eid).o.list).toEqual([1, 2]);
    expectSame(deserializeWorld(payload, createWorld(32)), host);
  });
});

describe("misuse and failures", () => {
  test("deserializeWorld rejects a delta instead of loading a partial world", () => {
    const host = createWorld(32);
    const eid = addEntity(host);
    addComponent(host, LdPos, eid, { x: 1 });
    const serializer = createDeltaSerializer(host);
    const replica = deserializeWorld(serializer.serialize(), createWorld(32));
    host(LdPos, eid).x = 2;
    const delta = serializer.serialize();
    const before = dump(replica);
    expect(() => deserializeWorld(delta, replica)).toThrow(/delta/);
    expect(dump(replica)).toEqual(before);
    applyDelta(delta, replica);
    expectSame(replica, host);
  });

  const failing = () => {
    const state = { fail: true };
    const value = {
      toJSON() {
        if (state.fail) throw new Error("not now");
        return { ok: 1 };
      },
    };
    return { state, value };
  };

  test("a delta that could not be serialized loses no changes", () => {
    const host = createWorld(32);
    const eids = Array.from({ length: 4 }, () => addEntity(host));
    for (const eid of eids) {
      addComponent(host, LdPos, eid, { x: 5 });
      addComponent(host, LdData, eid, { o: { n: eid } });
    }
    const { replica, serializer, send, sync } = link(host);
    sync();
    const { state, value } = failing();
    host(LdPos, eids[0]).x = 6;
    host(LdPos, eids[1]).v[1] = 3;
    host(LdData, eids[0]).o = "changed";
    host(LdData, eids[1]).o = value;
    addComponent(host, LdZed, eids[2]);
    removeEntity(host, eids[3]);
    expect(() => serializer.serialize()).toThrow("not now");
    // Back to the value the replica already has
    host(LdPos, eids[0]).x = 0;
    host(LdPos, eids[1]).v[1] = 0;
    host(LdData, eids[0]).o = undefined;
    state.fail = false;
    send();
    expect(replica(LdData, eids[1]).o).toEqual({ ok: 1 });
    host(LdData, eids[1]).o = replica(LdData, eids[1]).o;
    sync();
    expect(hasComponent(replica, LdZed, eids[2])).toBe(true);
    const idle = sync();
    host(LdPos, eids[0]).x = 1;
    expect(sync() - idle).toBeLessThan(30);
  });

  test("a first payload that could not be serialized is followed by a full one", () => {
    const host = createWorld(32);
    const eid = addEntity(host);
    const { state, value } = failing();
    addComponent(host, LdPos, eid, { x: 5 });
    addComponent(host, LdData, eid);
    host(LdData, eid).o = value;
    const serializer = createDeltaSerializer(host);
    expect(() => serializer.serialize()).toThrow("not now");
    state.fail = false;
    const replica = deserializeWorld(serializer.serialize(), createWorld(32));
    expect(replica(LdPos, eid).x).toBe(5);
    expect(replica(LdData, eid).o).toEqual({ ok: 1 });
  });

  test("what a JSON snapshot clears in a tracked world is cleared in its replicas", () => {
    const host = createWorld(32);
    const { sync } = link(host);
    const eid = addEntity(host);
    addComponent(host, LdPos, eid, { x: 5, v: [1, 2, 3] });
    addComponent(host, LdData, eid, { o: { a: 1 } });
    sync();
    const bare = createWorld(32);
    addEntity(bare);
    deserializeWorld(serializeWorld(SerialMode.JSON, bare), host);
    sync();
  });

  test("0 to -0 in a column that holds any value", () => {
    const host = createWorld(32);
    const eid = addEntity(host);
    addComponent(host, LdData, eid);
    const { replica, sync } = link(host);
    host(LdData, eid).o = 0;
    sync();
    host(LdData, eid).o = -0;
    sync();
    expect(Object.is(replica(LdData, eid).o, -0)).toBe(true);
  });

  test("a -0 left behind by a removed component is in a JSON snapshot object", () => {
    const host = createWorld(32);
    const eid = addEntity(host);
    addComponent(host, LdPos, eid, { x: -0 });
    removeComponent(host, LdPos, eid);
    expectSame(deserializeWorld(serializeWorld(SerialMode.JSON, host), createWorld(32)), host);
  });

  test("addComponent that throws halfway through its writes", () => {
    const host = createWorld(32);
    const eid = addEntity(host);
    const { sync } = link(host);
    sync();
    const bad = { x: 9, v: [1, 2, 3, 4, 5] };
    expect(() => addComponent(host, LdPos, eid, bad as any)).toThrow();
    sync();
    addComponent(host, LdPos, eid, undefined, false);
    sync();
  });
});

describe("values and text", () => {
  const native = Object.getOwnPropertyDescriptor(Uint8Array, "fromBase64");
  afterEach(() => {
    if (native) Object.defineProperty(Uint8Array, "fromBase64", native);
    else delete (Uint8Array as any).fromBase64;
  });

  test.each(["native", "missing", "strict"])("base64 text in any spelling (%s decoder)", (decoder) => {
    if (decoder === "missing") delete (Uint8Array as any).fromBase64;
    if (decoder === "strict") {
      const fromBase64 = () => {
        throw new SyntaxError("not base64");
      };
      Object.defineProperty(Uint8Array, "fromBase64", { value: fromBase64, configurable: true });
    }
    const host = createWorld(32);
    for (let i = 0; i < 9; i++) {
      const eid = addEntity(host);
      addComponent(host, LdPos, eid, { x: -1 / (i + 3), v: [i, -i, 0.1] });
      addComponent(host, LdData, eid, { o: { text: "\u00ff\u00fe?>".repeat(i) } });
      const text = serializeWorld(SerialMode.BASE64, host);
      const half = text.length >> 1;
      for (const spelling of [
        text,
        text.replace(/=/g, ""),
        text.replace(/\+/g, "-").replace(/\//g, "_"),
        `${text.slice(0, half)}\n \t${text.slice(half)}`,
        `${text.slice(0, half)}!${text.slice(half)}`,
      ]) {
        expectSame(deserializeWorld(spelling, createWorld(32)), host);
      }
    }
  });

  test.each([0, 1, 63, 64, 65, 8192, 8193])("text of %i characters", (length) => {
    const text = Array.from({ length }, (_, i) => String.fromCharCode((i * 7) % 256)).join("");
    const host = createWorld(32);
    const eid = addEntity(host);
    addComponent(host, LdData, eid, { o: { text, last: 1 } });
    for (const mode of SNAPSHOT_MODES) {
      expect(join(host, mode)(LdData, eid).o).toEqual({ text, last: 1 });
    }
  });

  test("text cut off by the end of the payload", () => {
    const bytes = new Uint8Array([97, 98, 99]);
    expect(readLatin1(bytes, 0, 3)).toBe("abc");
    expect(readLatin1(bytes, 1, 5)).toBe("bc");
    expect(readLatin1(bytes, 1, 100)).toBe("bc");
  });

  test.each([32, 70000])("a missing id in a query list of a world of size %i", (size) => {
    const host = createWorld(size);
    const eid = addEntity(host);
    addComponent(host, LdZed, eid);
    host.queryMap.get("LdZed")!.reset([eid, -1]);
    const peer = deserializeWorld(serializeWorld(SerialMode.BINARY, host), createWorld(size));
    expect([...peer.queryMap.get("LdZed")!.dense]).toEqual([eid, -1]);
  });

  test("holes in arrays", () => {
    const holes: any[] = [undefined, 1, 2];
    delete holes[1];
    holes.length = 6;
    const host = createWorld(32);
    const eid = addEntity(host);
    addComponent(host, LdData, eid);
    host(LdData, eid).o = [holes, new Array(3), [], [1]];
    expectSame(deserializeWorld(serializeWorld(SerialMode.BINARY, host), createWorld(32)), host);
  });
});

describe("defaults in JSON snapshots", () => {
  const snapshot = (components: any) => {
    const host = createWorld(32);
    addComponent(host, LdDefaults, addEntity(host));
    const payload: any = JSON.parse(JSON.stringify(serializeWorld(SerialMode.JSON, host)));
    payload.entities[0].components = components;
    return payload;
  };
  const values = (world: World) => {
    const { n, v, o } = world(LdDefaults).store as any;
    return { n: n[0], v: [...v[0]], o: o[0] };
  };

  test.each([
    [{}, { n: 7, v: [1, 2, 3], o: { hp: 1 } }],
    [{ n: 2 }, { n: 2, v: [1, 2, 3], o: { hp: 1 } }],
    [
      { v: [9], o: null },
      { n: 7, v: [9, 2, 3], o: null },
    ],
  ])("%j", (data, expected) => {
    const world = deserializeWorld(snapshot({ LdDefaults: data }), createWorld(32));
    expect(values(world)).toEqual(expected);
  });

  test("loaded entities do not share a default", () => {
    const payload = snapshot({ LdDefaults: {} });
    const [a, b] = [0, 1].map(() => deserializeWorld(payload, createWorld(32))(LdDefaults).store as any);
    expect(a.o[0]).not.toBe(b.o[0]);
  });

  test("a value that cannot be written leaves the defaults after it", () => {
    const world = createWorld(32);
    const payload = snapshot({ LdDefaults: { v: [4], unknown: 1, n: 2, o: null } });
    expect(() => deserializeWorld(payload, world)).toThrow();
    expect(values(world)).toEqual({ n: 7, v: [4, 2, 3], o: { hp: 1 } });
  });

  test("entities loaded into one world do not share a default", () => {
    const payload = snapshot({ LdDefaults: {} });
    const host = createWorld(32);
    addEntity(host);
    addEntity(host);
    const two: any = JSON.parse(JSON.stringify(serializeWorld(SerialMode.JSON, host)));
    two.entities = [0, 1].map((entityId) => ({ ...payload.entities[0], entityId }));
    const { o } = deserializeWorld(two, createWorld(32))(LdDefaults).store as any;
    expect(o[0]).toEqual({ hp: 1 });
    expect(o[1]).toEqual({ hp: 1 });
    expect(o[0]).not.toBe(o[1]);
  });

  test("a plain array replaces a typed array default", () => {
    const world = deserializeWorld(snapshot({ LdTyped: { o: [9] } }), createWorld(32));
    const { o } = world(LdTyped).store as any;
    expect(o[0]).toEqual([9]);
  });

  test("an entity listed twice, broken the second time, keeps what it had", () => {
    const world = createWorld(32);
    const payload = snapshot({ LdDefaults: { n: 2, o: { hp: 5 } } });
    payload.entities.push({ ...payload.entities[0], components: { LdDefaults: { v: [4], unknown: 1 } } });
    expect(() => deserializeWorld(payload, world)).toThrow();
    expect(values(world)).toEqual({ n: 2, v: [4, 2, 3], o: { hp: 5 } });
  });

  test("a delta after a failed load has what was loaded", () => {
    const world = createWorld(32);
    const eid = addEntity(world);
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(32));
    expect(() => deserializeWorld(snapshot({ LdDefaults: { n: 2, unknown: 1 } }), world)).toThrow();
    applyDelta(serializer.serialize(), replica);
    expect(hasComponent(replica, LdDefaults, eid)).toBe(hasComponent(world, LdDefaults, eid));
    expect(values(replica)).toEqual(values(world));
    expect(values(replica).n).toBe(2);
  });
});
