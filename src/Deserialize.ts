import { $received, $staleEntities } from "./Internal";
/* eslint-disable @typescript-eslint/no-non-null-assertion */
/* eslint-disable prefer-const */
import { Base64 } from "js-base64";

import type { Schema } from "./Schema";
import {
  NULL_FLAG,
  SERIALIZER_VERSION,
  SERIALIZER_MIN_VERSION,
  UNDEFINED_FLAG,
  configInfo,
  cloneShared,
  createCloneMemo,
  fastClone,
  getSerialPlan,
  readLatin1,
  type ValueConfig,
} from "./Serialize";
import { SparseSet } from "./SparseSet";
import { $parentArray, resetStore } from "./Storage";
import type {
  Query,
  SerializedEntity,
  SerializedQuery,
  SerializedWorld,
  SharedPath,
  World,
  WorldComponent,
} from "./Types";
import { readInto, INDEX_IO, Reader } from "./BinaryIO";
import { objectsIn, readShapes, readValue } from "./ValueCodec";
import { getDeltaHolder, getDirtyBucket, getState, markBucket, resyncDeltaConsumers } from "./DeltaTracking";
import { componentKeyMap } from "./Component";
import {
  addComponent,
  cloneDefault,
  createWorld,
  getComponentDefaults,
  getWorldCapacity,
  hasComponent,
  markComponentDirty,
  rebuildComponentBitTable,
  setValues,
  sortComponentQueries,
  updateReuseThreshold,
  type CreateWorldOptions,
} from "./World";
import { $queryOrder, queryAddEntity, queryCheckEntity } from "./Query";
import { $boundQuery, $boundWorld, type SystemImpl } from "./System";
import { $markShared } from "./SharedValues";
import { loadShared, queryKeyOf, workerLink } from "./WorldWorker";

function reviver(key: string, value: any) {
  if (typeof value === "object" && value !== null) {
    if (value.dataType === "Map") {
      return new Map(value.value);
    }
    if (value.dataType === "Set") {
      return new Set(value.value);
    }
  }
  return value;
}

// Out-parameter for deserializeValue (avoids allocating a [where, value] tuple per value).
let valueOut: any = undefined;

const deserializeValue = (
  where: number,
  view: DataView,
  bytes: Uint8Array,
  key: string,
  config: ValueConfig,
  complexData: any,
): number => {
  const flag = view.getUint8(where);
  if (flag === NULL_FLAG) {
    valueOut = null;
    return where + 1;
  }
  if (flag === UNDEFINED_FLAG) {
    valueOut = undefined;
    return where + 1;
  }
  where += 1;

  const info = configInfo(config);

  switch (info.type) {
    case "string": {
      const length = view.getUint8(where);
      where += 1;
      valueOut = readLatin1(bytes, where, length);
      return where + length;
    }
    case "array": {
      const count = view.getUint16(where);
      where += 2;
      const array = new Array(count);
      for (let i = 0; i < count; i++) {
        where = deserializeValue(where, view, bytes, "index", config.items, complexData);
        array[i] = valueOut;
      }
      valueOut = array;
      return where;
    }
    case "number": {
      valueOut = view.getFloat64(where);
      return where + 8;
    }
    case "boolean": {
      valueOut = view.getUint8(where) === 1;
      return where + 1;
    }
    case "object": {
      if (info.complex) {
        valueOut = complexData[key];
        return where;
      }
      const objectValue: any = {};
      const properties = config.properties!;
      const keys = Object.keys(properties);
      for (let i = 0; i < keys.length; i++) {
        const propKey = keys[i];
        where = deserializeValue(where, view, bytes, propKey, properties[propKey], complexData?.[propKey]);
        objectValue[propKey] = valueOut;
      }
      valueOut = objectValue;
      return where;
    }
    default:
      throw new Error(`Unsupported object type: ${config.type}`);
  }
};

const deserializeFauxProp = (
  where: number,
  eid: number,
  view: DataView,
  bytes: Uint8Array,
  prop: any,
  key: string,
  config: ValueConfig,
  complexData: undefined | any,
): number => {
  if (complexData !== undefined) {
    // Already decoded (and revived) as part of the trailing JSON block.
    prop[eid] = complexData;
    return where + 1;
  }

  where = deserializeValue(where, view, bytes, key, config, undefined);
  const value = valueOut;
  valueOut = undefined;
  if (value !== undefined) {
    prop[eid] = value;
  }

  return where;
};

