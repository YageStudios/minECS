/* eslint-disable @typescript-eslint/no-non-null-assertion */
import cloneDeep from "lodash/cloneDeep.js";
import isEqual from "lodash/isEqual.js";
import type { Schema } from "./Schema";
import type { Store } from "./Storage";
import { $indexBytes, $indexType, $parentArray, $storeFlattened, $tagStore } from "./Storage";
import type {
  Query,
  SerializedEntity,
  SerializedQuery,
  SerializedWorld,
  SharedPath,
  World,
  WorldComponent,
} from "./Types";
import { SerialMode } from "./Types";
import type { SparseSet } from "./SparseSet";
import { Base64 } from "js-base64";
import {
  addDeltaConsumer,
  clearConsumer,
  consumeDeltaDirtyTracking,
  removeDeltaConsumer,
  resendDeltaConsumers,
  type DeltaConsumer,
} from "./DeltaTracking";
import { $capacity, $serialPlan } from "./Internal";
import {
  elementAt,
  writeElement,
  INDEX_IO,
  getScratch,
  reserve,
  scratchBuffer,
  scratchBytes,
  scratchView,
  typedIOFor,
  writeText,
  writeVarint,
  type TypedIO,
} from "./BinaryIO";
import { createObjectTable, writeValue, type ObjectTable } from "./ValueCodec";

export { INDEX_IO, TYPED_IO, readLatin1, typedIOFor, writeLatin1, type TypedIO } from "./BinaryIO";

type NumberArray = Float64Array;

/** Per column, what has been sent. Starts out as the state of a new world. */
type DeltaShadows = {
  masks: Uint32Array[];
  /** Flat copy per number column. */
  numbers: Map<Store, NumberArray>;
  values: ValueShadows;
  /** Entity list, free list, then members and pending removals per query. Null until a delta has sent them. */
  lists: number[][] | null;
  /** Components and queries as last sent. */
  layout: (string | number)[];
};

/** An object value as last sent. */
type SentValue = {
  bytes: Uint8Array;
  /** Number of objects in `bytes`. */
  count: number;
  /** The source objects, in write order. */
  objects: object[];
  /** Their ids in `bytes`, or null when equal to the index. */
  ids: number[] | null;
};

/** String / object / array columns. A slot is `column * capacity + eid`. */
type ValueShadows = {
  columns: Map<Store, number>;
  props: Store[];
  /** Per column, its index in the serial plan. */
  pids: number[];
  /** Per column and entity: a primitive, a SentValue, or LOST when unknown. */
  sent: Map<number, any>[];
  /** The slot holding each source object, or a set of them when it is shared. */
  holders: Map<object, number | Set<number>>;
};

const LOST = Symbol("lost");

const createShadows = (): DeltaShadows => ({
  masks: [],
  numbers: new Map(),
  values: { columns: new Map(), props: [], pids: [], sent: [], holders: new Map() },
  lists: null,
  layout: [],
});

// v3: sparse-set indices are rebuilt from `dense` on load (no longer serialized) and the
// write-only `entered` query set was removed.
// v4: complex (object/array) faux values are embedded in the trailing JSON block as values instead of
// as individually JSON-encoded strings (no more double encoding).
// v5: a width byte after the mode byte (2 or 4) sets the size of entity ids and entity counts in the
// header (entity list, free list, cursor, world size, query members), so worlds can exceed 65535
// entities. Worlds of up to 65535 entities keep the v4 two-byte layout. v4 payloads are still read.
// v6: component masks are sent separately from values, so deltas carry removals and reused ids and full
// payloads carry values left behind by removed components. Object values use ValueCodec instead of JSON.
// Deltas have a sequence number after the width byte, and mode 2 ones patch the lists of the one before.
// v4 and v5 payloads are still read.
export const SERIALIZER_VERSION = 6;
/** Oldest payload version deserialization still accepts. */
export const SERIALIZER_MIN_VERSION = 4;

export const UNDEFINED_FLAG = 255;
export const NULL_FLAG = 254;

const isPlainObject = (value: any): boolean => {
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
};

/**
 * Deep clone specialised for JSON-shaped data (plain objects, plain arrays, primitives). Anything else
 * (Map, Set, class instances, Dates...) is handed to lodash. Typed arrays are copied element-wise.
 */
export const fastClone = (value: any): any => {
  if (value === null || typeof value !== "object") return value;
  if (Array.isArray(value)) {
    if (Object.getPrototypeOf(value) !== Array.prototype) return cloneDeep(value);
    const length = value.length;
    const out = new Array(length);
    for (let i = 0; i < length; i++) {
      const item = value[i];
      // Keep holes.
      if (item !== undefined || i in value) out[i] = fastClone(item);
    }
    return out;
  }
  if (ArrayBuffer.isView(value) && !(value instanceof DataView)) {
    // Copy just the elements. cloneDeep would copy the whole backing buffer, which for store
    // subarrays is the entire column.
    return (value as any).slice();
  }
  if (!isPlainObject(value)) return cloneDeep(value);
  const out: any = Object.getPrototypeOf(value) === null ? Object.create(null) : {};
  const keys = Object.keys(value);
  for (let i = 0; i < keys.length; i++) {
    const key = keys[i];
    // Assigning "__proto__" would set the clone's prototype instead of copying the own key.
    if (key === "__proto__") {
      Object.defineProperty(out, key, {
        value: fastClone(value[key]),
        writable: true,
        enumerable: true,
        configurable: true,
      });
    } else out[key] = fastClone(value[key]);
  }
  return out;
};

/** `hit` is set when an object came up more than once. */
export type CloneMemo = { clones: Map<object, any>; hit: boolean };

export const createCloneMemo = (): CloneMemo => ({ clones: new Map(), hit: false });

