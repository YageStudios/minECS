/* eslint-disable @typescript-eslint/no-non-null-assertion */
/**
 * Strings, objects and arrays without a fixed length of a world with a worker.
 *
 * JavaScript values cannot be shared, so the worker writes the ones that changed as bytes and the page reads
 * them back when it needs them. Every value has a cell: where its bytes are, and a version that goes up with
 * every change. An object that several values hold gets a cell of its own, so it is one object on the page too.
 */
import type { DirtyBucket } from "./DeltaTracking";
import { drainBucket, markBucket } from "./DeltaTracking";
import { getScratch, Reader, scratchBytes, writeVarint } from "./BinaryIO";
import type { KeyCodec, Shape } from "./ValueCodec";
import {
  createObjectTable,
  createShapeTable,
  emptyLike,
  fillObject,
  isSentAsJSON,
  MAX_SHAPES,
  readShapes,
  readValue,
  resetObjectTable,
  writeShapes,
  writeValue,
} from "./ValueCodec";
import type { WorldLink } from "./WorldWorker";
import { readOnly } from "./WorldWorker";

const POINTER = 0;
const VERSION = 1;

/** Pointers of values that need no bytes. Others count units of 8 bytes. */
const UNSET = 0;
const NULL = -1;

const HEAP_START = 1 << 16;
const HEAP_MAX = 2 ** 31;
const OBJECTS_MAX = 2 ** 27;

type Memory = {
  /** Goes up when objects with their own cell changed. */
  state: Int32Array;
  shapes: Int32Array;
  heap: any;
  bytes: Uint8Array;
  words: Int32Array;
  objects: Int32Array;
  objectsBuffer: any;
};

/** Both sides open the memory at the same point. Views without a length follow a buffer that grows. */
const openMemory = (link: WorldLink): Memory => {
  const state = new Int32Array(link.alloc!(8));
  const shapes = new Int32Array(link.alloc!(MAX_SHAPES * 8));
  const heap = link.allocGrowable(HEAP_START, HEAP_MAX);
  const objectsBuffer = link.allocGrowable(HEAP_START, OBJECTS_MAX);
  return {
    state,
    shapes,
    heap,
    bytes: new Uint8Array(heap),
    words: new Int32Array(heap),
    objects: new Int32Array(objectsBuffer),
    objectsBuffer,
  };
};

const cellsFor = (link: WorldLink) => new Int32Array(link.alloc!((link.memory.size + 1) * 8));

const grow = (buffer: any, needed: number) => {
  if (needed > buffer.maxByteLength) {
    throw new Error("minECS - the strings and objects of this world do not fit in shared memory");
  }
  let size = buffer.byteLength;
  while (size < needed) size *= 2;
  buffer.grow(Math.min(size, buffer.maxByteLength));
};

/****************************************************
 *
 * Worker
 *
 ****************************************************/

/** On a column in the worker: notes that the value of an entity may have changed. */
export const $markShared = Symbol("markShared");

/** An object with its own cell. */
type SharedObject = { index: number; generation: number; published: boolean; flushed: number; ref: WeakRef<object> };

type ValueColumn = { values: any; cells: Int32Array; dirty: DirtyBucket; holds: (eid: number) => boolean };

/** The columns of one component. */
export type ComponentValues = {
  mark(eid: number): void;
  /** Lets the page see the values of an entity that is about to get the component. */
  publish(eid: number): void;
};

export type ValueWriter = {
  /** Returns what notes that a value may have changed. `holds` tells if an entity has the component. */
  addColumn(values: any, holds: (eid: number) => boolean): (eid: number) => void;
  group(columns: any[]): ComponentValues | null;
  flush(): void;
  /** After a load. `all` compares every value. */
  loaded(all: boolean): void;
  /** After the lists of a load: values that are unset now, of entities that have the component. */
  publishUnset(): void;
};