/** Entity section of v4 and v5 payloads, where a value implies that the entity has the component. */
const deserializeLegacyEntities = (world: World, where: number, view: DataView, bytes: Uint8Array) => {
  const columns = getSerialPlan(world);
  const entitySize = view.getUint32(where);
  where += 4;

  const complexWhere = where + entitySize + 4;
  const complexSize = view.getUint32(where + entitySize);

  const complexEntityData = JSON.parse(readLatin1(bytes, complexWhere, complexSize), reviver);
  const entityMasks = world.entityMasks;

  while (where < complexWhere - 4) {
    // pid
    const pid = view.getUint16(where);
    where += 2;

    // entity count
    const entityCount = view.getUint32(where);
    where += 4;

    // component property and its per-column invariants (resolved once per world layout)
    const column = columns[pid];
    const prop: any = column.prop;
    const schema = column.schema;
    const componentType = column.componentType;
    const worldComponent = column.component;
    const masks = worldComponent ? entityMasks[worldComponent.generationId] : null;
    const bitflag = worldComponent ? worldComponent.bitflag : 0;
    const isTagComponent = column.isTagComponent;
    const kind = column.kind;
    const elementIO = column.elementIO;
    const indexIO = column.indexIO;
    const indexBytes = column.indexBytes;
    const fauxKey = column.fauxKey;
    const fauxConfig = column.fauxConfig!;

    // Get the entities and set their prop values
    for (let i = 0; i < entityCount; i++) {
      const eid = view.getUint32(where);
      where += 4;

      const isMember = masks ? (masks[eid] & bitflag) === bitflag : hasComponent(world, schema, eid);
      if (!isMember) {
        addComponent(world, schema, eid);
      }

      if (isTagComponent) {
        continue;
      }

      if (kind === 1) {
        const array = prop[eid];
        const idxIO = indexIO!;
        const elemIO = elementIO!;
        const elemBytes = elemIO.bytes;
        const count = idxIO.read(view, where);
        where += indexBytes;

        // iterate over count
        for (let j = 0; j < count; j++) {
          const index = idxIO.read(view, where);
          where += indexBytes;

          array[index] = elemIO.read(view, where);
          where += elemBytes;
        }
      } else if (kind === 2) {
        const elemIO = elementIO!;
        prop[eid] = elemIO.read(view, where);
        where += elemIO.bytes;
      } else {
        where = deserializeFauxProp(
          where,
          eid,
          view,
          bytes,
          prop,
          fauxKey,
          fauxConfig,
          complexEntityData[eid]?.[componentType]?.[fauxKey],
        );
      }
    }
  }
};

/** Entity section of v6 payloads: masks and values are separate, so values can exist without the component. */
const deserializeEntities = (world: World, reader: Reader, wide: boolean, isDelta: boolean) => {
  const { view } = reader;
  const capacity = getWorldCapacity(world);
  const eidBytes = wide ? 4 : 2;
  // Loaded changes are passed on to this world's own delta serializers.
  const tracking = isDelta ? getState(world) : undefined;

  const generations = reader.u16();
  while (world.entityMasks.length < generations) world.entityMasks.push(new Uint32Array(world.size));
  for (let g = 0; g < generations; g++) {
    const masks = world.entityMasks[g];
    const count = reader.u32();
    let where = reader.where;
    for (let i = 0; i < count; i++) {
      const eid = readIndex(view, where, wide);
      masks[eid] = view.getUint32(where + eidBytes);
      where += eidBytes + 4;
      if (tracking) markBucket(tracking.entities, eid);
    }
    reader.where = where;
  }

  const columns = getSerialPlan(world);
  // References only point at values this payload does not change, so each value is listed once.
  const listed = new Map<any, object[]>();
  reader.held = (pid, eid, id) => {
    const value = (columns[pid]?.prop as any)?.[eid];
    let objects = listed.get(value);
    if (objects === undefined) listed.set(value, (objects = objectsIn(value)));
    return objects[id];
  };
  // The key lists come last, the values refer to them.
  const shapesWhere = reader.u32();
  if (shapesWhere) {
    const columnsWhere = reader.where;
    reader.where = shapesWhere;
    readShapes(reader);
    reader.where = columnsWhere;
  }
  const columnCount = reader.u16();
  for (let c = 0; c < columnCount; c++) {
    const { prop, kind, elementIO, indexIO, indexBytes } = columns[reader.u16()];
    const count = reader.u32();
    const bucket = tracking ? getDirtyBucket(tracking, world, prop) : null;
    if (kind === 3) {
      const markShared: ((eid: number) => void) | undefined = (prop as any)[$markShared];
      for (let i = 0; i < count; i++) {
        const eid = readIndex(view, reader.where, wide);
        reader.where += eidBytes;
        const value = readValue(reader);
        if (eid >= capacity) continue;
        prop[eid] = value;
        if (bucket) markBucket(bucket, eid);
        if (markShared) markShared(eid);
      }
    } else if (kind === 2) {
      const { id, bytes } = elementIO!;
      let where = reader.where;
      for (let i = 0; i < count; i++) {
        const eid = readIndex(view, where, wide);
        readInto(prop, eid, view, where + eidBytes, id);
        where += eidBytes + bytes;
        if (bucket && eid < capacity) markBucket(bucket, eid);
      }
      reader.where = where;
    } else {
      const flat = (prop as any)[$parentArray];
      const length: number = prop[0].length;
      const { id, bytes } = elementIO!;
      for (let i = 0; i < count; i++) {
        const eid = readIndex(view, reader.where, wide);
        reader.where += eidBytes;
        const start = eid * length;
        const changed = reader.varint();
        const whole = changed === length;
        let where = reader.where;
        for (let j = 0; j < changed; j++) {
          let index = j;
          if (!whole) {
            index = indexIO!.read(view, where);
            where += indexBytes;
          }
          readInto(flat, start + index, view, where, id);
          where += bytes;
        }
        reader.where = where;
        if (bucket && eid < capacity) markBucket(bucket, eid);
      }
    }
  }
};

/** Reads an entity id or count, written as uint32 when `wide` and uint16 otherwise. */
const readIndex = (view: DataView, where: number, wide: boolean) =>
  wide ? view.getUint32(where) : view.getUint16(where);