/** fastClone that keeps shared references shared. */
export const cloneShared = (value: any, memo: CloneMemo): any => {
  if (value === null || typeof value !== "object") return value;
  const { clones } = memo;
  const known = clones.get(value);
  if (known !== undefined) {
    memo.hit = true;
    return known;
  }
  const keep = (clone: any) => {
    clones.set(value, clone);
    return clone;
  };
  const proto = Object.getPrototypeOf(value);
  if (proto === Array.prototype) {
    const out = keep(new Array(value.length));
    for (let i = 0; i < value.length; i++) if (i in value) out[i] = cloneShared(value[i], memo);
    return out;
  }
  if (proto === Map.prototype) {
    const out = keep(new Map());
    (value as Map<any, any>).forEach((v, k) => out.set(cloneShared(k, memo), cloneShared(v, memo)));
    return out;
  }
  if (proto === Set.prototype) {
    const out = keep(new Set());
    (value as Set<any>).forEach((v) => out.add(cloneShared(v, memo)));
    return out;
  }
  // Class instances keep their prototype. Built-ins are left to fastClone.
  if (Object.prototype.toString.call(value) !== "[object Object]") return keep(fastClone(value));
  const isPlain = proto === Object.prototype;
  const out = keep(isPlain ? {} : Object.create(proto));
  for (const key of Object.keys(value)) {
    const part = cloneShared(value[key], memo);
    // Assigning could run a setter ("__proto__" or one of the class).
    if (isPlain && key !== "__proto__") out[key] = part;
    else
      Object.defineProperty(out, key, {
        value: part,
        writable: true,
        enumerable: true,
        configurable: true,
      });
  }
  return out;
};

/** Structural equality with lodash isEqual semantics, fast-pathed for JSON-shaped data. */
export const fastEqual = (a: any, b: any): boolean => {
  if (a === b) return true;
  if (a === null || b === null || typeof a !== "object" || typeof b !== "object") {
    // SameValueZero, as lodash isEqual uses for primitives.
    return a !== a && b !== b;
  }
  const aArray = Array.isArray(a);
  if (aArray !== Array.isArray(b)) return false;
  if (aArray) {
    if (Object.getPrototypeOf(a) !== Array.prototype || Object.getPrototypeOf(b) !== Array.prototype) {
      return isEqual(a, b);
    }
    const length = a.length;
    if (length !== b.length) return false;
    for (let i = 0; i < length; i++) if (!fastEqual(a[i], b[i])) return false;
    return true;
  }
  if (!isPlainObject(a) || !isPlainObject(b)) return isEqual(a, b);
  const aKeys = Object.keys(a);
  if (aKeys.length !== Object.keys(b).length) return false;
  for (let i = 0; i < aKeys.length; i++) {
    const key = aKeys[i];
    if (!Object.prototype.hasOwnProperty.call(b, key) || !fastEqual(a[key], b[key])) return false;
  }
  return true;
};

export type ValueConfig = {
  type: string;
  properties?: {
    [key: string]: { type: string; key: string; properties?: any; items?: any };
  };
  items?: any;
};

export type ConfigInfo = {
  /** Resolved type name ("null" stripped from union types). */
  type: string;
  /** For objects: has object/array properties (or no declared properties). For arrays: object/array items. */
  complex: boolean;
};

const configInfoCache = new WeakMap<object, ConfigInfo>();

/** Per-schema-node type info, computed once instead of on every serialized value. */
export const configInfo = (config: ValueConfig): ConfigInfo => {
  let info = configInfoCache.get(config);
  if (info === undefined) {
    const type = Array.isArray(config.type)
      ? (config.type as string[]).filter((t) => t !== "null").join("|")
      : config.type;
    let complex = false;
    if (type === "object") {
      complex =
        !config.properties ||
        !!Object.values(config.properties).find((p: { type: string }) => p.type === "object" || p.type === "array");
    } else if (type === "array") {
      complex = !!config.items && (config.items.type === "object" || config.items.type === "array");
    }
    info = { type, complex };
    configInfoCache.set(config, info);
  }
  return info;
};

type PropKind = 0 | 1 | 2 | 3; // tag | subarray | typed | faux

/** Everything the (de)serializers need about one column, resolved once per world layout. */
export type ColumnPlan = {
  prop: any;
  store: Store;
  component: WorldComponent;
  schema: typeof Schema;
  componentType: string;
  isTagComponent: boolean;
  kind: PropKind;
  elementIO: TypedIO | null;
  indexIO: TypedIO | null;
  indexBytes: number;
  fauxKey: string;
  fauxConfig: ValueConfig | null;
};

type SerialPlan = { map: Map<typeof Schema, WorldComponent>; size: number; columns: ColumnPlan[] };

/**
 * Column plan for a world, in componentMap order (that order defines the wire `pid`). Cached on the
 * world and rebuilt only when the componentMap is replaced or grows.
 */
export const getSerialPlan = (world: World): ColumnPlan[] => {
  const cached = (world as any)[$serialPlan] as SerialPlan | undefined;
  const map = world.componentMap;
  if (cached && cached.map === map && cached.size === map.size) return cached.columns;

  const columns: ColumnPlan[] = [];
  map.forEach((component) => {
    const store = component.store as Store;
    const flattened = store[$storeFlattened];
    const props: any[] = flattened.length ? flattened : [store];
    const schema = component.schema;
    for (let i = 0; i < props.length; i++) {
      const prop = props[i];
      const kind: PropKind = prop[$tagStore]
        ? 0
        : Array.isArray(prop) && (prop as any)[$parentArray]
          ? 1
          : ArrayBuffer.isView(prop)
            ? 2
            : 3;
      const fauxKey: string = kind === 3 ? prop._key : "";
      columns.push({
        prop,
        store,
        component,
        schema,
        componentType: component.type,
        isTagComponent: flattened.length === 0,
        kind,
        elementIO: kind === 1 ? typedIOFor(prop[$parentArray]) : kind === 2 ? typedIOFor(prop) : null,
        indexIO: kind === 1 ? INDEX_IO[prop[$indexType] as string] : null,
        indexBytes: kind === 1 ? prop[$indexBytes] : 0,
        fauxKey,
        fauxConfig: kind === 3 ? schema.schema.properties[fauxKey] : null,
      });
    }
  });
  (world as any)[$serialPlan] = { map, size: map.size, columns };
  return columns;
};

