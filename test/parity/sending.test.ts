import { afterEach, describe, expect, test } from "vitest";
import { Component, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { SerialMode } from "../../src/Types";
import { addComponent, addEntity, createWorld } from "../../src/World";
import { createDeltaSerializer, serializeWorld } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";
import { expectSame, join, link, SNAPSHOT_MODES } from "./helpers";

const TYPES = ["int8", "uint8", "int16", "uint16", "int32", "uint32", "float32", "float64"] as const;

class SeOne extends Schema {
  [name: string]: any;
}
TYPES.forEach((name) => type(name)(SeOne.prototype, name));
Component()(SeOne);

class SeThree extends Schema {
  [name: string]: any;
}
TYPES.forEach((name) => type([name, 3])(SeThree.prototype, name));
Component()(SeThree);

// Columns of one type share a buffer, so in worlds of an odd size the later ones do not start on a whole word.
class SeOdd extends Schema {
  [name: string]: any;
}
const ODD = (["int8", "uint8", "int16", "uint16"] as const).flatMap((name) => [0, 1, 2].map((n) => [name, n] as const));
ODD.forEach(([name, n]) => type([name, 3])(SeOdd.prototype, name + n));
Component()(SeOdd);

const VALUES: Record<(typeof TYPES)[number], number[]> = {
  int8: [-128, 127, -1],
  uint8: [255, 128, 1],
  int16: [-32768, 32767, -256],
  uint16: [65535, 32768, 256],
  int32: [-(2 ** 31), 2 ** 31 - 1, -65536],
  uint32: [2 ** 32 - 1, 2 ** 31, 65536],
  float32: [-0, 1.5, NaN],
  float64: [-0, 1e300, -Infinity],
};

const filled = (size: number) => {
  const world = createWorld(size);
  for (let i = 0; i < size; i++) {
    const eid = addEntity(world);
    addComponent(world, SeOne, eid);
    addComponent(world, SeThree, eid);
  }
  return world;
};

describe("numbers", () => {
  // Zeros in front are skipped in whole words, which end in the middle of an entity for small types.
  test.each([1, 2, 3, 5, 8, 13])("one value anywhere in a world of %i entities", (size) => {
    for (let eid = 0; eid < size; eid++) {
      for (let at = 0; at < 3; at++) {
        const world = filled(size);
        TYPES.forEach((name) => {
          world(SeOne, eid)[name] = VALUES[name][at];
          world(SeThree, eid)[name][at] = VALUES[name][at];
        });
        SNAPSHOT_MODES.forEach((mode) => {
          const peer = join(world, mode);
          TYPES.forEach((name) => {
            expect(peer(SeOne, eid)[name]).toBe(VALUES[name][at]);
            expect(peer(SeThree, eid)[name][at]).toBe(VALUES[name][at]);
          });
        });
        const { sync, replica } = link(world);
        sync();
        TYPES.forEach((name) => expect(replica(SeThree, eid)[name][at]).toBe(VALUES[name][at]));
      }
    }
  });

  test.each([1, 3, 5])("array columns that start in the middle of a word (%i entities)", (size) => {
    const world = createWorld(size, { components: [SeOdd] });
    for (let i = 0; i < size; i++) addComponent(world, SeOdd, addEntity(world));
    const eid = size - 1;
    ODD.forEach(([name, n]) => (world(SeOdd, eid)[name + n][n] = VALUES[name][n]));
    SNAPSHOT_MODES.forEach((mode) => {
      const peer = join(world, mode, createWorld(size, { components: [SeOdd] }));
      ODD.forEach(([name, n]) => expect(peer(SeOdd, eid)[name + n][n]).toBe(VALUES[name][n]));
    });
    const { sync, replica } = link(world, createWorld(size, { components: [SeOdd] }));
    sync();
    ODD.forEach(([name, n]) => expect(replica(SeOdd, eid)[name + n][n]).toBe(VALUES[name][n]));
  });

  test("a world without room for entities", () => {
    const world = createWorld(0, { components: [SeOne, SeThree] });
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(0, { components: [SeOne, SeThree] }));
    applyDelta(serializer.serialize(), replica);
    expect([...replica.entitySparseSet.dense]).toEqual([]);
  });

  test("a list that outgrows the buffer in one run", () => {
    const [size, count] = [600000, 500000];
    const world = createWorld(size, { components: [], systems: [] });
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(size, { components: [], systems: [] }));
    // The delta after a full payload still has whole lists.
    applyDelta(serializer.serialize(), replica);
    for (let i = 0; i < count; i++) addEntity(world);
    applyDelta(serializer.serialize(), replica);
    const [sent, received] = [world, replica].map((w) => Uint32Array.from(w.entitySparseSet.dense));
    expect(received.length).toBe(count);
    expect(received.every((eid, i) => eid === sent[i])).toBe(true);
  });

  test("every type in a delta, there and back", () => {
    const world = filled(5);
    const { sync, replica } = link(world);
    sync();
    for (let at = 0; at < 3; at++) {
      TYPES.forEach((name) => {
        world(SeOne, 3)[name] = VALUES[name][at];
        world(SeThree, 3)[name][at] = VALUES[name][at];
      });
      sync();
      TYPES.forEach((name) => expect(replica(SeOne, 3)[name]).toBe(VALUES[name][at]));
    }
    TYPES.forEach((name) => {
      world(SeOne, 3)[name] = 0;
      world(SeThree, 3)[name].fill(0);
    });
    sync();
  });

  test("the first payload is what the next delta compares with", () => {
    const world = filled(6);
    TYPES.forEach((name) => {
      world(SeOne, 5)[name] = VALUES[name][1];
      world(SeThree, 5)[name].set(VALUES[name]);
    });
    const serializer = createDeltaSerializer(world);
    const replica = deserializeWorld(serializer.serialize(), createWorld(6));
    applyDelta(serializer.serialize(), replica);
    const idle = serializer.serialize();
    applyDelta(idle, replica);
    // Written, but with what has been sent already.
    TYPES.forEach((name) => {
      world(SeOne, 5)[name] = VALUES[name][1];
      world(SeThree, 5)[name].set(VALUES[name]);
    });
    const same = serializer.serialize();
    expect(same.byteLength).toBe(idle.byteLength);
    applyDelta(same, replica);
    TYPES.forEach((name) => {
      world(SeOne, 5)[name] = 0;
      world(SeThree, 5)[name].fill(0);
    });
    applyDelta(serializer.serialize(), replica);
    expectSame(replica, world);
  });
});

describe("base64 snapshots", () => {
  const proto = Uint8Array.prototype as any;
  const native = Object.getOwnPropertyDescriptor(proto, "toBase64");
  afterEach(() => {
    if (native) Object.defineProperty(proto, "toBase64", native);
  });

  test("are the same text with and without the native encoder", () => {
    // Lengths with no, one and two padding characters
    for (let count = 1; count < 7; count++) {
      const world = filled(count);
      world(SeOne, 0).uint8 = 251;
      if (native) Object.defineProperty(proto, "toBase64", native);
      const text = serializeWorld(SerialMode.BASE64, world);
      expect(text).toBe((globalThis as any).Buffer.from(serializeWorld(SerialMode.BINARY, world)).toString("base64"));
      delete proto.toBase64;
      expect(serializeWorld(SerialMode.BASE64, world)).toBe(text);
    }
  });
});