const readDenseFromBuffer = (where: number, view: DataView, wide: boolean): [number, number[]] => {
  const step = wide ? 4 : 2;
  const denseLength = readIndex(view, where, wide);
  where += step;
  const dense: number[] = new Array(denseLength);
  if (wide) {
    for (let i = 0; i < denseLength; i++) {
      const value = view.getUint32(where + i * 4);
      dense[i] = value === 0xffffffff ? -1 : value;
    }
  } else {
    for (let i = 0; i < denseLength; i++) {
      const value = view.getUint16(where + i * 2);
      dense[i] = value === 0xffff ? -1 : value;
    }
  }
  return [where + denseLength * step, dense];
};

const deserializeString = (where: number, view: DataView, bytes: Uint8Array): [number, string] => {
  const length = view.getUint16(where);
  where += 2;
  const str = readLatin1(bytes, where, length);
  where += length;
  return [where, str];
};

const deserializeNumberObject = (where: number, view: DataView): [number, { [key: number]: number }] => {
  const numObj: { [key: number]: number } = {};

  const length = view.getUint16(where);
  where += 2;

  for (let i = 0; i < length; i++) {
    const key = view.getUint32(where);
    where += 4;
    const value = view.getFloat64(where);
    where += 8;
    numObj[key] = value;
  }

  return [where, numObj];
};

const deserializeNumberArray = (where: number, view: DataView): [number, number[]] => {
  const length = view.getUint16(where);
  where += 2;
  const arr: number[] = [];
  for (let i = 0; i < length; i++) {
    arr.push(view.getFloat64(where));
    where += 8;
  }

  return [where, arr];
};

const deserializeUintArray = (where: number, view: DataView, wide: boolean): [number, number[]] => {
  const step = wide ? 4 : 2;
  const length = readIndex(view, where, wide);
  where += step;
  const arr: number[] = new Array(length);
  for (let i = 0; i < length; i++) {
    arr[i] = readIndex(view, where, wide);
    where += step;
  }

  return [where, arr];
};

const maxGenerationIdOf = (world: World) => {
  let max = -Infinity;
  world.componentMap.forEach((c) => {
    if (c.generationId > max) max = c.generationId;
  });
  return max;
};

/****************************************************
 *
 * In-place layout updates
 *
 * Deserialization updates the world's existing WorldComponent and Query objects instead of replacing
 * them. That keeps accessor objects (`world(C, eid)`), systems' bound queries and the serializer's
 * column plan valid across deserialize/applyDelta, and keeps componentList, componentSchemaStore and
 * componentMap pointing at the same objects.
 *
 ****************************************************/

type ComponentLayoutEntry = { type: string; generationId: number; bitflag: number };

/** The other side of a world with a worker keeps its own layout. */
const assertSharedLayout = (world: World, entries: ComponentLayoutEntry[]) => {
  const { componentMap } = world;
  const same = ({ type, generationId, bitflag }: ComponentLayoutEntry) => {
    const component = componentMap.get(componentKeyMap.get(type)!);
    return component !== undefined && component.generationId === generationId && component.bitflag === bitflag;
  };
  if (workerLink(world) && !(entries.length === componentMap.size && entries.every(same))) {
    throw new Error("minECS - a world with a worker can only load worlds with the same components");
  }
};

/** Empty masks. A world with a worker keeps its arrays, which the page reads. */
const resetMasks = (world: World, size: number) => {
  if (workerLink(world)) world.entityMasks.forEach((masks) => masks.fill(0));
  else world.entityMasks = [new Uint32Array(size)];
};

const applyComponentLayout = (
  world: World,
  entries: ComponentLayoutEntry[],
  payloadBitflag: number,
  resetStores: boolean,
) => {
  const oldMap = world.componentMap;
  const schemas: (typeof Schema)[] = new Array(entries.length);
  let sameOrder = oldMap.size === entries.length;
  let layoutChanged = false;

  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i];
    const schema = componentKeyMap.get(entry.type)!;
    schemas[i] = schema;
    const component = oldMap.get(schema);
    if (!component) throw new Error(`minECS - component ${entry.type} is not registered in this world`);
    if (component.generationId !== entry.generationId || component.bitflag !== entry.bitflag) {
      component.generationId = entry.generationId;
      component.bitflag = entry.bitflag;
      layoutChanged = true;
    }
    if (resetStores) resetStore(component.store);
  }

  if (sameOrder) {
    let i = 0;
    for (const schema of oldMap.keys()) {
      if (schema !== schemas[i++]) {
        sameOrder = false;
        break;
      }
    }
  }

  world.bitflag = payloadBitflag;
  if (!sameOrder) {
    // Serialized order defines column ids, so the map follows it. Components the payload does not
    // mention go at the end, with fresh bits allocated after the payload's last one (as
    // registerComponent would) so they cannot collide with a payload component's bit.
    const map = new Map<typeof Schema, WorldComponent>();
    for (let i = 0; i < schemas.length; i++) map.set(schemas[i], oldMap.get(schemas[i])!);
    let generationId = 0;
    for (let i = 0; i < entries.length; i++)
      if (entries[i].generationId > generationId) generationId = entries[i].generationId;
    // incrementBitflag starts a new generation when the bit wraps back to 1.
    if (entries.length && payloadBitflag === 1) generationId++;
    oldMap.forEach((component, schema) => {
      if (map.has(schema)) return;
      component.generationId = generationId;
      component.bitflag = world.bitflag;
      world.bitflag *= 2;
      if (world.bitflag >= 2 ** 31) {
        world.bitflag = 1;
        generationId++;
      }
      if (resetStores) resetStore(component.store);
      map.set(schema, component);
    });
    world.componentMap = map;
    layoutChanged = true;
  }

  if (layoutChanged) rebuildComponentBitTable(world);
};