const writeIndex = (view: DataView, where: number, value: number, wide: boolean) =>
  wide ? view.setUint32(where, value) : view.setUint16(where, value);

/** An index up to which `flat` holds only +0, found by comparing whole words. */
const skipZeros = (flat: NumberArray, end: number): number => {
  if (flat.byteOffset % 4) return 0;
  const bytes = flat.BYTES_PER_ELEMENT;
  const words = new Int32Array(flat.buffer, flat.byteOffset, Math.floor((Math.min(end, flat.length) * bytes) / 4));
  let i = 0;
  while (i < words.length && words[i] === 0) i++;
  return Math.floor((i * 4) / bytes);
};

const patchCount = (countWhere: number, count: number) => scratchView!.setUint32(countWhere, count);

const isObject = (value: any): value is object => value !== null && typeof value === "object";

/** Marks every sent value as unknown, so all of them are sent again. */
const forgetValues = (values: ValueShadows) => {
  values.holders.clear();
  values.sent.forEach((sent) => sent.forEach((_, eid) => sent.set(eid, LOST)));
};

const hold = (holders: ValueShadows["holders"], object: object, slot: number) => {
  const current = holders.get(object);
  if (current === undefined) holders.set(object, slot);
  else if (typeof current === "object") current.add(slot);
  else if (current !== slot) holders.set(object, new Set([current, slot]));
};

const release = (holders: ValueShadows["holders"], object: object, slot: number) => {
  const current = holders.get(object);
  if (current === slot) holders.delete(object);
  else if (typeof current === "object") {
    current.delete(slot);
    if (current.size === 1) holders.set(object, current.values().next().value as number);
  }
};

/**
 * Finds the values a delta has to send, per column, and updates the shadows.
 *
 * An edit only marks the slot it was made through, so when a slot changed, the other slots holding its
 * objects are checked too. A slot is sent when its contents changed or when it starts or stops sharing.
 */
const findChangedValues = (
  columns: ColumnPlan[],
  values: ValueShadows,
  where: number,
  pending: DeltaConsumer | null,
  limit: number,
  capacity: number,
  force: boolean,
  resend: boolean,
): (Set<number> | undefined)[] => {
  const { props, sent, holders } = values;
  const changed: (Set<number> | undefined)[] = [];
  const alone = createObjectTable();
  // Slots that share an object with a changed one, and the objects already followed.
  const queue = new Set<number>();
  const followed = new Set<object>();

  const isElsewhere = (object: object | undefined, slot: number) => {
    const current = object && holders.get(object);
    return current !== undefined && current !== slot;
  };
  const follow = (objects: object[], slot: number) => {
    for (let i = 0; i < objects.length; i++) {
      const current = holders.get(objects[i]);
      if (typeof current !== "object" || followed.has(objects[i])) continue;
      followed.add(objects[i]);
      current.forEach((other) => {
        if (other !== slot) queue.add(other);
      });
    }
  };
  const visit = (column: number, eid: number, forced: boolean) => {
    let value: any = (props[column] as any)[eid];
    const type = typeof value;
    if (type === "function" || type === "symbol") value = undefined;
    const columnSent = sent[column];
    const previous = columnSent.get(eid);
    const before: SentValue | null = isObject(previous) ? (previous as SentValue) : null;
    const slot = column * capacity + eid;

    if (!isObject(value)) {
      if (!forced && Object.is(previous, value)) return;
      if (before) {
        follow(before.objects, slot);
        for (let i = 0; i < before.objects.length; i++) release(holders, before.objects[i], slot);
      }
      if (value === undefined) columnSent.delete(eid);
      else columnSent.set(eid, value);
      (changed[column] ??= new Set()).add(eid);
      return;
    }

    const { ids } = alone;
    ids.clear();
    alone.next = 0;
    const end = writeValue(where, value, alone);
    const bytes = scratchBytes!;
    let sameBytes = before !== null && before.bytes.length === end - where;
    for (let i = 0; sameBytes && i < end - where; i++) sameBytes = before!.bytes[i] === bytes[where + i];
    let send = forced || !sameBytes;

    let sameObjects = before !== null && before.objects.length === ids.size;
    if (sameObjects) {
      let i = 0;
      for (const object of ids.keys()) {
        if (before!.objects[i++] !== object) {
          sameObjects = false;
          break;
        }
      }
    }
    if (sameBytes && sameObjects) {
      if (send) {
        if (resend) follow(before!.objects, slot);
        (changed[column] ??= new Set()).add(eid);
      }
      return;
    }

    const objects = Array.from(ids.keys());
    if (!sameObjects) {
      for (let i = 0; i < objects.length; i++) hold(holders, objects[i], slot);
      if (before && !send) {
        // Same contents in different objects: only matters when one of them is shared.
        const length = Math.max(objects.length, before.objects.length);
        for (let i = 0; i < length && !send; i++) {
          const [was, is] = [before.objects[i], objects[i]];
          send = was !== is && (isElsewhere(was, slot) || isElsewhere(is, slot));
        }
      }
    }
    if (send) {
      if (before) follow(before.objects, slot);
      follow(objects, slot);
      (changed[column] ??= new Set()).add(eid);
    }
    if (before && !sameObjects) {
      for (let i = 0; i < before.objects.length; i++) {
        if (!ids.has(before.objects[i])) release(holders, before.objects[i], slot);
      }
    }
    const numbers = Array.from(ids.values());
    const entry: SentValue = {
      bytes: sameBytes ? before!.bytes : bytes.slice(where, end),
      count: alone.next,
      objects,
      ids: numbers.every((id, i) => id === i) ? null : numbers,
    };
    columnSent.set(eid, entry);
  };

  const everything = pending !== null && pending.resync;
  if (everything || force) forgetValues(values);
  for (let pid = 0; pid < columns.length; pid++) {
    const { prop, kind } = columns[pid];
    if (kind !== 3) continue;
    let column = values.columns.get(prop);
    if (column === undefined) {
      column = props.length;
      values.columns.set(prop, column);
      props.push(prop);
      sent.push(new Map());
    }
    values.pids[column] = pid;
    if (pending && !everything) {
      const dirty = pending.dirty.get(prop);
      if (dirty) {
        for (let i = 0; i < dirty.length; i++) {
          const eid = dirty[i];
          if (eid >= 0 && eid < capacity && Number.isInteger(eid)) visit(column, eid, force || resend);
        }
      }
      if (dirty !== null && !force) continue;
      for (let eid = 0; eid < limit; eid++) visit(column, eid, (force || resend) && dirty === null);
    } else for (let eid = 0; eid < limit; eid++) visit(column, eid, force);
  }
  // Also visits slots added during the loop.
  for (const slot of queue) visit(Math.floor(slot / capacity), slot % capacity, resend);
  return changed;
};

