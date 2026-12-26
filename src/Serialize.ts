/* eslint-disable @typescript-eslint/no-non-null-assertion */
import cloneDeep from "lodash/cloneDeep.js";
import isEqual from "lodash/isEqual.js";
import type { Schema } from "./Schema";
import type { Store } from "./Storage";
import { $indexBytes, $indexType, $parentArray, $storeFlattened, $tagStore } from "./Storage";
import type { Query, SerializedEntity, SerializedQuery, SerializedWorld, World, WorldComponent } from "./Types";
import { SerialMode } from "./Types";
import type { SparseSet } from "./SparseSet";
import { Base64 } from "js-base64";
import {
  addDeltaConsumer,
  clearConsumer,
  consumeDeltaDirtyTracking,
  removeDeltaConsumer,
  type DeltaConsumer,
} from "./DeltaTracking";
import { $capacity, $serialPlan } from "./Internal";
import {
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
import { writeValue } from "./ValueCodec";

export { INDEX_IO, TYPED_IO, readLatin1, typedIOFor, writeLatin1, type TypedIO } from "./BinaryIO";

type NumberArray = Float64Array;

/** Per column, what has been sent. Starts out as the state of a new world. */
type DeltaShadows = {
  masks: Uint32Array[];
  /** Flat copy per number column. */
  numbers: Map<Store, NumberArray>;
  /** Per other column, primitives or the bytes sent. */
  values: Map<Store, Map<number, any>>;
};

// v3: sparse-set indices are rebuilt from `dense` on load (no longer serialized) and the
// write-only `entered` query set was removed.
// v4: complex (object/array) faux values are embedded in the trailing JSON block as values instead of
// as individually JSON-encoded strings (no more double encoding).
// v5: a width byte after the mode byte (2 or 4) sets the size of entity ids and entity counts in the
// header (entity list, free list, cursor, world size, query members), so worlds can exceed 65535
// entities. Worlds of up to 65535 entities keep the v4 two-byte layout. v4 payloads are still read.
// v6: component masks are sent separately from values, so deltas carry removals and reused ids and full
// payloads carry values left behind by removed components. Object values use ValueCodec instead of JSON.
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

const patchCount = (countWhere: number, count: number) => scratchView!.setUint32(countWhere, count);

/**
 * Writes the masks and values that differ from the shadows (or from a new world when there are none), and
 * updates the shadows. Full payloads cover every id up to the cursor, deltas the pending ids. `force`
 * sends pending values without comparing them.
 */
const serializeEntities = (
  world: World,
  where: number,
  wide: boolean,
  shadows: DeltaShadows | null,
  pending: DeltaConsumer | null,
  force: boolean,
): number => {
  const capacity: number = (world as any)[$capacity] ?? world.size;
  const eidBytes = wide ? 4 : 2;
  const writeEid = wide ? INDEX_IO.Uint32.write : INDEX_IO.Uint16.write;
  const everything = pending !== null && pending.resync;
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
    for (let i = 0; i < maskCount; i++) {
      const eid = maskIds ? maskIds[i] : i;
      // Generations can be missing or shorter than the capacity after a load.
      const mask = masks === undefined ? 0 : masks[eid] >>> 0;
      if (shadow ? (!force && shadow[eid] === mask) || !isValid(eid) : mask === 0) continue;
      if (shadow) shadow[eid] = mask;
      reserve(where, eidBytes + 4);
      writeEid(scratchView!, where, eid);
      scratchView!.setUint32(where + eidBytes, mask);
      where += eidBytes + 4;
      count++;
    }
    patchCount(countWhere, count);
  }

  // component values
  const columns = getSerialPlan(world);
  reserve(where, 2);
  const columnCountWhere = where;
  where += 2;
  let columnCount = 0;
  for (let pid = 0; pid < columns.length; pid++) {
    const { prop, kind, elementIO, indexIO, indexBytes } = columns[pid];
    if (kind === 0) continue;
    let ids: number[] | null = null;
    if (pending && !everything) {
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
      let shadow: Map<number, any> | null = null;
      if (shadows) {
        shadow = shadows.values.get(prop) ?? null;
        if (!shadow) shadows.values.set(prop, (shadow = new Map()));
      }
      for (let i = 0; i < idCount; i++) {
        const eid = ids ? ids[i] : i;
        let value: any = prop[eid];
        const type = typeof value;
        if (type === "function" || type === "symbol") value = undefined;
        const previous = shadow ? shadow.get(eid) : undefined;
        if ((!force && Object.is(previous, value)) || (ids && !isValid(eid))) continue;

        const entryWhere = where;
        reserve(where, eidBytes);
        writeEid(scratchView!, where, eid);
        where += eidBytes;
        const valueWhere = where;
        where = writeValue(where, value);
        if (shadow) {
          if (value !== null && typeof value === "object") {
            const bytes = scratchBytes!;
            if (!force && previous instanceof Uint8Array && previous.length === where - valueWhere) {
              let same = true;
              for (let j = 0; j < previous.length; j++) {
                if (previous[j] !== bytes[valueWhere + j]) {
                  same = false;
                  break;
                }
              }
              if (same) {
                where = entryWhere;
                continue;
              }
            }
            shadow.set(eid, bytes.slice(valueWhere, where));
          } else if (value === undefined) shadow.delete(eid);
          else shadow.set(eid, value);
        }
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
        }
      }
      const elemIO = elementIO!;
      const elemBytes = elemIO.bytes;

      if (kind === 2) {
        const entryBytes = eidBytes + elemBytes;
        for (let i = 0; i < idCount; i++) {
          const eid = ids ? ids[i] : i;
          const value = flat[eid];
          if ((!force && Object.is(shadow ? shadow[eid] : 0, value)) || (ids && !isValid(eid))) continue;
          if (shadow) shadow[eid] = value;
          reserve(where, entryBytes);
          const view = scratchView!;
          writeEid(view, where, eid);
          elemIO.write(view, where + eidBytes, value);
          where += entryBytes;
          count++;
        }
      } else {
        const length: number = prop.length ? prop[0].length : 0;
        for (let i = 0; i < idCount; i++) {
          const eid = ids ? ids[i] : i;
          if (ids && !isValid(eid)) continue;
          const start = eid * length;
          let changed = 0;
          for (let j = start; j < start + length; j++) {
            if (force || !Object.is(shadow ? shadow[j] : 0, flat[j])) changed++;
          }
          if (!changed) continue;
          reserve(where, eidBytes);
          writeEid(scratchView!, where, eid);
          where = writeVarint(where + eidBytes, changed);
          reserve(where, changed * (indexBytes + elemBytes));
          const view = scratchView!;
          // All elements in order, or (index, value) pairs.
          const whole = changed === length;
          for (let j = 0; j < length; j++) {
            const value = flat[start + j];
            if (!whole) {
              if (Object.is(shadow ? shadow[start + j] : 0, value)) continue;
              indexIO!.write(view, where, j);
              where += indexBytes;
            }
            if (shadow) shadow[start + j] = value;
            elemIO.write(view, where, value);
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

const serializeComponent = <T>(entityId: number, component: WorldComponent, keys: string[]) => {
  const data: any = {};
  const store = component.store;
  const booleanKeys = component.booleanKeys;
  for (let i = 0; i < keys.length; i++) {
    const key = keys[i];
    let value = store[key][entityId];
    if (value !== undefined) {
      if (value !== null && typeof value === "object") value = fastClone(value);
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

const serializeEntityWith = (entityId: number, entries: JSONComponentEntry[]): SerializedEntity => {
  const components: Record<string, any> = {};
  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i];
    if ((entry.masks[entityId] & entry.bitflag) === entry.bitflag) {
      components[entry.component.type] = serializeComponent(entityId, entry.component, entry.keys);
    }
  }
  return { entityId, components };
};

const serializeToJSON = (world: World) => {
  const entries = jsonComponentEntries(world);
  const dense = world.entitySparseSet.dense;
  const out = new Array<SerializedEntity>(dense.length);
  for (let i = 0; i < dense.length; i++) out[i] = serializeEntityWith(dense[i], entries);
  return out;
};

/**
 * State `entities` cannot express: values left behind by removed components, and `undefined` values whose
 * key has a default.
 */
const serializeLeftovers = (world: World): Pick<SerializedWorld, "residual" | "unset"> => {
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
      data[key] = fastClone(value);
    }
  }
  return {
    ...(residual.size ? { residual: Array.from(residual.values()).sort((a, b) => a.entityId - b.entityId) } : {}),
    ...(unset.length ? { unset } : {}),
  };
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

/** Serializes into the shared scratch buffer and returns the number of bytes written. */
const serializeWorldToScratch = (
  world: World,
  maxBytes = 20000000,
  shadows: DeltaShadows | null = null,
  pending: DeltaConsumer | null = null,
  force = false,
) => {
  getScratch(maxBytes);
  // Ids are below `size` and the cursor is at most `size`, so 16 bits suffice (with 0xffff left free
  // as the missing-slot marker) while size fits in 16 bits.
  // Deltas can also reach ids above `size` after a smaller world was loaded.
  const wide =
    world.size > 0xffff || world.entityCursor > 0xffff || (pending !== null && (world as any)[$capacity] > 0xffff);

  let where = 0;

  reserve(where, 4);
  scratchView!.setUint16(where, SERIALIZER_VERSION);
  where += 2;

  // mode byte: 0 = full, 1 = delta
  scratchView!.setUint8(where, pending ? 1 : 0);
  where += 1;

  // index width byte: 2 or 4
  scratchView!.setUint8(where, wide ? 4 : 2);
  where += 1;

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

  where = serializeEntities(world, where, wide, shadows, pending, force);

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
    const serializedWorld: SerializedWorld = {
      frame: world.frame,
      entitySparseSet: {
        dense: [...world["entitySparseSet"].dense],
        sparse: sparseToArray(world["entitySparseSet"]),
      },
      removed: [...world["removed"]],
      entities: serializeToJSON(world),
      ...serializeLeftovers(world),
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
    return Base64.fromUint8Array(serializeWorldView(world));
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

  const serializeToScratch = (maxBytes: number): number => {
    if (!shadows || !consumer) {
      shadows = { masks: [], numbers: new Map(), values: new Map() };
      // Already in the full payload, but the world's other serializers still need them.
      consumeDeltaDirtyTracking(world);
      consumer = addDeltaConsumer(world);
      try {
        return serializeWorldToScratch(world, maxBytes, shadows, null);
      } catch (e) {
        reset();
        throw e;
      }
    }
    consumeDeltaDirtyTracking(world);
    const force = failed;
    failed = true;
    const length = serializeWorldToScratch(world, maxBytes, shadows, consumer, force);
    failed = false;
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