/** Makes sure entityMasks has a generation of `size` entities for every component in the world. */
const ensureMaskGenerations = (world: World, size: number) => {
  const max = maxGenerationIdOf(world);
  for (let g = 0; g < world.entityMasks.length; g++) {
    const masks = world.entityMasks[g];
    if (masks.length >= size) continue;
    world.entityMasks[g] = new Uint32Array(size);
    world.entityMasks[g].set(masks);
  }
  while (world.entityMasks.length <= max) world.entityMasks.push(new Uint32Array(size));
};

type QueryData = {
  name: string;
  queryKey: string;
  dense: number[];
  toRemoveDense: number[];
  masks: { [key: number]: number };
  generations: number[];
};

/**
 * Updates (or creates) the world's queries from serialized data. Returns the set of queries the
 * payload described and whether the world's list of queries changed.
 */
const applyQueries = (world: World, data: QueryData[], isDelta = false): { seen: Set<Query>; created: boolean } => {
  const seen = new Set<Query>();
  let created = false;
  for (let i = 0; i < data.length; i++) {
    const d = data[i];
    let query = world.queryMap.get(d.name);
    if (query) {
      if (isDelta) {
        query.sync(d.dense);
        query.toRemove.sync(d.toRemoveDense);
      } else {
        query.reset(d.dense);
        query.toRemove.reset(d.toRemoveDense);
      }
      query.masks = d.masks;
      query.generations = d.generations;
      query.queryKey = d.queryKey;
    } else {
      const set = SparseSet();
      set.reset(d.dense);
      const toRemove = SparseSet();
      toRemove.reset(d.toRemoveDense);
      query = Object.assign(set, {
        generations: d.generations,
        masks: d.masks,
        toRemove,
        queryKey: d.queryKey,
      });
      (query as any)[$queryOrder] = world.queries.size;
      world.queryMap.set(d.name, query);
      world.queries.add(query);
      created = true;
    }
    seen.add(query);
  }
  if (orderQueries(world, data)) created = true;
  return { seen, created };
};

const systemQueries = (world: World) => {
  const queries = new Set<Query>();
  const collect = (system: SystemImpl) => {
    const query = system[$boundQuery];
    if (query && system[$boundWorld] === world) queries.add(query);
  };
  world.systemQueryMap.forEach((systems) => systems.forEach(collect));
  // Draw systems on the page.
  workerLink(world)?.memory.draw.forEach(({ types }) => {
    const query = world.queryMap.get(queryKeyOf(types));
    if (query) queries.add(query);
  });
  return queries;
};

/**
 * Puts the world's queries in payload order, which decides hook order. Queries the payload lacks are
 * dropped (they are created again on next use) unless a system is bound to them.
 */
const orderQueries = (world: World, data: QueryData[]): boolean => {
  const names = Array.from(world.queryMap.keys());
  if (names.length === data.length && names.every((name, i) => name === data[i].name)) return false;
  const old = world.queryMap;
  const bound = systemQueries(world);
  const next = new Map<string, Query>();
  for (let i = 0; i < data.length; i++) next.set(data[i].name, old.get(data[i].name)!);
  old.forEach((query, name) => {
    if (!next.has(name) && bound.has(query)) next.set(name, query);
  });
  world.queryMap = next;
  world.queries.clear();
  next.forEach((query) => {
    (query as any)[$queryOrder] = world.queries.size;
    world.queries.add(query);
  });
  return true;
};

/** Clears the component masks of removed entities, which v4 and v5 deltas do not carry. */
const clearRemovedEntityMasks = (world: World, previousDense: number[]) => {
  const alive = world.entitySparseSet;
  const masks = world.entityMasks;
  for (let i = 0; i < previousDense.length; i++) {
    const eid = previousDense[i];
    if (eid == null || alive.has(eid)) continue;
    for (let g = 0; g < masks.length; g++) masks[g][eid] = 0;
  }
};

/** Empties the world of entities and query membership, keeping its layout, size and frame. */
const clearEntities = (world: World) => {
  world.entitySparseSet.reset([]);
  world.removed = [];
  world.entityCursor = 0;
  for (let g = 0; g < world.entityMasks.length; g++) world.entityMasks[g].fill(0);
  world.componentMap.forEach((component) => resetStore(component.store));
  world.queryMap.forEach((query) => {
    query.reset();
    query.toRemove.reset();
  });
  world.dirtyQueries.clear();
};

/** Recomputes membership for world queries that the payload did not describe. */
const recomputeUnseenQueries = (world: World, seen: Set<Query>) => {
  world.queryMap.forEach((query) => {
    if (seen.has(query)) return;
    // Component bits may have moved, so the query's masks are rebuilt from its components.
    const masks: { [key: number]: number } = {};
    const generations: number[] = [];
    const types = query.queryKey.split("|");
    for (let i = 0; i < types.length; i++) {
      const component = world.componentMap.get(componentKeyMap.get(types[i])!);
      if (!component) continue;
      if (!masks[component.generationId]) {
        masks[component.generationId] = 0;
        generations.push(component.generationId);
      }
      masks[component.generationId] |= component.bitflag;
    }
    query.masks = masks;
    query.generations = generations;
    query.reset();
    query.toRemove.reset();
    const dense = world.entitySparseSet.dense;
    for (let i = 0; i < dense.length; i++) {
      const eid = dense[i];
      if (queryCheckEntity(world, query, eid)) queryAddEntity(query, eid);
    }
  });
};