export const createValueWriter = (link: WorldLink): ValueWriter => {
  const { state, shapes, heap, bytes, words, objects, objectsBuffer } = openMemory(link);
  const stride = link.memory.size + 1;
  const columns: ValueColumn[] = [];
  const byValues = new Map<any, number>();

  /****************************** Blocks ******************************/

  /** Unit 0 is never used, since that pointer means unset. */
  let end = 1;
  const free = new Map<number, number[]>();
  /** Blocks the page may still be reading. They are used again after the next flush. */
  let retired: number[] = [];

  /** 1, 2, 3, 4, 6, 8, 12, 16, ... */
  const unitsFor = (length: number) => {
    const units = Math.ceil((length + 4) / 8);
    if (units <= 4) return units;
    const power = 2 ** (31 - Math.clz32(units - 1));
    return units <= power * 1.5 ? power * 1.5 : power * 2;
  };

  /** Copies what was written to the scratch buffer. */
  const createBlock = (length: number): number => {
    const units = unitsFor(length);
    let at = free.get(units)?.pop();
    if (at === undefined) {
      at = end;
      if ((at + units) * 8 > heap.byteLength) grow(heap, (at + units) * 8);
      end += units;
    }
    words[at * 2] = length;
    const start = at * 8 + 4;
    const from = scratchBytes!;
    if (length > 64) bytes.set(from.subarray(0, length), start);
    else for (let i = 0; i < length; i++) bytes[start + i] = from[i];
    return at;
  };

  const holdsScratch = (pointer: number, length: number) => {
    if (pointer <= 0 || words[pointer * 2] !== length) return false;
    const start = pointer * 8 + 4;
    const from = scratchBytes!;
    for (let i = 0; i < length; i++) if (bytes[start + i] !== from[i]) return false;
    return true;
  };

  const publishCell = (cells: Int32Array, at: number, pointer: number) => {
    const old = cells[at + POINTER];
    Atomics.store(cells, at + POINTER, pointer);
    Atomics.add(cells, at + VERSION, 1);
    if (old > 0) retired.push(old);
  };

  const reuseRetired = () => {
    for (const pointer of retired) {
      const units = unitsFor(words[pointer * 2]);
      const blocks = free.get(units);
      if (blocks) blocks.push(pointer);
      else free.set(units, [pointer]);
    }
    retired = [];
  };

  /****************************** Objects ******************************/

  /**
   * Where an object was written: the only cell that has it, its own cell, or every cell for objects with toJSON,
   * which are written in full each time. Cells of objects are negative.
   */
  const owners = new WeakMap<object, number | SharedObject | Set<number>>();
  /** What a cell refers to. It can be edited through a value that lets go of it before the next flush. */
  const references = new Map<number, Set<SharedObject | Set<number>>>();
  let referred: Set<SharedObject | Set<number>> | null = null;
  const sharedObjects: SharedObject[] = [];
  const freeIndexes: number[] = [];
  let collected: number[] = [];
  const registry = new FinalizationRegistry<number>((index) => void collected.push(index));

  /** Objects to write in the next flush, and new ones, which the page needs before the values that hold them. */
  const touched = new Map<SharedObject, object>();
  let fresh: SharedObject[] = [];
  /** Cells to write again because an object in them got its own cell or changed elsewhere. */
  const again = new Set<number>();

  let current = 0;
  let top: object | null = null;
  let echo = true;
  let flushes = 1;

  const share = (value: object, owner: number): SharedObject => {
    const index = freeIndexes.pop() ?? sharedObjects.length;
    if ((index + 1) * 8 > objectsBuffer.byteLength) grow(objectsBuffer, (index + 1) * 8);
    const generation = (sharedObjects[index]?.generation ?? 0) + 1;
    const shared = { index, generation, published: false, flushed: 0, ref: new WeakRef(value) };
    sharedObjects[index] = shared;
    owners.set(value, shared);
    registry.register(value, index);
    fresh.push(shared);
    again.add(owner);
    return shared;
  };

  const reference = { column: 0, eid: 0, id: 0 };
  const table = createObjectTable(createShapeTable(), (value) => {
    if (value === top) return null;
    let owner = owners.get(value);
    if (owner === undefined) {
      owner = isSentAsJSON(value) ? new Set([current]) : current;
      owners.set(value, owner);
      if (owner instanceof Set) (referred ??= new Set()).add(owner);
      return null;
    }
    if (owner === current) return null;
    if (owner instanceof Set) {
      if (echo) {
        for (const cell of owner) if (cell !== current) again.add(cell);
        owner.clear();
      }
      owner.add(current);
      (referred ??= new Set()).add(owner);
      return null;
    }
    if (typeof owner === "number") owner = share(value, owner);
    touched.set(owner, value);
    (referred ??= new Set()).add(owner);
    reference.eid = owner.index;
    reference.id = owner.generation;
    return reference;
  });

  /****************************** Values ******************************/

  type Pending = [cells: Int32Array, at: number, pointer: number];
  /** In the order the page has to get them. */
  const pending: { created: Pending[]; changed: Pending[]; values: Pending[] } = {
    created: [],
    changed: [],
    values: [],
  };
  const publishedShapes: boolean[] = [];

  const publishShapes = () => {
    const { used } = table;
    for (let i = 0; i < used.length; i++) {
      const shape: Shape = used[i];
      if (publishedShapes[shape.number]) continue;
      publishedShapes[shape.number] = true;
      const length = writeShapes(0, { used: [shape] });
      publishCell(shapes, shape.number * 2, createBlock(length));
    }
  };

  const touchReferences = (cell: number) => {
    const before = references.get(cell);
    if (!before) return;
    for (const target of before) {
      if (!(target instanceof Set)) {
        const value = target.ref.deref();
        if (value) touched.set(target, value);
      } else if (echo) for (const other of target) if (other !== cell) again.add(other);
    }
  };

  /** Writes the block of a value that holds objects, which the page gets with `commit`. */
  const encode = (cells: Int32Array, at: number, value: object, owner: number, prefix: number, to: Pending[]) => {
    current = owner;
    referred = null;
    resetObjectTable(table);
    try {
      const length = writeValue(prefix ? writeVarint(0, prefix) : 0, value, table);
      if (referred) references.set(owner, referred);
      else references.delete(owner);
      if (holdsScratch(cells[at + POINTER], length)) return;
      to.push([cells, at, createBlock(length)]);
      publishShapes();
    } finally {
      top = null;
    }
  };

  const encodeObject = (shared: SharedObject, value: object) => {
    top = value;
    touchReferences(-shared.index - 1);
    const { index, generation, published } = shared;
    encode(objects, index * 2, value, -index - 1, generation, published ? pending.changed : pending.created);
    shared.published = true;
  };

  const encodeValue = (column: number, eid: number, skipUnset = false) => {
    const { values, cells, dirty } = columns[column];
    const value = values[eid];
    const at = eid * 2;
    const cell = column * stride + eid;
    touchReferences(cell);
    if (value === null || typeof value !== "object") references.delete(cell);
    if (value === undefined || value === null || typeof value === "function" || typeof value === "symbol") {
      const pointer = value === null ? NULL : UNSET;
      if (cells[at + POINTER] === pointer) return;
      if (skipUnset && pointer === UNSET) markBucket(dirty, eid);
      else publishCell(cells, at, pointer);
    } else if (typeof value === "object") {
      encode(cells, at, value, cell, 0, pending.values);
    } else {
      const length = writeValue(0, value, table);
      if (!holdsScratch(cells[at + POINTER], length)) publishCell(cells, at, createBlock(length));
    }
  };

  const encodeAgain = (cell: number) => {
    if (cell >= 0) return encodeValue(Math.floor(cell / stride), cell % stride);
    const shared = sharedObjects[-cell - 1];
    const value = shared.ref.deref();
    if (value) encodeObject(shared, value);
  };

  const commit = () => {
    const { created, changed, values } = pending;
    for (const list of [created, changed]) for (const [cells, at, pointer] of list) publishCell(cells, at, pointer);
    if (created.length || changed.length) Atomics.add(state, 0, 1);
    for (const [cells, at, pointer] of values) publishCell(cells, at, pointer);
    created.length = changed.length = values.length = 0;
  };

  let failure: { error: unknown } | null = null;
  /** A value that cannot be written, such as one whose toJSON throws, must not hold up the others. */
  const attempt = (write: () => void) => {
    try {
      write();
    } catch (error) {
      failure ??= { error };
    }
  };
  const finish = () => {
    commit();
    busy = false;
    echo = true;
    const failed = failure;
    failure = null;
    if (failed) throw failed.error;
  };

  let busy = false;
  let scheduled = false;

  const flush = (skipUnset = false) => {
    if (busy) return;
    scheduled = false;
    busy = true;
    getScratch(HEAP_START);
    reuseRetired();
    flushes++;
    const gone = collected;
    collected = [];
    for (let c = 0; c < columns.length; c++) {
      if (!columns[c].dirty.count) continue;
      const ids = drainBucket(columns[c].dirty);
      for (let i = 0; i < ids.length; i++) attempt(() => encodeValue(c, ids[i], skipUnset));
    }
    while (touched.size || again.size) {
      echo = true;
      for (const [shared, value] of touched) {
        touched.delete(shared);
        if (shared.flushed === flushes) continue;
        shared.flushed = flushes;
        attempt(() => encodeObject(shared, value));
      }
      echo = false;
      for (const cell of again) {
        again.delete(cell);
        attempt(() => encodeAgain(cell));
      }
    }
    fresh = [];
    // Nothing refers to these any more, now that every changed value was written.
    for (const index of gone) {
      publishCell(objects, index * 2, UNSET);
      references.delete(-index - 1);
      freeIndexes.push(index);
    }
    finish();
  };

  const mark = (column: ValueColumn, eid: number) => {
    // toJSON can read other values while they are written.
    if (busy || !(eid >= 0 && eid < stride)) return;
    markBucket(column.dirty, eid);
    if (scheduled) return;
    // For changes outside of a step.
    scheduled = true;
    queueMicrotask(flush);
  };

  return {
    addColumn(values, holds) {
      const dirty = { marks: new Uint32Array(stride), ids: new Uint32Array(64), count: 0, epoch: 1 };
      const column = { values, cells: cellsFor(link), dirty, holds };
      byValues.set(values, columns.length);
      columns.push(column);
      return (eid) => mark(column, eid);
    },
    group(stores) {
      const own = stores.filter((values) => byValues.has(values)).map((values) => byValues.get(values)!);
      if (!own.length) return null;
      return {
        mark: (eid) => own.forEach((column) => mark(columns[column], eid)),
        publish(eid) {
          if (busy) return;
          busy = true;
          getScratch(HEAP_START);
          for (const column of own) attempt(() => encodeValue(column, eid));
          // Written once more by the next flush, together with whatever changes until then.
          for (let i = 0; i < fresh.length; i++) {
            const value = fresh[i].ref.deref();
            if (value) attempt(() => encodeObject(fresh[i], value));
          }
          fresh = [];
          finish();
        },
      };
    },
    flush: () => flush(),
    loaded(all) {
      if (all) {
        for (const column of columns) {
          const { values, cells } = column;
          for (let eid = 0; eid < stride; eid++) {
            if (values[eid] !== undefined || cells[eid * 2 + POINTER] !== UNSET) markBucket(column.dirty, eid);
          }
        }
      }
      // The page may still be drawing entities of the world before, whose values must not go missing.
      flush(true);
    },
    publishUnset() {
      for (const { values, cells, dirty, holds } of columns) {
        if (!dirty.count) continue;
        for (const eid of drainBucket(dirty)) {
          if (values[eid] === undefined && holds(eid)) publishCell(cells, eid * 2, UNSET);
          else markBucket(dirty, eid);
        }
      }
    },
  };
};

