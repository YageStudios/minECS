// An object held in several places must stay one object on every peer
import { describe, expect, test } from "vitest";
import { Component, defaultValue, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import type { World } from "../../src/Types";
import { SerialMode } from "../../src/Types";
import { addComponent, addEntity, createWorld, disableComponent, removeComponent, removeEntity } from "../../src/World";
import { createDeltaSerializer, serializeWorld } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
import { Reader } from "../../src/BinaryIO";
import { readValue } from "../../src/ValueCodec";
import type { SnapshotMode } from "./helpers";
import { expectSame, join, link, SNAPSHOT_MODES } from "./helpers";

@Component()
class ShA extends Schema {
  @type("object")
  o: any;

  @type("object")
  p: any;

  @type(["number"])
  list: number[];
}

@Component()
class ShB extends Schema {
  @type("object")
  o: any;
}

@Component()
class ShDefault extends Schema {
  @type(["number"])
  @defaultValue([1, 2])
  list: number[];
}

const spawn = (world: World, values: any = {}) => {
  const eid = addEntity(world);
  addComponent(world, ShA, eid);
  Object.assign(world(ShA, eid), values);
  return eid;
};

const editBoth = (a: World, b: World, edit: (world: World) => void) => {
  edit(a);
  edit(b);
  expectSame(b, a);
};

describe.each(SNAPSHOT_MODES)("a joiner from a %s snapshot shares what the host shares", (mode: SnapshotMode) => {
  const joined = (host: World) => {
    const peer = join(host, mode);
    expectSame(peer, host);
    return peer;
  };

  test("one object held by two entities", () => {
    const host = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(host, { o });
    const b = spawn(host, { o });
    const peer = joined(host);
    editBoth(host, peer, (w) => (w(ShA, a).o.hp = 9));
    expect(peer(ShA, b).o.hp).toBe(9);
  });

  test("one object held by two fields of an entity", () => {
    const host = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(host, { o, p: o });
    const peer = joined(host);
    editBoth(host, peer, (w) => (w(ShA, a).p.hp = 9));
    expect(peer(ShA, a).o).toBe(peer(ShA, a).p);
  });

  test("one object held by two components", () => {
    const host = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(host, { o });
    addComponent(host, ShB, a, { o });
    const peer = joined(host);
    editBoth(host, peer, (w) => (w(ShB, a).o.hp = 9));
    expect(peer(ShA, a).o.hp).toBe(9);
  });

  test("an array column", () => {
    const host = createWorld(20);
    const list = [1, 2];
    const a = spawn(host, { list });
    const b = spawn(host, { list });
    const peer = joined(host);
    editBoth(host, peer, (w) => w(ShA, a).list.push(3));
    expect(peer(ShA, b).list).toEqual([1, 2, 3]);
  });

  test("an object nested in two different values", () => {
    const host = createWorld(20);
    const target = { hp: 1 };
    const a = spawn(host, { o: { deep: [target] } });
    const b = spawn(host, { p: { target } });
    const peer = joined(host);
    editBoth(host, peer, (w) => (w(ShA, a).o.deep[0].hp = 9));
    expect(peer(ShA, b).p.target.hp).toBe(9);
  });

  test("an object that is a value itself and part of another", () => {
    const host = createWorld(20);
    const target = { hp: 1 };
    const a = spawn(host, { o: target });
    const b = spawn(host, { o: { target } });
    const peer = joined(host);
    editBoth(host, peer, (w) => (w(ShA, b).o.target.hp = 9));
    expect(peer(ShA, a).o.hp).toBe(9);
  });

  test("an object that comes up twice in one value", () => {
    const host = createWorld(20);
    const item = { n: 1 };
    const a = spawn(host, { o: { left: item, right: item, all: [item, item] } });
    const peer = joined(host);
    editBoth(host, peer, (w) => (w(ShA, a).o.right.n = 2));
    expect(peer(ShA, a).o.all[1].n).toBe(2);
  });

  test("Map keys, Map values and Set members", () => {
    const host = createWorld(20);
    const item = { n: 1 };
    const a = spawn(host, {
      o: new Map<any, any>([
        [item, 1],
        ["v", item],
      ]),
      p: new Set([item]),
    });
    const b = spawn(host, { o: item });
    const peer = joined(host);
    editBoth(host, peer, (w) => (w(ShA, b).o.n = 2));
    expect(peer(ShA, a).o.get("v").n).toBe(2);
    expect(peer(ShA, a).p.has(peer(ShA, b).o)).toBe(true);
    expect(peer(ShA, a).o.has(peer(ShA, b).o)).toBe(true);
  });

  test("Maps, Sets, typed arrays and Dates themselves", () => {
    const host = createWorld(20);
    const parts = { m: new Map([["k", 1]]), s: new Set([1]), t: new Float32Array(2), d: new Date(5) };
    const a = spawn(host, { o: { ...parts } });
    const b = spawn(host, { o: { ...parts } });
    const peer = joined(host);
    editBoth(host, peer, (w) => {
      const { m, s, t, d } = w(ShA, a).o;
      m.set("k", 2);
      s.add(2);
      t[1] = 1.5;
      d.setTime(6);
    });
    expect(peer(ShA, b).o.t[1]).toBe(1.5);
    expect(peer(ShA, b).o.d.getTime()).toBe(6);
  });

  test("an object that contains itself, and two that contain each other", () => {
    const host = createWorld(20);
    const self: any = { n: 1 };
    self.self = self;
    const left: any = [];
    const right = { left };
    left.push(right);
    const map = new Map<any, any>();
    map.set("me", map);
    const a = spawn(host, { o: self, p: left });
    const b = spawn(host, { o: right, p: map });
    const peer = joined(host);
    expect(peer(ShA, a).o.self).toBe(peer(ShA, a).o);
    expect(peer(ShA, a).p[0]).toBe(peer(ShA, b).o);
    expect(peer(ShA, b).p.get("me")).toBe(peer(ShA, b).p);
  });

  test("values left behind by a removed component, a disabled one and a removed entity", () => {
    const host = createWorld(20);
    const o = { hp: 1 };
    const [a, b, c, d] = [0, 0, 0, 0].map(() => spawn(host, { o }));
    removeComponent(host, ShA, a);
    disableComponent(host, ShA, b);
    removeEntity(host, c);
    const peer = joined(host);
    editBoth(host, peer, (w) => {
      w(ShA, d).o.hp = 9;
      addComponent(w, ShA, a, undefined, false);
    });
    expect(peer(ShA, a).o.hp).toBe(9);
  });

  test("equal objects that are not the same one stay separate", () => {
    const host = createWorld(20);
    const a = spawn(host, { o: { hp: 1 }, p: { hp: 1 }, list: [1] });
    const b = spawn(host, { o: { hp: 1 }, list: [1] });
    const c = addEntity(host);
    const d = addEntity(host);
    addComponent(host, ShDefault, c);
    addComponent(host, ShDefault, d);
    const peer = joined(host);
    editBoth(host, peer, (w) => {
      w(ShA, a).o.hp = 9;
      w(ShDefault, c).list.push(3);
    });
    expect(peer(ShA, b).o.hp).toBe(1);
    expect(peer(ShDefault, d).list).toEqual([1, 2]);
  });

  test("host and joiner produce the same bytes", () => {
    const host = createWorld(20);
    const o = { inner: [1] };
    spawn(host, { o, p: o.inner });
    spawn(host, { o: [o, o] });
    const peer = joined(host);
    expect(serializeWorld(SerialMode.BINARY, peer)).toEqual(serializeWorld(SerialMode.BINARY, host));
  });

  test("two worlds loaded from one payload share nothing with each other or the host", () => {
    const host = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(host, { o, p: o });
    const payload: any = serializeWorld(
      { binary: SerialMode.BINARY, base64: SerialMode.BASE64, json: SerialMode.JSON }[mode] as any,
      host,
    );
    const one = deserializeWorld(payload, createWorld(20));
    const two = deserializeWorld(payload, createWorld(20));
    one(ShA, a).o.hp = 5;
    expect(one(ShA, a).p.hp).toBe(5);
    expect(two(ShA, a).p.hp).toBe(1);
    expect(host(ShA, a).p.hp).toBe(1);
  });
});

describe("JSON snapshots as text", () => {
  const throughText = (host: World) =>
    deserializeWorld(JSON.parse(JSON.stringify(serializeWorld(SerialMode.JSON, host))), createWorld(host.size));

  test("sharing survives", () => {
    const host = createWorld(20);
    const o = { hp: 1, parts: [{ n: 1 }] };
    const a = spawn(host, { o, p: { again: o } });
    const b = spawn(host, { o: o.parts[0], list: [1] });
    const gone = spawn(host, { o });
    removeComponent(host, ShA, gone);
    const peer = throughText(host);
    expectSame(peer, host);
    editBoth(host, peer, (w) => (w(ShA, b).o.n = 2));
    expect(peer(ShA, a).p.again.parts[0].n).toBe(2);
  });

  test("a payload without shared objects looks as it did before", () => {
    const host = createWorld(20);
    spawn(host, { o: { hp: 1 } });
    expect(Object.keys(serializeWorld(SerialMode.JSON, host))).not.toContain("shared");
  });
});

describe("delta replicas share what the source shares", () => {
  test("an edit through one holder reaches the others", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(world, { o });
    const b = spawn(world, { o });
    const { replica, sync } = link(world);
    sync();
    world(ShA, a).o.hp = 9;
    sync();
    expect(replica(ShA, b).o.hp).toBe(9);
    world(ShA, b).o.hp = 10;
    sync();
    expect(replica(ShA, a).o.hp).toBe(10);
  });

  test("an edit to a nested shared object", () => {
    const world = createWorld(20);
    const target = { hp: 1 };
    const a = spawn(world, { o: { deep: [target] } });
    spawn(world, { p: new Map([["t", target]]) });
    const { sync } = link(world);
    sync();
    world(ShA, a).o.deep[0].hp = 2;
    sync();
  });

  test("sharing that starts later", () => {
    const world = createWorld(20);
    const a = spawn(world, { o: { hp: 1 } });
    const b = spawn(world);
    const { sync } = link(world);
    sync();
    world(ShA, b).o = world(ShA, a).o;
    sync();
    world(ShA, b).p = [world(ShA, a).o];
    sync();
    world(ShA, a).o.hp = 5;
    sync();
  });

  test("sharing that starts where an equal copy was", () => {
    const world = createWorld(20);
    const a = spawn(world, { o: { hp: 1 } });
    const b = spawn(world, { o: { hp: 1 } });
    const { replica, sync } = link(world);
    sync();
    world(ShA, b).o = world(ShA, a).o;
    sync();
    expect(replica(ShA, b).o).toBe(replica(ShA, a).o);
  });

  test("sharing that ends with an equal copy", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(world, { o });
    const b = spawn(world, { o });
    const { replica, sync } = link(world);
    sync();
    world(ShA, b).o = { hp: 1 };
    sync();
    world(ShA, a).o.hp = 2;
    sync();
    expect(replica(ShA, b).o.hp).toBe(1);
  });

  test("an object edited through one holder, which then drops it", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(world, { o });
    const b = spawn(world, { o });
    const { replica, sync } = link(world);
    sync();
    world(ShA, a).o.hp = 9;
    world(ShA, a).o = null;
    sync();
    expect(replica(ShA, b).o.hp).toBe(9);
  });

  test("a chain of holders, edited at one end", () => {
    const world = createWorld(20);
    const x = { n: 1 };
    const y = { n: 1 };
    const z = { n: 1 };
    const a = spawn(world, { o: { x } });
    spawn(world, { o: { x, y } });
    spawn(world, { o: { y, z } });
    const d = spawn(world, { o: { z } });
    const { sync } = link(world);
    sync();
    world(ShA, a).o.x.n = 2;
    sync();
    world(ShA, d).o.z.n = 3;
    sync();
    world(ShA, d).o.z = z;
    world(ShA, a).o.x = z;
    sync();
    z.n = 4;
    void world(ShA, a).o;
    sync();
  });

  test("a third holder that joins two that already share", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const c = spawn(world, { o: { hp: 1 } });
    const a = spawn(world, { o });
    spawn(world, { o });
    const { sync } = link(world);
    sync();
    world(ShA, c).o = world(ShA, a).o;
    sync();
    world(ShA, c).o.hp = 3;
    sync();
  });

  test("a component or an entity removed while its object is shared", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(world, { o });
    const b = spawn(world, { o });
    const c = spawn(world, { o });
    const { sync } = link(world);
    sync();
    removeComponent(world, ShA, b);
    removeEntity(world, c);
    sync();
    world(ShA, a).o.hp = 2;
    sync();
    addComponent(world, ShA, b, undefined, false);
    sync();
    world(ShA, b).o.hp = 3;
    sync();
  });

  test("an object that contains itself", () => {
    const world = createWorld(20);
    const a = spawn(world, { o: { n: 1 } });
    const { sync } = link(world);
    sync();
    world(ShA, a).o.self = world(ShA, a).o;
    sync();
    world(ShA, a).o.n = 2;
    sync();
  });

  test("a frame that only reads shared objects costs what an idle one does", () => {
    const world = createWorld(20);
    const o = { inner: { hp: 1 } };
    const a = spawn(world, { o });
    const b = spawn(world, { o: { again: o.inner } });
    const { sync } = link(world);
    sync();
    sync();
    const idle = sync();
    void world(ShA, a).o;
    expect(sync()).toBe(idle);
    void world(ShA, b).o;
    expect(sync()).toBe(idle);
    world(ShA, b).o.again.hp = 2;
    expect(sync()).toBeGreaterThan(idle);
    expect(sync()).toBe(idle);
  });

  test("many places that start to hold parts of one large value do not encode it once each", () => {
    const world = createWorld(100);
    let encoded = 0;
    const parts = Array.from({ length: 40 }, (_, hp) => ({ hp }));
    const counter = { toJSON: () => (encoded++, "counted") };
    const large = spawn(world, { o: [counter, ...parts] });
    const others = parts.map(() => spawn(world));
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(100));
    others.forEach((eid, i) => (world(ShA, eid).o = [parts[parts.length - 1 - i]]));
    encoded = 0;
    applyDelta(serializer.serialize(), replica);
    expect(encoded).toBeLessThan(5);
    others.forEach((eid, i) => {
      expect(replica(ShA, eid).o[0]).toBe(replica(ShA, large).o[parts.length - i]);
      expect(replica(ShA, eid).o[0]).toEqual({ hp: parts.length - 1 - i });
    });
  });

  test("a relay, a second serializer and a joiner", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(world, { o });
    const b = spawn(world, { o });
    const first = link(world);
    first.sync();
    const relay = link(first.replica);
    relay.sync();
    world(ShA, a).o.hp = 2;
    first.sync();
    relay.sync();
    const second = link(world);
    second.sync();
    world(ShA, b).o.hp = 3;
    first.sync();
    second.sync();
    relay.sync();
    expectSame(join(world), world);
    expectSame(relay.replica, world);
  });

  test("a snapshot loaded into the source", () => {
    const world = createWorld(20);
    spawn(world, { o: { hp: 1 } });
    const { sync } = link(world);
    sync();
    const other = createWorld(20);
    const o = { hp: 5 };
    const a = spawn(other, { o });
    spawn(other, { o });
    deserializeWorld(serializeWorld(SerialMode.BINARY, other), world);
    sync();
    world(ShA, a).o.hp = 6;
    sync();
  });

  test("a serializer that is reset", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const a = spawn(world, { o });
    const b = spawn(world, { o });
    const serializer = createDeltaSerializer(world);
    serializer.serialize();
    world(ShA, b).o = { hp: 1 };
    serializer.reset();
    const replica = deserializeWorld(serializer.serialize(), createWorld(20));
    expectSame(replica, world);
    world(ShA, a).o.hp = 2;
    applyDelta(serializer.serialize(), replica);
    expectSame(replica, world);
  });

  test("a delta that could not be serialized", () => {
    const world = createWorld(20);
    const o: any = { hp: 1 };
    const a = spawn(world, { o });
    const b = spawn(world, { o });
    const c = spawn(world, { o: { hp: 1 } });
    const { sync, serializer } = link(world);
    sync();
    world(ShA, a).o.hp = 2;
    world(ShA, c).o = world(ShA, a).o;
    world(ShA, b).p = {
      toJSON() {
        throw new Error("not now");
      },
    };
    expect(() => serializer.serialize()).toThrow("not now");
    world(ShA, b).p = null;
    sync();
    world(ShA, c).o.hp = 3;
    sync();
  });

  test("an object edited through one holder, which then holds another", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const [a, b] = [spawn(world, { o }), spawn(world, { o })];
    const { sync, replica } = link(world);
    sync();
    world(ShA, a).o.hp = 2;
    world(ShA, a).o = { other: true };
    sync();
    expect(replica(ShA, b).o).toEqual({ hp: 2 });
    world(ShA, b).o.hp = 3;
    sync();
  });

  test("an object passed on without reading it from its holder, then edited", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const [a, b] = [spawn(world, { o }), spawn(world)];
    const { sync, replica } = link(world);
    sync();
    world(ShA, b).o = o;
    world(ShA, b).o.hp = 2;
    sync();
    expect(replica(ShA, a).o).toEqual({ hp: 2 });
  });

  test.each([null, undefined, { other: true }])("a holder that lets go for %j, after which sharing goes on", (next) => {
    const world = createWorld(20);
    const o = { hp: 1 };
    const [a, b, c] = [spawn(world, { o }), spawn(world, { o }), spawn(world)];
    const { sync } = link(world);
    sync();
    world(ShA, a).o = next;
    sync();
    world(ShA, b).o.hp = 2;
    sync();
    world(ShA, c).o = world(ShA, b).o;
    sync();
    world(ShA, c).o.hp = 3;
    sync();
  });

  test("a delta that failed after it had got to a holder that was not touched itself", () => {
    const world = createWorld(20);
    const o = { hp: 1 };
    let fails = false;
    const part = {
      toJSON() {
        if (fails) throw new Error("not now");
        return "part";
      },
    };
    const [a, b, c] = [spawn(world, { o }), spawn(world, { o }), spawn(world, { o: [o, part] })];
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(20));
    world(ShA, a).o.hp = 2;
    fails = true;
    expect(() => serializer.serialize()).toThrow("not now");
    fails = false;
    applyDelta(serializer.serialize(), replica);
    expect(replica(ShA, b).o).toEqual({ hp: 2 });
    expect(replica(ShA, a).o).toBe(replica(ShA, b).o);
    expect(replica(ShA, c).o[0]).toBe(replica(ShA, b).o);
  });

  test("a part of a value with toJSON objects, Map keys and cycles in front of it", () => {
    const world = createWorld(20);
    const [key, last] = [{ key: 1 }, { last: 1 }];
    const loop: any = {};
    loop.self = loop;
    const converted = { toJSON: () => ({ from: "json" }) };
    const a = spawn(world, { o: [converted, new Map([[key, {}]]), loop, last] });
    const b = spawn(world);
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(20));
    world(ShA, b).o = last;
    world(ShA, b).p = [key, loop];
    applyDelta(serializer.serialize(), replica);
    const [, map, copy, end] = replica(ShA, a).o;
    expect(replica(ShA, b).o).toBe(end);
    expect(end).toEqual({ last: 1 });
    expect(replica(ShA, b).p[0]).toBe([...map.keys()][0]);
    expect(replica(ShA, b).p[1]).toBe(copy);
    expect(copy.self).toBe(copy);
  });

  test("components that got another order from a loaded snapshot", () => {
    // Registered on first use, so in another order than in the loaded world
    const build = (order: (typeof ShA | typeof ShB)[]) => {
      const world = createWorld(20, { components: [order[0]] });
      const eid = addEntity(world);
      order.forEach((component) => addComponent(world, component as typeof ShA, eid, {}));
      return world;
    };
    const world = build([ShA, ShB]);
    world(ShA, 0).o = { hp: 1 };
    const { sync } = link(world, build([ShA, ShB]));
    sync();
    const other = build([ShB, ShA]);
    other(ShB, 0).o = { hp: 5 };
    deserializeWorld(serializeWorld(SerialMode.BINARY, other), world);
    expect([...world.componentMap.keys()]).toEqual([ShB, ShA]);
    sync();
    world(ShA, 0).o = world(ShB, 0).o;
    sync();
    world(ShA, 0).o.hp = 6;
    sync();
  });

  test("a replica that missed a delta says so instead of losing an object", () => {
    const world = createWorld(20);
    const [a, b] = [spawn(world), spawn(world)];
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(20));
    world(ShA, a).o = { hp: 1 };
    serializer.serialize();
    world(ShA, b).o = world(ShA, a).o;
    const delta = serializer.serialize();
    expect(() => applyDelta(delta, replica)).toThrow("was one skipped?");
  });

  test("a replica that missed a delta before one with whole lists", () => {
    const world = createWorld(20);
    const [a, b] = [spawn(world), spawn(world)];
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(20));
    const o = { hp: 1 };
    world(ShA, a).o = o;
    serializer.serialize();
    world(ShA, b).o = o;
    defineQuery([ShA, ShB])(world);
    const delta = serializer.serialize();
    expect(() => applyDelta(delta, replica)).toThrow("does not have; was one skipped?");
  });
});