/**
 * Entity data is applied with component→query links detached, so addComponent during deserialization
 * neither touches query membership nor fires system init hooks (membership comes from the payload).
 */
const detachComponentQueries = (world: World) => {
  const saved = new Map<WorldComponent, Query[]>();
  world.componentMap.forEach((component) => {
    saved.set(component, component.queries);
    component.queries = [];
  });
  return saved;
};

const reattachComponentQueries = (world: World, saved: Map<WorldComponent, Query[]>, rebuild: boolean) => {
  if (!rebuild) {
    saved.forEach((queries, component) => {
      component.queries = queries;
    });
    return;
  }
  // Same order as createWorld: the systems' queries sorted, then the rest in creation order.
  const link = (wanted: boolean) =>
    world.queryMap.forEach((query) => {
      if (world.systemQueryMap.has(query.queryKey) !== wanted) return;
      const components = query.queryKey.split("|");
      for (let i = 0; i < components.length; i++) {
        world.componentMap.get(componentKeyMap.get(components[i])!)!.queries.push(query);
      }
    });
  world.componentMap.forEach((component) => {
    component.queries = [];
  });
  link(true);
  world.componentMap.forEach((component) => {
    sortComponentQueries(world, component.schema);
  });
  link(false);
};

/****************************************************
 *
 * Binary
 *
 ****************************************************/

const toViews = (buffer: ArrayBuffer | ArrayBufferView) => {
  if (ArrayBuffer.isView(buffer)) {
    return {
      view: new DataView(buffer.buffer, buffer.byteOffset, buffer.byteLength),
      bytes: new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength),
    };
  }
  return { view: new DataView(buffer), bytes: new Uint8Array(buffer) };
};

const readerAt = (view: DataView, where: number) =>
  new Reader(view, new Uint8Array(view.buffer, view.byteOffset, view.byteLength), where);

/**
 * Reads the world size from a binary payload's header, or returns null for a header-only (empty v4)
 * payload. Throws on an unsupported version.
 */
const readPayloadSize = (view: DataView): number | null => {
  const version = view.getUint16(0);
  if (version < SERIALIZER_MIN_VERSION || version > SERIALIZER_VERSION) {
    throw new Error(`Mismatched serializer version: ${version}, expected: ${SERIALIZER_VERSION}`);
  }
  const mode = view.getUint8(2);
  let where = 3;
  if (where >= view.byteLength) return null;
  let wide = false;
  if (version >= 5) {
    const width = view.getUint8(where);
    where += 1;
    if (width !== 2 && width !== 4) throw new Error(`minECS - invalid index width ${width}`);
    wide = width === 4;
  }
  if (version >= 6 && mode) {
    const reader = readerAt(view, where);
    reader.varint();
    if (mode === 2) {
      reader.varint();
      return reader.varint();
    }
    where = reader.where;
  }
  const step = wide ? 4 : 2;
  // entity list, free list, cursor, then size
  where += (readIndex(view, where, wide) + 1) * step;
  where += (readIndex(view, where, wide) + 1) * step;
  where += step;
  return readIndex(view, where, wide);
};

/** Throws, before anything is changed, when the payload holds more entities than the world's stores. */
const assertFits = (world: World, size: number) => {
  const capacity = getWorldCapacity(world);
  if (size > capacity) {
    throw new Error(
      `minECS - the payload is for a world of size ${size} but this world was created with size ${capacity}; ` +
        `create the target with createWorld(${size}) or call deserializeWorld without a world`,
    );
  }
};

/** Everything in a payload except masks and values. */
type PayloadHeader = {
  dense: number[];
  removed: number[];
  entityCursor: number;
  size: number;
  bitflag: number;
  frame: number;
  layout: ComponentLayoutEntry[];
  queries: QueryData[];
  dirty: string[];
};

/** What a replica keeps of its last delta. Not the live lists, since reading a query changes those. */
type Received = { sequence: number; header: PayloadHeader };

const readHeader = (
  view: DataView,
  bytes: Uint8Array,
  where: number,
  version: number,
  wide: boolean,
): [number, PayloadHeader] => {
  const step = wide ? 4 : 2;
  let dense: number[];
  [where, dense] = readDenseFromBuffer(where, view, wide);
  let removed: number[];
  [where, removed] = deserializeUintArray(where, view, wide);
  const entityCursor = readIndex(view, where, wide);
  const size = readIndex(view, where + step, wide);
  where += step * 2;
  const bitflag = view.getUint32(where);
  const frame = view.getUint32(where + 4);
  where += 8;

  const readString = (): string => {
    let str: string;
    if (version >= 6) {
      const reader = new Reader(view, bytes, where);
      str = reader.text();
      where = reader.where;
    } else [where, str] = deserializeString(where, view, bytes);
    return str;
  };

  const componentMapSize = view.getUint16(where);
  where += 2;
  const layout: ComponentLayoutEntry[] = new Array(componentMapSize);
  for (let i = 0; i < componentMapSize; i++) {
    const type = readString();
    layout[i] = { type, generationId: view.getUint32(where), bitflag: view.getUint32(where + 4) };
    where += 8;
  }

  const queryMapSize = view.getUint16(where);
  where += 2;
  const queries: QueryData[] = new Array(queryMapSize);
  for (let i = 0; i < queryMapSize; i++) {
    const name = readString();
    let dense: number[];
    [where, dense] = readDenseFromBuffer(where, view, wide);
    let toRemoveDense: number[];
    [where, toRemoveDense] = readDenseFromBuffer(where, view, wide);
    const queryKey = readString();
    let masks: Record<number, number>;
    [where, masks] = deserializeNumberObject(where, view);
    let generations: number[];
    [where, generations] = deserializeNumberArray(where, view);
    queries[i] = { name, queryKey, dense, toRemoveDense, masks, generations };
  }

  const dirtySize = view.getUint16(where);
  where += 2;
  const dirty: string[] = new Array(dirtySize);
  for (let i = 0; i < dirtySize; i++) dirty[i] = readString();

  return [where, { dense, removed, entityCursor, size, bitflag, frame, layout, queries, dirty }];
};