/****************************************************
 *
 * Page
 *
 ****************************************************/

/** Reads a value by entity, on a column of the page. */
export const $read = Symbol("read");

export type ValueReader = {
  /** The column as the page sees it. */
  addColumn(values: any): any;
};

/** The bytes refer to something that was replaced in the meantime. */
const OUTDATED = new Error("minECS - outdated shared value");
const TRIES = 8;

export const createValueReader = (link: WorldLink): ValueReader => {
  const { state, shapes, bytes, words, objects } = openMemory(link);

  /** Copies a block, `limit` bytes at most. Returns its version, or -1 when the worker was changing it. */
  const copy = (reader: Reader, cells: Int32Array, at: number, limit = Infinity): number => {
    const version = Atomics.load(cells, at + VERSION);
    const pointer = Atomics.load(cells, at + POINTER);
    reader.where = 0;
    reader.objects = [];
    pointerRead = pointer;
    if (pointer > 0) {
      const start = pointer * 8 + 4;
      const length = Math.min(words[pointer * 2], limit);
      if (!(length >= 0 && start + length <= bytes.length)) return -1;
      if (reader.bytes.length < length) {
        reader.bytes = new Uint8Array(length * 2);
        reader.view = new DataView(reader.bytes.buffer);
      }
      const to = reader.bytes;
      if (length > 64) to.set(bytes.subarray(start, start + length));
      else for (let i = 0; i < length; i++) to[i] = bytes[start + i];
    }
    // Not a load, which could happen before the bytes were read.
    return Atomics.add(cells, at + VERSION, 0) === version ? version : -1;
  };
  let pointerRead = 0;

  const createReader = () => new Reader(new DataView(new ArrayBuffer(256)), new Uint8Array(0), 0);
  const main = createReader();
  const side = createReader();

  class Shapes extends Map<number, KeyCodec> {
    get(number: number) {
      if (!super.has(number)) {
        if (copy(side, shapes, number * 2) < 0 || pointerRead <= 0) throw OUTDATED;
        readShapes(side);
      }
      return super.get(number);
    }
  }
  main.shapes = side.shapes = new Shapes();

  type Known = { generation: number; object: object; version: number };
  const known = new Map<number, Known>();
  /** Objects that are still empty, since they can refer to each other. */
  let empty: number[] = [];
  let seen = 0;

  main.held = (_, index, generation) => {
    let entry = known.get(index);
    if (entry === undefined || entry.generation !== generation) {
      if (copy(side, objects, index * 2, 32) < 0 || pointerRead <= 0 || side.varint() !== generation) throw OUTDATED;
      entry = { generation, object: emptyLike(side), version: 0 };
      known.set(index, entry);
      empty.push(index);
    }
    return entry.object;
  };

  const readObject = (index: number): void => {
    const entry = known.get(index);
    if (!entry) return;
    for (let i = 0; i < TRIES; i++) {
      const version = copy(main, objects, index * 2);
      if (version < 0) continue;
      if (pointerRead <= 0 || main.varint() !== entry.generation) return void known.delete(index);
      // References to the object inside of itself are to the one the page has.
      const made: object[] = [];
      made.push = (first: object) => {
        made.push = Array.prototype.push;
        void first;
        return made.push(entry.object);
      };
      main.objects = made;
      try {
        fillObject(entry.object, readValue(main));
        entry.version = version;
        return;
      } catch (error) {
        if (error !== OUTDATED) throw error;
      }
    }
    // Tried again by the next read.
    entry.version = 0;
    seen = -1;
  };

  const readEmpty = () => {
    while (empty.length) {
      const indexes = empty;
      empty = [];
      indexes.forEach(readObject);
    }
  };

  const refreshObjects = () => {
    const now = Atomics.load(state, 0);
    if (now === seen) return;
    seen = now;
    for (const [index, { version }] of known) {
      if (Atomics.load(objects, index * 2 + VERSION) !== version) readObject(index);
    }
    readEmpty();
  };

  const load = (cells: Int32Array, eid: number, values: any[], versions: Int32Array) => {
    for (let i = 0; i < TRIES; i++) {
      const version = copy(main, cells, eid * 2);
      if (version < 0) continue;
      try {
        values[eid] = pointerRead > 0 ? readValue(main) : pointerRead === NULL ? null : undefined;
        versions[eid] = version;
        break;
      } catch (error) {
        if (error !== OUTDATED) throw error;
      }
    }
    readEmpty();
  };

  return {
    addColumn(values) {
      const cells = cellsFor(link);
      const versions = new Int32Array(cells.length / 2);
      const read = (eid: number) => {
        if (!(eid >= 0 && eid < versions.length) || eid % 1) return undefined;
        if (Atomics.load(cells, eid * 2 + VERSION) !== versions[eid]) load(cells, eid, values, versions);
        const value = values[eid];
        if (value !== null && typeof value === "object") refreshObjects();
        return value;
      };
      const index = (property: string | symbol) =>
        typeof property === "string" && /^\d+$/.test(property) ? Number(property) : -1;
      return new Proxy(values, {
        get: (target, property) => {
          if (property === $read) return read;
          const eid = index(property);
          return eid < 0 ? target[property] : read(eid);
        },
        has: (target, property) => {
          const eid = index(property);
          return eid < 0 ? property in target : read(eid) !== undefined;
        },
        set: readOnly,
      });
    },
  };
};