describe("objects that are converted", () => {
  test.each(["binary", "base64"] as const)("one with toJSON held twice arrives as one (%s)", (mode) => {
    const host = createWorld(20);
    const o = { toJSON: () => ({ hp: 1 }) };
    const [a, b] = [spawn(host, { o }), spawn(host, { o })];
    const peer = join(host, mode);
    expect(peer(ShA, a).o).toEqual({ hp: 1 });
    expect(peer(ShA, a).o).toBe(peer(ShA, b).o);
  });

  test("a class instance in a JSON snapshot that stays in memory keeps its class", () => {
    let calls = 0;
    class Unit {
      constructor(public hp: number) {}
      set armor(_: number) {
        calls++;
      }
    }
    const unit = new Unit(3);
    Object.defineProperty(unit, "armor", { value: 7, writable: true, enumerable: true, configurable: true });
    const host = createWorld(20);
    const a = spawn(host, { o: unit, p: unit });
    const copy = deserializeWorld(serializeWorld(SerialMode.JSON, host), createWorld(20))(ShA, a).o;
    expect(copy).toBeInstanceOf(Unit);
    expect(copy).not.toBe(unit);
    expect({ ...copy }).toEqual({ hp: 3, armor: 7 });
    expect(calls).toBe(0);
  });

  test("a payload that refers to an object it does not contain", () => {
    const bytes = new Uint8Array([14, 5]);
    expect(() => readValue(new Reader(new DataView(bytes.buffer), bytes, 0))).toThrow("broken object reference");
  });
});