/** Looks up objects in values the replicas already have. */
const heldObjects = (
  { holders, sent, pids }: ValueShadows,
  changed: (Set<number> | undefined)[],
  capacity: number,
): ObjectTable["held"] => {
  // Object positions per large value, built on first use.
  const positions = new Map<SentValue, Map<object, number>>();
  const indexIn = (value: SentValue, object: object): number => {
    const { objects } = value;
    if (objects.length <= 16) return objects.indexOf(object);
    let known = positions.get(value);
    if (known === undefined) positions.set(value, (known = new Map(objects.map((o, i) => [o, i]))));
    return known.get(object)!;
  };
  const locate = (object: object, slot: number) => {
    const column = Math.floor(slot / capacity);
    const eid = slot % capacity;
    if (changed[column]?.has(eid)) return null;
    const value = sent[column].get(eid) as SentValue;
    const index = indexIn(value, object);
    return { column: pids[column], eid, id: value.ids ? value.ids[index] : index };
  };
  return (object) => {
    const current = holders.get(object);
    if (current === undefined) return null;
    if (typeof current === "number") return locate(object, current);
    for (const slot of current) {
      const found = locate(object, slot);
      if (found) return found;
    }
    return null;
  };
};

/**
 * Writes the masks and values that differ from the shadows (or from a new world when there are none), and
 * updates the shadows. Full payloads cover every id up to the cursor, deltas the pending ids. `failed`
 * and `pending.resend` send pending values without comparing them.
 */
const serializeEntities = (
  world: World,
  where: number,
  wide: boolean,
  shadows: DeltaShadows | null,
  pending: DeltaConsumer | null,
  failed: boolean,
): number => {
  const capacity: number = (world as any)[$capacity] ?? world.size;
  const eidBytes = wide ? 4 : 2;
  const everything = pending !== null && pending.resync;
  const resend = pending !== null && pending.resend;
  const force = failed || resend;
  const isValid = (eid: number) => eid >= 0 && eid < capacity && Number.isInteger(eid);
  // null means every id below `limit`.
  const limit = pending ? capacity : Math.min(world.entityCursor, capacity);

  // component masks
  const entityMasks = world.entityMasks;
  const generations = shadows ? Math.max(entityMasks.length, shadows.masks.length) : entityMasks.length;
  const maskIds = pending && !everything ? pending.entities : null;
  const maskCount = maskIds ? maskIds.length : limit;
  reserve(where, 2);
  scratchView!.setUint16(where, generations);
  where += 2;
  for (let g = 0; g < generations; g++) {
    const masks: Uint32Array | undefined = entityMasks[g];
    const shadow = shadows ? (shadows.masks[g] ??= new Uint32Array(capacity)) : null;
    reserve(where, 4);
    const countWhere = where;
    where += 4;
    let count = 0;
    let view = scratchView!;
    for (let i = 0; i < maskCount; i++) {
      const eid = maskIds ? maskIds[i] : i;
      // Generations can be missing or shorter than the capacity after a load.
      const mask = masks === undefined ? 0 : masks[eid] >>> 0;
      if (shadow ? (!force && shadow[eid] === mask) || !isValid(eid) : mask === 0) continue;
      if (shadow) shadow[eid] = mask;
      if (where + eidBytes + 4 > view.byteLength) {
        reserve(where, eidBytes + 4);
        view = scratchView!;
      }
      writeIndex(view, where, eid, wide);
      view.setUint32(where + eidBytes, mask);
      where += eidBytes + 4;
      count++;
    }
    patchCount(countWhere, count);
  }

  // component values
  const columns = getSerialPlan(world);
  const values = shadows ? shadows.values : null;
  const changedValues =
    values &&
    findChangedValues(columns, values, where, pending, limit, capacity, failed || (resend && everything), resend);
  const table = createObjectTable(values && heldObjects(values, changedValues!, capacity));
  reserve(where, 2);
  const columnCountWhere = where;
  where += 2;
  let columnCount = 0;
  for (let pid = 0; pid < columns.length; pid++) {
    const { prop, kind, elementIO, indexIO, indexBytes } = columns[pid];
    if (kind === 0) continue;
    let ids: ArrayLike<number> | null = null;
    if (kind === 3) {
      if (changedValues) ids = Array.from(changedValues[values!.columns.get(prop)!] ?? []);
    } else if (pending && !everything) {
      const dirty = pending.dirty.get(prop);
      if (dirty === undefined) continue;
      ids = dirty;
    }
    const idCount = ids ? ids.length : limit;
    if (!idCount) continue;

    reserve(where, 6);
    const columnWhere = where;
    where += 6;
    let count = 0;

    if (kind === 3) {
      const sent = values && values.sent[values.columns.get(prop)!];
      for (let i = 0; i < idCount; i++) {
        const eid = ids ? ids[i] : i;
        const value: any = prop[eid];
        const type = typeof value;
        if (!sent && (type === "undefined" || type === "function" || type === "symbol")) continue;
        reserve(where, eidBytes);
        writeIndex(scratchView!, where, eid, wide);
        where += eidBytes;
        const entry = sent && isObject(value) ? (sent.get(eid) as SentValue) : null;
        if (entry && entry.objects.every((object) => typeof values!.holders.get(object) === "number")) {
          // Nothing in it is shared, so the bytes can be reused.
          const { bytes } = entry;
          reserve(where, bytes.length);
          scratchBytes!.set(bytes, where);
          where += bytes.length;
          table.next += entry.count;
        } else where = writeValue(where, value, table);
        count++;
      }
    } else {
      const flat: NumberArray = kind === 1 ? prop[$parentArray] : prop;
      let shadow: NumberArray | null = null;
      if (shadows) {
        shadow = shadows.numbers.get(prop) ?? null;
        if (!shadow) {
          shadow = new (flat.constructor as any)(flat.length) as NumberArray;
          shadows.numbers.set(prop, shadow);
          if (!pending) {
            // The first payload: all of it is compared with 0 and remembered.
            shadow.set(flat.subarray(0, limit * (kind === 2 ? 1 : prop.length ? prop[0].length : 0)));
            shadow = null;
          }
        }
      }
      const { id, bytes: elemBytes } = elementIO!;

      if (kind === 2) {
        const entryBytes = eidBytes + elemBytes;
        let view = scratchView!;
        for (let i = pending ? 0 : skipZeros(flat, limit); i < idCount; i++) {
          const eid = ids ? ids[i] : i;
          const value = elementAt(flat, eid, id);
          if ((!force && Object.is(shadow ? elementAt(shadow, eid, id) : 0, value)) || (ids && !isValid(eid))) continue;
          if (shadow) shadow[eid] = value;
          if (where + entryBytes > view.byteLength) {
            reserve(where, entryBytes);
            view = scratchView!;
          }
          writeIndex(view, where, eid, wide);
          writeElement(view, where + eidBytes, value, id);
          where += entryBytes;
          count++;
        }
      } else {
        const length: number = prop.length ? prop[0].length : 0;
        for (let i = pending || !length ? 0 : Math.floor(skipZeros(flat, limit * length) / length); i < idCount; i++) {
          const eid = ids ? ids[i] : i;
          if (ids && !isValid(eid)) continue;
          const start = eid * length;
          let changed = 0;
          for (let j = start; j < start + length; j++) {
            if (force || !Object.is(shadow ? elementAt(shadow, j, id) : 0, elementAt(flat, j, id))) changed++;
          }
          if (!changed) continue;
          reserve(where, eidBytes);
          writeIndex(scratchView!, where, eid, wide);
          where = writeVarint(where + eidBytes, changed);
          reserve(where, changed * (indexBytes + elemBytes));
          const view = scratchView!;
          // All elements in order, or (index, value) pairs.
          const whole = changed === length;
          for (let j = 0; j < length; j++) {
            const value = elementAt(flat, start + j, id);
            if (!whole) {
              if (Object.is(shadow ? elementAt(shadow, start + j, id) : 0, value)) continue;
              indexIO!.write(view, where, j);
              where += indexBytes;
            }
            if (shadow) shadow[start + j] = value;
            writeElement(view, where, value, id);
            where += elemBytes;
          }
          count++;
        }
      }
    }

    if (count) {
      scratchView!.setUint16(columnWhere, pid);
      patchCount(columnWhere + 2, count);
      columnCount++;
    } else where = columnWhere;
  }
  scratchView!.setUint16(columnCountWhere, columnCount);

  return where;
};

