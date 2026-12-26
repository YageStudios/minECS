import { describe, expect, test } from "vitest";
import { Component, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import { System, SystemImpl } from "../../src/System";
import { SerialMode, type World } from "../../src/Types";
import { addComponent, addEntity, createWorld, hasComponent, removeComponent, removeEntity } from "../../src/World";
import { createDeltaSerializer, serializeWorld } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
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