const patchList = (reader: Reader, list: number[]) => {
  const length = reader.varint() - 1;
  if (length < 0) return;
  if (list.length > length) list.length = length;
  let at = 0;
  for (let count = reader.varint(); count; count = reader.varint()) {
    at += reader.varint();
    for (; count; count--) list[at++] = reader.varint() - 1;
  }
};

/** Brings the header of the previous delta up to date. Doing it twice changes nothing. */
const patchHeader = (header: PayloadHeader, view: DataView, where: number): number => {
  const reader = readerAt(view, where);
  header.entityCursor = reader.varint();
  header.size = reader.varint();
  header.bitflag = reader.u32();
  header.frame = reader.u32();
  patchList(reader, header.dense);
  patchList(reader, header.removed);
  header.queries.forEach((query) => {
    patchList(reader, query.dense);
    patchList(reader, query.toRemoveDense);
  });
  header.dirty = header.queries.filter(() => reader.varint()).map(({ name }) => name);
  return reader.where;
};

export const deserializeFromBuffer = (
  world: World,
  buffer: ArrayBuffer | ArrayBufferView,
  options?: { skipStoreReset?: boolean },
) => {
  const { view, bytes } = toViews(buffer);
  // The changes in a v6 delta are marked one by one.
  const isMarked = !!options?.skipStoreReset && view.getUint16(0) >= 6;
  loadShared(world, !isMarked, () => loadBuffer(world, view, bytes, options));
};

const loadBuffer = (
  world: World,
  view: DataView,
  bytes: Uint8Array,
  options: { skipStoreReset?: boolean } | undefined,
) => {
  const payloadSize = readPayloadSize(view);
  if (payloadSize !== null) assertFits(world, payloadSize);

  let where = 0;

  const version = view.getUint16(where);
  where += 2;

  const mode = view.getUint8(where);
  where += 1;

  if (where >= view.byteLength) {
    // Header-only payload: older serializers wrote an empty world this way.
    clearEntities(world);
    (world as any)[$staleEntities] = undefined;
    (world as any)[$received] = undefined;
    resyncDeltaConsumers(world);
    return;
  }

  // v5 adds an index width byte (2 or 4); v4 always used 2.
  let wide = false;
  if (version >= 5) {
    const width = view.getUint8(where);
    where += 1;
    if (width !== 2 && width !== 4) throw new Error(`minECS - invalid index width ${width}`);
    wide = width === 4;
  }

  const isDelta = !!options?.skipStoreReset;
  let sequence = 0;
  if (version >= 6 && mode) {
    const reader = readerAt(view, where);
    sequence = reader.varint();
    where = reader.where;
  }

  let header: PayloadHeader;
  if (mode === 2) {
    const received: Received | null | undefined = (world as any)[$received];
    if (!received || (sequence !== received.sequence && sequence !== received.sequence + 1)) {
      throw new Error(
        `minECS - delta ${sequence} does not follow ` +
          `${received ? `delta ${received.sequence}` : "a payload with whole lists"}; was one skipped?`,
      );
    }
    header = received.header;
    where = patchHeader(header, view, where);
  } else [where, header] = readHeader(view, bytes, where, version, wide);
  assertSharedLayout(world, header.layout);
  (world as any)[$staleEntities] = undefined;

  // v4 and v5 deltas keep the receiver's masks, so entities that were removed since the last frame have
  // their component bits cleared here (otherwise they would still report components, and pass them on to
  // whatever entity reuses the id).
  const previousDense = version < 6 && isDelta ? world.entitySparseSet.dense.slice() : null;
  if (isDelta) world.entitySparseSet.sync(header.dense);
  else world.entitySparseSet.reset(header.dense);
  if (previousDense) clearRemovedEntityMasks(world, previousDense);

  world.removed = header.removed.slice();
  world.entityCursor = header.entityCursor;
  const { size } = header;
  if (world.size !== size) {
    world.size = size;
    updateReuseThreshold(world);
  }
  world.frame = header.frame;

  applyComponentLayout(world, header.layout, header.bitflag, !isDelta);
  if (!isDelta) resetMasks(world, size);
  ensureMaskGenerations(world, size);

  const { seen, created } = applyQueries(world, header.queries, isDelta);

  world.dirtyQueries.clear();
  for (let i = 0; i < header.dirty.length; i++) world.dirtyQueries.add(world.queryMap.get(header.dirty[i])!);

  const savedQueries = detachComponentQueries(world);
  try {
    if (version >= 6) {
      deserializeEntities(world, new Reader(view, bytes, where), wide, isDelta);
    } else deserializeLegacyEntities(world, where, view, bytes);
  } finally {
    reattachComponentQueries(world, savedQueries, created);
  }

  if (seen.size !== world.queryMap.size) recomputeUnseenQueries(world, seen);
  if (version < 6 || !isDelta) resyncDeltaConsumers(world);
  // Full payloads keep nothing: the delta after one has whole lists.
  (world as any)[$received] = version >= 6 && isDelta ? { sequence, header } : undefined;
};

