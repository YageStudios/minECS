import { expect } from "vitest";
import type { World } from "../../src/Types";
import { SerialMode } from "../../src/Types";
import { $parentArray, $storeFlattened } from "../../src/Storage";
import { createWorld } from "../../src/World";
import { createDeltaSerializer, serializeWorld } from "../../src/Serialize";
import { applyDelta, deserializeWorld } from "../../src/Deserialize";

// Exact text form of a value: tells apart -0 / 0, NaN / null, undefined / missing and key order.
// An object that comes up again is shown as `*number`.
export const show = (value: any, seen: Map<object, number> = new Map()): string => {
  const inner = (v: any) => show(v, seen);
  if (typeof value === "number") return Object.is(value, -0) ? "-0" : String(value);
  if (typeof value === "string") {
    // Code units, so lone surrogates stay visible
    return `"${Array.from({ length: value.length }, (_, i) => value.charCodeAt(i).toString(16)).join(".")}"`;
  }
  if (typeof value === "bigint") return `${value}n`;
  if (value === null || typeof value !== "object") return String(value);
  if (seen.has(value)) return `*${seen.get(value)}`;
  seen.set(value, seen.size);
  if (Array.isArray(value)) {
    return `[${Array.from({ length: value.length }, (_, i) => (i in value ? inner(value[i]) : "hole")).join(",")}]`;
  }
  if (value instanceof Map) return `Map{${[...value].map(([k, v]) => `${inner(k)}=>${inner(v)}`).join(",")}}`;
  if (value instanceof Set) return `Set{${[...value].map(inner).join(",")}}`;
  if (value instanceof Date) return `Date(${value.getTime()})`;
  if (ArrayBuffer.isView(value)) {
    return `${value.constructor.name}[${Array.from(value as any, inner).join(",")}]`;
  }
  return `{${Object.keys(value)
    .map((k) => `${inner(k)}:${inner(value[k])}`)
    .join(",")}}`;
};

// Everything the simulation can observe, one line per fact
export const dump = (world: World): string[] => {
  const out: string[] = [
    `frame ${world.frame} cursor ${world.entityCursor} size ${world.size} bitflag ${world.bitflag}`,
    `entities ${world.entitySparseSet.dense.join(",")}`,
    `removed ${world.removed.join(",")}`,
  ];
  const seen = new Map<object, number>();
  world.componentMap.forEach((c, schema) => {
    out.push(`component ${schema.type} g${c.generationId} b${c.bitflag}`);
    const masks = world.entityMasks[c.generationId];
    for (let eid = 0; eid < world.entityCursor; eid++) {
      if ((masks[eid] & c.bitflag) === c.bitflag) out.push(`  has ${schema.type} ${eid}`);
    }
    const flattened: any[] = (c.store as any)[$storeFlattened];
    flattened.forEach((column, i) => {
      for (let eid = 0; eid < world.entityCursor; eid++) {
        const value = column[eid];
        const isDefault = column[$parentArray]
          ? Array.from(value as ArrayLike<number>).every((n) => Object.is(n, 0))
          : value === undefined || Object.is(value, 0);
        if (!isDefault)
          out.push(
            `  ${schema.type}#${column._key ?? i}[${eid}] = ${column[$parentArray] ? show(value) : show(value, seen)}`,
          );
      }
    });
  });
  world.queryMap.forEach((q, name) => {
    out.push(`query ${name}: ${q.dense.join(",")} pending ${q.toRemove.dense.join(",")}`);
  });
  out.push(
    `dirty ${[...world.queryMap]
      .filter(([, q]) => world.dirtyQueries.has(q))
      .map(([name]) => name)
      .join(";")}`,
  );
  return out;
};

export const expectSame = (actual: World, expected: World) => expect(dump(actual)).toEqual(dump(expected));

export type SnapshotMode = "binary" | "base64" | "json";
export const SNAPSHOT_MODES: SnapshotMode[] = ["binary", "base64", "json"];

// A peer that joins from a full snapshot
export const join = (world: World, mode: SnapshotMode = "binary", target: World = createWorld(world.size)): World => {
  if (mode === "binary") return deserializeWorld(serializeWorld(SerialMode.BINARY, world), target);
  if (mode === "base64") return deserializeWorld(serializeWorld(SerialMode.BASE64, world), target);
  return deserializeWorld(serializeWorld(SerialMode.JSON, world), target);
};

// A delta replica that is compared with its source on every sync
export const link = (source: World, replica: World = createWorld(source.size)) => {
  const serializer = createDeltaSerializer(source);
  let first = true;
  const send = () => {
    const payload = serializer.serialize();
    if (first) deserializeWorld(payload, replica);
    else applyDelta(payload, replica);
    first = false;
    return payload.byteLength;
  };
  const sync = () => {
    const bytes = send();
    expectSame(replica, source);
    return bytes;
  };
  return { replica, serializer, send, sync };
};