/****************************************************
 *
 * JSON serialization
 *
 ****************************************************/

const serializeComponent = <T>(entityId: number, component: WorldComponent, keys: string[], memo: CloneMemo) => {
  const data: any = {};
  const store = component.store;
  const booleanKeys = component.booleanKeys;
  for (let i = 0; i < keys.length; i++) {
    const key = keys[i];
    let value = store[key][entityId];
    if (value !== undefined) {
      if (isObject(value)) value = (store[key] as any)[$parentArray] ? fastClone(value) : cloneShared(value, memo);
      if (booleanKeys?.has(key)) value = !!value;
      data[key] = value;
    }
  }
  return data as T;
};

type JSONComponentEntry = {
  component: WorldComponent;
  masks: Uint32Array;
  bitflag: number;
  keys: string[];
};

const jsonComponentEntries = (world: World): JSONComponentEntry[] => {
  const entries: JSONComponentEntry[] = [];
  world.componentMap.forEach((component) => {
    entries.push({
      component,
      masks: world["entityMasks"][component.generationId],
      bitflag: component.bitflag,
      keys: Object.keys(component.store),
    });
  });
  return entries;
};

const serializeEntityWith = (entityId: number, entries: JSONComponentEntry[], memo: CloneMemo): SerializedEntity => {
  const components: Record<string, any> = {};
  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i];
    if ((entry.masks[entityId] & entry.bitflag) === entry.bitflag) {
      components[entry.component.type] = serializeComponent(entityId, entry.component, entry.keys, memo);
    }
  }
  return { entityId, components };
};

const serializeToJSON = (world: World, memo: CloneMemo) => {
  const entries = jsonComponentEntries(world);
  const dense = world.entitySparseSet.dense;
  const out = new Array<SerializedEntity>(dense.length);
  for (let i = 0; i < dense.length; i++) out[i] = serializeEntityWith(dense[i], entries, memo);
  return out;
};

/**
 * State `entities` cannot express: values left behind by removed components, and `undefined` values whose
 * key has a default.
 */