/****************************************************
 *
 * JSON
 *
 ****************************************************/

const toArrayLike = (value: any): ArrayLike<number> => {
  if (value === null || typeof value !== "object") return [];
  if (Array.isArray(value) || ArrayBuffer.isView(value)) return value as ArrayLike<number>;
  const out: number[] = [];
  for (const key in value) {
    const index = Number(key);
    if (Number.isInteger(index) && index >= 0) out[index] = value[key];
  }
  return out;
};

const denseFromJSON = (dense: number[]) => dense.map((d) => (d === -1 ? null : d)) as number[];

/** Points every path at the object found at the first one. */
const linkShared = (world: World, paths: SharedPath[]) => {
  const locate = ([entityId, type, key, ...steps]: SharedPath): { parent: any; step: string | number } | null => {
    const schema = componentKeyMap.get(type);
    let parent: any = schema && world.componentMap.get(schema)?.store[key];
    let step: string | number = entityId;
    for (const next of steps) {
      parent = parent?.[step];
      step = next;
    }
    const there = parent !== null && typeof parent === "object" && Object.prototype.hasOwnProperty.call(parent, step);
    return there ? { parent, step } : null;
  };
  const [source, ...others] = paths.map(locate);
  if (!source) return;
  const value = source.parent[source.step];
  others.forEach((place) => {
    if (place) place.parent[place.step] = value;
  });
};

type LoadPlan = {
  component: WorldComponent;
  schema: any;
  masks: Uint32Array;
  keys: string[];
  columns: any[];
  isTyped: boolean[];
  defaults: ReturnType<typeof getComponentDefaults>;
};

const loadPlanFor = (world: World, type: string): LoadPlan => {
  const component = world.componentMap.get(componentKeyMap.get(type)!)!;
  const schema = component.schema as any;
  const store = component.store as any;
  const keys = Object.keys(store);
  const columns = keys.map((key) => store[key]);
  return {
    component,
    schema,
    masks: world.entityMasks[component.generationId],
    keys,
    columns,
    isTyped: columns.map((column) => ArrayBuffer.isView(column)),
    defaults: getComponentDefaults(component),
  };
};

const hasOwn = Object.prototype.hasOwnProperty;

export const deserializeFromJSON = (world: World, serializedWorld: SerializedWorld) =>
  loadShared(world, true, () => loadJSON(world, serializedWorld));