const serializeLeftovers = (world: World, memo: CloneMemo): Pick<SerializedWorld, "residual" | "unset"> => {
  const residual = new Map<number, SerializedEntity>();
  const unset: [number, string, string][] = [];
  const alive = world.entitySparseSet;
  const columns = getSerialPlan(world);
  for (let i = 0; i < columns.length; i++) {
    const { prop, kind, component, componentType } = columns[i];
    if (kind === 0) continue;
    const masks = world.entityMasks[component.generationId];
    const { bitflag, store } = component;
    const key = Object.keys(store).find((k) => store[k] === prop)!;
    const hasDefault = kind === 3 && component.schema.schema.properties[key]?.default !== undefined;
    for (let eid = 0; eid < world.entityCursor; eid++) {
      const value = prop[eid];
      if ((masks[eid] & bitflag) === bitflag && alive.has(eid)) {
        if (hasDefault && value === undefined) unset.push([eid, componentType, key]);
        continue;
      }
      if (kind === 3) {
        if (value === undefined) continue;
      } else if (kind === 2) {
        if (Object.is(value, 0)) continue;
      } else if (!value.some((v: number) => !Object.is(v, 0))) continue;
      let entity = residual.get(eid);
      if (!entity) residual.set(eid, (entity = { entityId: eid, components: {} }));
      const data: any = (entity.components[componentType] ??= {} as any);
      data[key] = kind === 3 ? cloneShared(value, memo) : fastClone(value);
    }
  }
  return {
    ...(residual.size ? { residual: Array.from(residual.values()).sort((a, b) => a.entityId - b.entityId) } : {}),
    ...(unset.length ? { unset } : {}),
  };
};

/** Paths to every object that is held more than once, since JSON text cannot express it. */
const findSharedPaths = (entities: SerializedEntity[]): SharedPath[][] => {
  const first = new Map<object, SharedPath | null>();
  const groups = new Map<object, SharedPath[]>();
  const visit = (value: any, path: SharedPath | null) => {
    if (!isObject(value)) return;
    const known = first.get(value);
    if (known !== undefined && path === null) return;
    if (known) {
      const group = groups.get(value);
      if (group) group.push(path!);
      else groups.set(value, [known, path!]);
      return;
    }
    first.set(value, path);
    if (ArrayBuffer.isView(value)) return;
    if (value instanceof Map) {
      value.forEach((v, k) => {
        visit(k, null);
        visit(v, null);
      });
    } else if (value instanceof Set) value.forEach((v) => visit(v, null));
    else {
      const inner = typeof (value as any).toJSON === "function" ? null : path;
      const isArray = Array.isArray(value);
      Object.keys(value).forEach((key) => {
        visit((value as any)[key], inner && ([...inner, isArray ? Number(key) : key] as SharedPath));
      });
    }
  };
  entities.forEach(({ entityId, components }) => {
    Object.keys(components).forEach((type) => {
      const data: any = components[type];
      Object.keys(data).forEach((key) => visit(data[key], [entityId, type, key]));
    });
  });
  return Array.from(groups.values());
};

// Derived sparse index: index of each member id, -1 for non-member slots (format compatibility only).
const sparseToArray = (set: ReturnType<typeof SparseSet>) => {
  const { dense, sparse } = set;
  let length = 0;
  for (let i = 0; i < dense.length; i++) {
    const val = dense[i];
    if (typeof val === "number" && val + 1 > length) length = val + 1;
  }
  length = Math.min(length, sparse.length);
  const out = new Array<number>(length);
  for (let i = 0; i < length; i++) {
    const idx = sparse[i];
    out[i] = dense[idx] === i ? idx : -1;
  }
  return out;
};

const serializeSparseSet = (set: ReturnType<typeof SparseSet>) => {
  return {
    dense: [...set.dense].map((d) => d ?? -1),
    sparse: sparseToArray(set),
  };
};

const serializeQuery = (q: Query): SerializedQuery => {
  return {
    queryKey: q.queryKey,
    generations: [...q.generations],
    masks: { ...q.masks },
    ...serializeSparseSet(q),
    toRemove: serializeSparseSet(q.toRemove),
  };
};

/****************************************************
 *
 * Binary serialization
 *
 ****************************************************/

// Entity ids and counts are written as uint16 or uint32 (`wide`); the missing-slot marker is the
// type's max value (-1 wrapped).
const serializeSparseSetToBuffer = (set: ReturnType<typeof SparseSet>, where: number, wide: boolean) => {
  const dense = set.dense;
  reserve(where, (dense.length + 1) * (wide ? 4 : 2));
  const view = scratchView!;
  if (wide) {
    view.setUint32(where, dense.length);
    where += 4;
    for (let i = 0; i < dense.length; i++) {
      view.setUint32(where, dense[i] ?? -1);
      where += 4;
    }
  } else {
    view.setUint16(where, dense.length);
    where += 2;
    for (let i = 0; i < dense.length; i++) {
      view.setUint16(where, dense[i] ?? -1);
      where += 2;
    }
  }
  return where;
};

const serializeNumberObject = (obj: Record<number, number>, where: number) => {
  const keys = Object.keys(obj);
  reserve(where, 2 + keys.length * 12);
  const view = scratchView!;
  view.setUint16(where, keys.length);
  where += 2;
  for (let i = 0; i < keys.length; i++) {
    const k = parseInt(keys[i]);
    view.setUint32(where, k);
    where += 4;
    view.setFloat64(where, obj[k]);
    where += 8;
  }
  return where;
};

const serializeNumberArray = (arr: number[], where: number) => {
  reserve(where, 2 + arr.length * 8);
  const view = scratchView!;
  view.setUint16(where, arr.length);
  where += 2;
  for (let i = 0; i < arr.length; i++) {
    view.setFloat64(where, arr[i]);
    where += 8;
  }
  return where;
};

const serializeUintArray = (arr: number[], where: number, wide: boolean) => {
  reserve(where, (arr.length + 1) * (wide ? 4 : 2));
  const view = scratchView!;
  if (wide) {
    view.setUint32(where, arr.length);
    where += 4;
    for (let i = 0; i < arr.length; i++) {
      view.setUint32(where, arr[i]);
      where += 4;
    }
  } else {
    view.setUint16(where, arr.length);
    where += 2;
    for (let i = 0; i < arr.length; i++) {
      view.setUint16(where, arr[i]);
      where += 2;
    }
  }
  return where;
};

const serializeQueryToBuffer = (query: Query, where: number, wide: boolean) => {
  where = serializeSparseSetToBuffer(query, where, wide);
  where = serializeSparseSetToBuffer(query.toRemove, where, wide);
  where = writeText(where, query.queryKey);
  where = serializeNumberObject(query.masks, where);
  where = serializeNumberArray(query.generations, where);

  return where;
};

/** The world's id lists, in the order of `DeltaShadows.lists`. */
const listsOf = (world: World): number[][] => {
  const lists = [world.entitySparseSet.dense, world.removed];
  world.queryMap.forEach((query) => lists.push(query.dense, query.toRemove.dense));
  return lists;
};

/** Brings `layout` up to date and returns whether it already was. */
const isSameLayout = (world: World, layout: (string | number)[]): boolean => {
  let same = true;
  let at = 0;
  const put = (value: string | number) => {
    if (layout[at] !== value) {
      layout[at] = value;
      same = false;
    }
    at++;
  };
  put(world.componentMap.size);
  world.componentMap.forEach((c, schema) => {
    put(schema.type);
    put(c.generationId);
    put(c.bitflag);
  });
  world.queryMap.forEach((q, name) => {
    put(name);
    put(q.queryKey);
    for (const generation in q.masks) {
      put(generation);
      put(q.masks[generation]);
    }
    put(q.generations.length);
    for (let i = 0; i < q.generations.length; i++) put(q.generations[i]);
  });
  if (layout.length !== at) {
    layout.length = at;
    same = false;
  }
  return same;
};

/**
 * Writes what changed in `list` and updates `sent`: 0 when nothing did, else the length + 1 and runs of
 * (count, ids skipped, ids + 1), ended by a count of 0.
 */
const serializeListPatch = (list: number[], sent: number[], where: number) => {
  const { length } = list;
  const common = Math.min(length, sent.length);
  const differs = (i: number) => i >= common || sent[i] !== (list[i] ?? -1);
  let done = -1;
  for (let i = 0; i < length; i++) {
    while (i < common && sent[i] === list[i]) i++;
    if (i === length) break;
    if (!differs(i)) continue;
    let end = i + 1;
    // Short gaps cost less than a new run.
    for (let j = end; j < length && j - end <= 2; j++) if (differs(j)) end = j + 1;
    if (done < 0) {
      where = writeVarint(where, length + 1);
      done = 0;
    }
    where = writeVarint(where, end - i);
    where = writeVarint(where, i - done);
    reserve(where, (end - i) * 5);
    const bytes = scratchBytes!;
    for (; i < end; i++) {
      const id = list[i] ?? -1;
      sent[i] = id;
      let rest = id + 1;
      while (rest > 127) {
        bytes[where++] = (rest & 127) | 128;
        rest >>>= 7;
      }
      bytes[where++] = rest;
    }
    done = end;
  }
  if (done < 0) {
    if (length === sent.length) return writeVarint(where, 0);
    where = writeVarint(where, length + 1);
  }
  sent.length = length;
  return writeVarint(where, 0);
};

const serializeListPatches = (world: World, where: number, sent: number[][]) => {
  where = writeVarint(where, world.entityCursor);
  where = writeVarint(where, world.size);
  reserve(where, 8);
  scratchView!.setUint32(where, world.bitflag);
  scratchView!.setUint32(where + 4, world.frame);
  where += 8;
  const lists = listsOf(world);
  for (let i = 0; i < lists.length; i++) where = serializeListPatch(lists[i], sent[i], where);
  world.queryMap.forEach((query) => {
    where = writeVarint(where, world.dirtyQueries.has(query) ? 1 : 0);
  });
  return where;
};

const serializeListsAndLayout = (world: World, where: number, wide: boolean) => {
  where = serializeSparseSetToBuffer(world.entitySparseSet, where, wide);
  where = serializeUintArray(world.removed, where, wide);

  reserve(where, 2 * 4 + 4 + 4 + 2);
  const view = scratchView!;
  if (wide) {
    view.setUint32(where, world.entityCursor);
    view.setUint32(where + 4, world.size);
    where += 8;
  } else {
    view.setUint16(where, world.entityCursor);
    view.setUint16(where + 2, world.size);
    where += 4;
  }
  view.setUint32(where, world.bitflag);
  where += 4;
  view.setUint32(where, world.frame);
  where += 4;

  view.setUint16(where, world.componentMap.size);
  where += 2;

  world.componentMap.forEach((value, key) => {
    const component = key as typeof Schema;
    where = writeText(where, component.type);
    reserve(where, 8);
    scratchView!.setUint32(where, value.generationId);
    where += 4;
    scratchView!.setUint32(where, value.bitflag);
    where += 4;
  });

  const queryMap = Array.from(world.queryMap.entries());
  reserve(where, 2);
  scratchView!.setUint16(where, queryMap.length);
  where += 2;
  for (let i = 0; i < queryMap.length; i++) {
    const [key, value] = queryMap[i];
    where = writeText(where, key);
    where = serializeQueryToBuffer(value, where, wide);
  }

  const dirtyQueries = queryMap.filter(([, query]) => world.dirtyQueries.has(query));
  reserve(where, 2);
  scratchView!.setUint16(where, dirtyQueries.length);
  where += 2;
  for (let i = 0; i < dirtyQueries.length; i++) where = writeText(where, dirtyQueries[i][0]);

  return where;
};

/** Serializes into the shared scratch buffer and returns the number of bytes written. */
const serializeWorldToScratch = (
  world: World,
  maxBytes = 20000000,
  shadows: DeltaShadows | null = null,
  pending: DeltaConsumer | null = null,
  failed = false,
  sequence = 0,
) => {
  getScratch(maxBytes);
  let patches = false;
  if (!pending) resendDeltaConsumers(world);
  else {
    const same = isSameLayout(world, shadows!.layout);
    patches = same && !failed && !pending.resend && shadows!.lists !== null;
    if (!patches) {
      shadows!.lists = listsOf(world).map((list) => Array.from(list, (id) => id ?? -1));
    }
  }
  // Ids are below `size` and the cursor is at most `size`, so 16 bits suffice (with 0xffff left free
  // as the missing-slot marker) while size fits in 16 bits.
  // Deltas can also reach ids above `size` after a smaller world was loaded.
  const wide =
    world.size > 0xffff || world.entityCursor > 0xffff || (pending !== null && (world as any)[$capacity] > 0xffff);

  let where = 0;

  reserve(where, 4);
  scratchView!.setUint16(where, SERIALIZER_VERSION);
  where += 2;

  // mode byte: 0 = full, 1 = delta, 2 = delta that patches the lists of the one before
  scratchView!.setUint8(where, patches ? 2 : pending ? 1 : 0);
  where += 1;

  // index width byte: 2 or 4
  scratchView!.setUint8(where, wide ? 4 : 2);
  where += 1;

  if (pending) where = writeVarint(where, sequence);
  where = patches ? serializeListPatches(world, where, shadows!.lists!) : serializeListsAndLayout(world, where, wide);
  where = serializeEntities(world, where, wide, shadows, pending, failed);

  return where;
};