const loadJSON = (world: World, serializedWorld: SerializedWorld) => {
  assertFits(world, serializedWorld.size);
  const layout = serializedWorld.componentMap.map(([type, value]) => ({
    type,
    generationId: value.generationId,
    bitflag: value.bitflag,
  }));
  assertSharedLayout(world, layout);
  (world as any)[$staleEntities] = undefined;
  (world as any)[$received] = undefined;
  world.entityCursor = serializedWorld.entityCursor;
  world.entitySparseSet.reset(serializedWorld.entitySparseSet.dense);
  world.removed = [...serializedWorld.removed];
  world.frame = serializedWorld.frame;
  // The id reuse threshold depends on the size.
  if (world.size !== serializedWorld.size) {
    world.size = serializedWorld.size;
    updateReuseThreshold(world);
  }

  applyComponentLayout(world, layout, serializedWorld.bitflag, true);

  resetMasks(world, serializedWorld.size);
  ensureMaskGenerations(world, serializedWorld.size);

  const savedQueries = detachComponentQueries(world);
  let created = false;
  try {
    const memo = serializedWorld.shared ? createCloneMemo() : null;
    const { state } = getDeltaHolder(world);
    const plans = new Map<string, LoadPlan>();
    const writeComponent = (entityId: number, plan: LoadPlan, componentData: any) => {
      const keys = Object.keys(componentData);
      for (let i = 0; i < keys.length; i++) {
        const key = keys[i];
        const at = plan.keys[i] === key ? i : plan.keys.indexOf(key);
        const column = at < 0 ? (plan.component.store as any)[key] : plan.columns[at];
        const value = componentData[key];
        if (at >= 0 && plan.isTyped[at]) {
          column[entityId] = value;
          continue;
        }
        const current = column[entityId];
        if (ArrayBuffer.isView(current)) {
          // Fixed-length array: copy into the column's own view. Through JSON text a typed array
          // arrives as an index-keyed object.
          (current as unknown as Float64Array).set(toArrayLike(value));
        } else {
          // Cloned, so the payload can be loaded again.
          column[entityId] = memo ? cloneShared(value, memo) : fastClone(value);
        }
      }
    };
    /** addComponent for columns that were just reset, without the defaults that `componentData` replaces. */
    const loadComponent = (entityId: number, plan: LoadPlan, componentData: any) => {
      const { component, defaults, masks } = plan;
      let isNew = false;
      if (defaults === null || !world.entitySparseSet.has(entityId)) {
        // Throws the usual error.
        addComponent(world, plan.schema, entityId);
      } else if ((masks[entityId] & component.bitflag) !== component.bitflag) {
        if (state) markComponentDirty(state, world, component, entityId);
        for (let i = 0; i < defaults.length; i++) {
          const [key, value, needsClone, column, isFixed] = defaults[i];
          // A payload value can be shorter than a fixed array, whose default then shows behind it.
          if (isFixed) setValues(column, entityId, value);
          else if (!hasOwn.call(componentData, key)) column[entityId] = needsClone ? cloneDefault(value) : value;
        }
        masks[entityId] |= component.bitflag;
        if (state) markBucket(state.entities, entityId);
        isNew = true;
      }
      try {
        writeComponent(entityId, plan, componentData);
      } catch (error) {
        if (!isNew) throw error;
        // Leaves what addComponent would have: every default, then the values up to the broken one.
        defaults!.forEach(([, value, needsClone, column, isFixed]) => {
          if (isFixed) setValues(column, entityId, value);
          else column[entityId] = needsClone ? cloneDefault(value) : value;
        });
        writeComponent(entityId, plan, componentData);
      }
    };
    const eachComponent = (
      entities: SerializedEntity[],
      apply: (entityId: number, plan: LoadPlan, componentData: any) => void,
    ) => {
      entities.forEach(({ entityId, components }) => {
        const types = Object.keys(components);
        for (let i = 0; i < types.length; i++) {
          const type = types[i];
          let plan = plans.get(type);
          if (plan === undefined) plans.set(type, (plan = loadPlanFor(world, type)));
          apply(entityId, plan, components[type]);
        }
      });
    };
    eachComponent(serializedWorld.entities, loadComponent);
    if (serializedWorld.residual) eachComponent(serializedWorld.residual, writeComponent);
    serializedWorld.unset?.forEach(([entityId, type, key]) => {
      world.componentMap.get(componentKeyMap.get(type)!)!.store[key][entityId] = undefined;
    });
    serializedWorld.shared?.forEach((paths) => linkShared(world, paths));

    const queryMap = serializedWorld.queryMap;
    const queryData: QueryData[] = (serializedWorld.queryOrder ?? Object.keys(queryMap)).map((name) => {
      const q: SerializedQuery = queryMap[name];
      return {
        name,
        queryKey: q.queryKey,
        dense: denseFromJSON(q.dense),
        toRemoveDense: denseFromJSON(q.toRemove.dense),
        masks: { ...q.masks },
        generations: [...q.generations],
      };
    });
    const applied = applyQueries(world, queryData);
    created = applied.created;

    world.dirtyQueries.clear();
    for (let i = 0; i < serializedWorld.dirtyQueries.length; i++) {
      const query = world.queryMap.get(serializedWorld.dirtyQueries[i]);
      if (query) world.dirtyQueries.add(query);
    }

    if (applied.seen.size !== world.queryMap.size) recomputeUnseenQueries(world, applied.seen);
  } finally {
    reattachComponentQueries(world, savedQueries, created);
  }
  resyncDeltaConsumers(world);

  return world;
};

const decodeBase64 = (text: string): Uint8Array => {
  const native = (Uint8Array as any).fromBase64;
  if (native) {
    try {
      return native.call(Uint8Array, text);
    } catch {
      // Not strict base64 (URL-safe or stray characters), which Base64 accepts.
    }
  }
  return Base64.toUint8Array(text);
};

const assertNotDelta = (view: DataView) => {
  if (view.byteLength > 2 && view.getUint8(2) !== 0) {
    throw new Error(
      "minECS - this payload is a delta; apply it with applyDelta to a world that has the payloads before it",
    );
  }
};

/**
 * Loads a payload into `world`, or into a new world sized for the payload when none is given. A
 * given world must have been created at least as large as the payload's world. Pass
 * CreateWorldOptions instead of a world to create the new world with only those components and
 * systems (the payload's components must be among them).
 */
export const deserializeWorld = (
  serializedWorld: SerializedWorld | ArrayBuffer | ArrayBufferView | string,
  target?: World | CreateWorldOptions,
) => {
  let world = typeof target === "function" ? target : undefined;
  const options = typeof target === "function" ? undefined : target;
  if (serializedWorld instanceof ArrayBuffer || ArrayBuffer.isView(serializedWorld)) {
    const { view } = toViews(serializedWorld);
    const size = readPayloadSize(view);
    assertNotDelta(view);
    world ??= createWorld(size ?? undefined, options);
    deserializeFromBuffer(world, serializedWorld);
    return world;
  } else if (typeof serializedWorld === "string") {
    const bytes = decodeBase64(serializedWorld);
    const { view } = toViews(bytes);
    const size = readPayloadSize(view);
    assertNotDelta(view);
    world ??= createWorld(size ?? undefined, options);
    deserializeFromBuffer(world, bytes);
    return world;
  } else {
    world ??= createWorld((serializedWorld as SerializedWorld).size, options);
    return deserializeFromJSON(world, serializedWorld as SerializedWorld);
  }
};

export const applyDelta = (buffer: ArrayBuffer | ArrayBufferView, world: World) => {
  const { view } = toViews(buffer);
  // read mode byte after version (2 bytes)
  const mode = view.getUint8(2);
  if (mode !== 1 && mode !== 2) {
    throw new Error(`applyDelta expects delta mode (1), got: ${mode}`);
  }
  deserializeFromBuffer(world, buffer, { skipStoreReset: true });
};