const scratchBytesView = (length: number) => new Uint8Array(scratchBuffer as ArrayBuffer, 0, length);

const serializeWorldToBuffer = (world: World) => {
  const length = serializeWorldToScratch(world);
  return (scratchBuffer as ArrayBuffer).slice(0, length);
};

/**
 * Binary serialization without the trailing copy: returns a view into a shared scratch buffer.
 * The view is only valid until the next serialize call (of any world), so consume it synchronously
 * (send it, hash it, copy it) or use `serializeWorld(SerialMode.BINARY, world)` instead.
 */
export const serializeWorldView = (world: World, maxBytes = 20000000): Uint8Array => {
  return scratchBytesView(serializeWorldToScratch(world, maxBytes));
};

/** Query names in order, only when `queryMap` cannot keep it (number-like keys come first in objects). */
const serializeQueryOrder = (world: World): Pick<SerializedWorld, "queryOrder"> => {
  const names = Array.from(world.queryMap.keys());
  return names.some((name) => String(Number(name)) === name) ? { queryOrder: names } : {};
};

export function serializeWorld(serializationType: SerialMode.BINARY, world: World): ArrayBuffer;
export function serializeWorld(serializationType: SerialMode.JSON, world: World): SerializedWorld;
export function serializeWorld(serializationType: SerialMode.BASE64, world: World): string;
export function serializeWorld(serializationType: SerialMode, world: World): SerializedWorld | ArrayBuffer | string {
  if (serializationType === SerialMode.JSON) {
    resendDeltaConsumers(world);
    const memo = createCloneMemo();
    const entities = serializeToJSON(world, memo);
    const leftovers = serializeLeftovers(world, memo);
    const serializedWorld: SerializedWorld = {
      frame: world.frame,
      entitySparseSet: {
        dense: [...world["entitySparseSet"].dense],
        sparse: sparseToArray(world["entitySparseSet"]),
      },
      removed: [...world["removed"]],
      entities,
      ...leftovers,
      ...(memo.hit ? { shared: findSharedPaths(entities.concat(leftovers.residual ?? [])) } : {}),
      entityCursor: world.entityCursor,
      size: world.size,
      bitflag: world.bitflag,
      componentMap: Array.from(world.componentMap).map(([key, value]) => {
        const component = key as typeof Schema;
        return [
          component.type,
          {
            generationId: value.generationId,
            bitflag: value.bitflag,
          },
        ];
      }),
      queryMap: {
        ...Array.from(world.queryMap.entries()).reduce(
          (queries, [key, value]) => {
            queries[key] = serializeQuery(value);
            return queries;
          },
          {} as Record<string, SerializedQuery>,
        ),
      },
      ...serializeQueryOrder(world),
      dirtyQueries: Array.from(world.queryMap.entries())
        .map(([key, value]) => {
          return world.dirtyQueries.has(value) ? key : null;
        })
        .filter((q) => q !== null) as string[],
    };

    return serializedWorld;
  } else if (serializationType === SerialMode.BINARY) {
    return serializeWorldToBuffer(world);
  } else {
    // Encode straight from the scratch view; no intermediate ArrayBuffer copy.
    const bytes: any = serializeWorldView(world);
    return bytes.toBase64 ? bytes.toBase64() : Base64.fromUint8Array(bytes);
  }
}

/**
 * The first payload is the full world (deserializeWorld), later ones are deltas (applyDelta), which must
 * all be applied in order. A world can have several serializers.
 */
export const createDeltaSerializer = (world: World) => {
  let shadows: DeltaShadows | null = null;
  let consumer: DeltaConsumer | null = null;
  // Set when serializing threw: the shadows may be ahead, so the next delta does not compare with them.
  let failed = false;
  // Number of the last delta, which replicas use to notice a skipped one. Never starts over.
  let sequence = 0;

  const serializeToScratch = (maxBytes: number): number => {
    if (!shadows || !consumer) {
      shadows = createShadows();
      // Already in the full payload, but the world's other serializers still need them.
      consumeDeltaDirtyTracking(world);
      consumer = addDeltaConsumer(world);
      try {
        const length = serializeWorldToScratch(world, maxBytes, shadows, null);
        consumer.resend = false;
        return length;
      } catch (e) {
        reset();
        throw e;
      }
    }
    consumeDeltaDirtyTracking(world);
    const retry = failed;
    failed = true;
    const length = serializeWorldToScratch(world, maxBytes, shadows, consumer, retry, sequence + 1);
    failed = false;
    sequence++;
    clearConsumer(consumer);
    return length;
  };

  const serialize = (maxBytes = 20000000): ArrayBuffer => {
    const length = serializeToScratch(maxBytes);
    return (scratchBuffer as ArrayBuffer).slice(0, length);
  };

  /** Like serialize, but returns a view into the shared scratch buffer (valid until the next serialize). */
  const serializeView = (maxBytes = 20000000): Uint8Array => {
    return scratchBytesView(serializeToScratch(maxBytes));
  };

  const reset = () => {
    if (consumer) removeDeltaConsumer(world, consumer);
    consumer = null;
    shadows = null;
    failed = false;
  };

  return { serialize, serializeView, reset };
};
