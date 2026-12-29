/* eslint-disable @typescript-eslint/no-non-null-assertion */
/**
 * Binary encoding of string / object / array column values.
 *
 * Unlike JSON it keeps -0, NaN, infinities, undefined, holes, key order, Maps, Sets, typed arrays, dates
 * and bigints. toJSON is honoured, and class instances arrive as plain objects.
 *
 * Objects are numbered in write order, and repeated ones are written as references.
 */
import type { Reader, TypedIO } from "./BinaryIO";
import { reserve, scratchBytes, scratchView, TYPED_IO, writeText, writeVarint } from "./BinaryIO";

const UNDEFINED = 0;
const NULL = 1;
const FALSE = 2;
const TRUE = 3;
const NUMBER = 4;
const TEXT = 5;
const ARRAY = 6;
const OBJECT = 7;
const MAP = 8;
const SET = 9;
const TYPED = 10;
const DATE = 11;
const BIGINT = 12;
const HOLE = 13;
/** Reference to an earlier object, as a distance back. */
const REF = 14;
/** Reference into a value the receiver already has: column, entity, object number. */
const HELD = 15;
/** An object whose keys are in the shape block of the payload: the shape's number, then the values. */
const SHAPED = 16;

/** Objects with more keys, and new key lists past the last one, are sent with their keys. */
const MAX_SHAPE_KEYS = 32;
export const MAX_SHAPES = 256;
/** Objects read or written one key at a time before a function is compiled for their keys. */
const COMPILE_AFTER = 64;
/** Up to this many objects, looking through all of them is faster than hashing. */
const FEW_OBJECTS = 8;

export type HeldObject = { column: number; eid: number; id: number };

/** What reads and writes objects with the same keys, compiled once there were enough of them. */
export type KeyCodec = {
  keys: string[];
  built: number;
  read: ((reader: Reader) => any) | null;
  written: number;
  write: ((where: number, value: any, table: ObjectTable) => number) | null;
};

/** By key list, so later payloads do not compile again. */
const keyCodecs = new Map<string, KeyCodec>();

const keyCodecFor = (keys: string[]): KeyCodec => {
  const name = JSON.stringify(keys);
  let codec = keyCodecs.get(name);
  if (codec === undefined) {
    if (keyCodecs.size >= MAX_SHAPES * 4) keyCodecs.clear();
    keyCodecs.set(name, (codec = { keys, built: 0, read: null, written: 0, write: null }));
  }
  return codec;
};

/** The keys of an object. `epoch` is the last use of a table that wrote one, `next` and `other` came after it. */
export type Shape = {
  keys: string[];
  number: number;
  epoch: number;
  next: Shape | null;
  other: Shape | null;
  codec: KeyCodec;
};

/** Shapes numbered in the order they came up. Numbers stay the same for as long as the table is used. */
export type ShapeTable = { root: KeyNode; size: number; last: Shape | null; epoch: number };

/** Shapes are looked up key by key, which ends at the first unknown key. */
type KeyNode = { after: Map<string, KeyNode> | null; shape: Shape | null };

export const createShapeTable = (): ShapeTable => ({
  root: { after: null, shape: null },
  size: 0,
  last: null,
  epoch: 0,
});

export type ObjectTable = {
  /** The objects written so far and their numbers, in order. Entries from `count` on are left over. */
  objects: object[];
  numbers: number[];
  count: number;
  next: number;
  /** Set past FEW_OBJECTS. */
  seen: Set<object> | null;
  /** Set once an object came up again. */
  ids: Map<object, number> | null;
  shapes: ShapeTable;
  /** The shapes written so far. */
  used: Shape[];
  epoch: number;
  /** Looks up an object in the values the receiver already has. */
  held: ((value: object) => HeldObject | null) | null;
};

export const createObjectTable = (shapes: ShapeTable, held: ObjectTable["held"] = null): ObjectTable => ({
  objects: [],
  numbers: [],
  count: 0,
  next: 0,
  seen: null,
  ids: null,
  shapes,
  used: [],
  epoch: ++shapes.epoch,
  held,
});

/** Empties the table. */
export const resetObjectTable = (table: ObjectTable) => {
  table.count = table.next = 0;
  table.seen = null;
  table.ids = null;
  if (table.used.length) table.used = [];
  table.epoch = ++table.shapes.epoch;
};

/** Notes that the payload needs the keys of a shape. */
export const addShape = (table: ObjectTable, shape: Shape) => {
  if (shape.epoch === table.epoch) return;
  shape.epoch = table.epoch;
  table.used.push(shape);
};

/** The number of an object, or -1 when it was not added yet. */
const numberOf = (table: ObjectTable, value: object): number => {
  const { objects, numbers, seen } = table;
  if (table.ids === null) {
    if (seen === null) {
      for (let i = table.count - 1; i >= 0; i--) if (objects[i] === value) return numbers[i];
      return -1;
    }
    // One lookup instead of two while nothing repeats.
    const { size } = seen;
    seen.add(value);
    if (seen.size !== size) return -1;
    const ids = (table.ids = new Map());
    for (let i = 0; i < table.count; i++) ids.set(objects[i], numbers[i]);
  }
  return table.ids.get(value) ?? -1;
};

const addObject = (table: ObjectTable, value: object, number: number) => {
  const { objects } = table;
  const count = ++table.count;
  objects[count - 1] = value;
  table.numbers[count - 1] = number;
  if (table.ids !== null) table.ids.set(value, number);
  else if (table.seen === null && count > FEW_OBJECTS) {
    const seen = (table.seen = new Set());
    for (let i = 0; i < count; i++) seen.add(objects[i]);
  }
};

const hasKeys = (shape: Shape, keys: string[]) => {
  const known = shape.keys;
  if (known.length !== keys.length) return false;
  for (let i = 0; i < keys.length; i++) if (known[i] !== keys[i]) return false;
  return true;
};

const addKeys = (node: KeyNode, shape: Shape) => {
  for (const key of shape.keys) {
    const after: Map<string, KeyNode> = (node.after ??= new Map());
    let next = after.get(key);
    if (next === undefined) after.set(key, (next = { after: null, shape: null }));
    node = next;
  }
  node.shape = shape;
};

/** The shape for these keys, or null when there is no room for another one. */
const shapeOf = (table: ShapeTable, keys: string[]): Shape | null => {
  const { last } = table;
  // Objects mostly come in the same order again.
  if (last !== null) {
    if (last.next !== null && hasKeys(last.next, keys)) return (table.last = last.next);
    if (last.other !== null && hasKeys(last.other, keys)) return (table.last = last.other);
  }
  let node: KeyNode | undefined = table.root;
  for (let i = 0; i < keys.length && node !== undefined; i++) node = node.after?.get(keys[i]);
  let shape = node ? node.shape : null;
  if (shape === null) {
    if (table.size >= MAX_SHAPES) return null;
    shape = { keys, number: table.size++, epoch: 0, next: null, other: null, codec: keyCodecFor(keys) };
    addKeys(table.root, shape);
  }
  if (last !== null) {
    last.other = last.next;
    last.next = shape;
  }
  return (table.last = shape);
};

/** Writes the keys of the shapes in use. */
export const writeShapes = (where: number, { used }: Pick<ObjectTable, "used">): number => {
  where = writeVarint(where, used.length);
  for (let i = 0; i < used.length; i++) {
    const { keys, number } = used[i];
    where = writeVarint(writeVarint(where, number), keys.length);
    for (let k = 0; k < keys.length; k++) where = writeText(where, keys[k]);
  }
  return where;
};

type BigArray = BigInt64Array | BigUint64Array;

// The index is the wire id: only append.
const TYPED_CONSTRUCTORS: any[] = [
  Int8Array,
  Uint8Array,
  Uint8ClampedArray,
  Int16Array,
  Uint16Array,
  Int32Array,
  Uint32Array,
  Float32Array,
  Float64Array,
  ...(typeof BigInt64Array === "undefined" ? [] : [BigInt64Array, BigUint64Array]),
];

const typedId = (value: ArrayBufferView) => {
  // instanceof, so subclasses (e.g. Buffer) are sent as their base type.
  for (let i = 0; i < TYPED_CONSTRUCTORS.length; i++) if (value instanceof TYPED_CONSTRUCTORS[i]) return i;
  return -1;
};

const isObject = (value: any): value is object => value !== null && typeof value === "object";

const writeTag = (where: number, tag: number) => {
  reserve(where, 1);
  scratchBytes![where] = tag;
  return where + 1;
};

const writeFloat64 = (where: number, tag: number, value: number) => {
  if (where + 9 > scratchView!.byteLength) reserve(where, 9);
  const view = scratchView!;
  view.setUint8(where, tag);
  view.setFloat64(where + 1, value);
  return where + 9;
};

const writeTyped = (where: number, id: number, value: any) => {
  where = writeTag(writeTag(where, TYPED), id);
  const length: number = value.length;
  where = writeVarint(where, length);
  reserve(where, length * value.BYTES_PER_ELEMENT);
  const view = scratchView!;
  const io = TYPED_IO.get(TYPED_CONSTRUCTORS[id]);
  if (io) {
    for (let i = 0; i < length; i++, where += io.bytes) io.write(view, where, value[i]);
  } else {
    for (let i = 0; i < length; i++, where += 8) view.setBigInt64(where, (value as BigArray)[i]);
  }
  return where;
};

const compileWrite = (keys: string[]): KeyCodec["write"] => {
  const body = keys.map((key) => `where = write(where, value[${JSON.stringify(key)}], table);`).join("\n");
  try {
    return new Function("write", `"use strict"; return (where, value, table) => { ${body} return where; };`)(
      writeValue,
    );
  } catch {
    // Code generation is not allowed here.
    return null;
  }
};

/** Writes `value` at `where` and returns the position after it. */
export const writeValue = (where: number, value: any, table: ObjectTable): number => {
  switch (typeof value) {
    case "number":
      return writeFloat64(where, NUMBER, value);
    case "string":
      return writeText(writeTag(where, TEXT), value);
    case "boolean":
      return writeTag(where, value ? TRUE : FALSE);
    case "bigint":
      return writeText(writeTag(where, BIGINT), String(value));
    case "object":
      break;
    default:
      return writeTag(where, UNDEFINED);
  }
  if (value === null) return writeTag(where, NULL);

  const known = numberOf(table, value);
  if (known !== -1) return writeVarint(writeTag(where, REF), table.next - known);
  const held = table.held && table.held(value);
  if (held) {
    addObject(table, value, table.next++);
    where = writeVarint(writeTag(where, HELD), held.column);
    return writeVarint(writeVarint(where, held.eid), held.id);
  }

  if (Array.isArray(value)) {
    const length = value.length;
    addObject(table, value, table.next++);
    where = writeVarint(writeTag(where, ARRAY), length);
    for (let i = 0; i < length; i++) {
      const item = value[i];
      where = item === undefined && !(i in value) ? writeTag(where, HOLE) : writeValue(where, item, table);
    }
    return where;
  }
  if (value instanceof Map) {
    addObject(table, value, table.next++);
    where = writeVarint(writeTag(where, MAP), value.size);
    for (const [k, v] of value) where = writeValue(writeValue(where, k, table), v, table);
    return where;
  }
  if (value instanceof Set) {
    addObject(table, value, table.next++);
    where = writeVarint(writeTag(where, SET), value.size);
    for (const item of value) where = writeValue(where, item, table);
    return where;
  }
  if (value instanceof Date) {
    addObject(table, value, table.next++);
    return writeFloat64(where, DATE, value.getTime());
  }
  if (ArrayBuffer.isView(value)) {
    const id = typedId(value);
    if (id >= 0) {
      addObject(table, value, table.next++);
      return writeTyped(where, id, value);
    }
  }
  if (typeof value.toJSON === "function") {
    const result = value.toJSON();
    where = writeValue(where, result, table);
    // The object shares its toJSON result's id.
    const id = isObject(result) ? numberOf(table, result) : -1;
    if (id !== -1) addObject(table, value, id);
    return where;
  }

  addObject(table, value, table.next++);
  const keys = Object.keys(value);
  const count = keys.length;
  const shape = count > 0 && count <= MAX_SHAPE_KEYS ? shapeOf(table.shapes, keys) : null;
  if (shape !== null) {
    addShape(table, shape);
    where = writeVarint(writeTag(where, SHAPED), shape.number);
    const { codec } = shape;
    if (codec.write !== null) return codec.write(where, value, table);
    if (++codec.written === COMPILE_AFTER) codec.write = compileWrite(keys);
    for (let i = 0; i < count; i++) where = writeValue(where, value[keys[i]], table);
    return where;
  }
  where = writeVarint(writeTag(where, OBJECT), count);
  for (let i = 0; i < count; i++) where = writeValue(writeText(where, keys[i]), value[keys[i]], table);
  return where;
};

const readTyped = (reader: Reader) => {
  const Constructor = TYPED_CONSTRUCTORS[reader.u8()];
  const length = reader.varint();
  const io: TypedIO | undefined = TYPED_IO.get(Constructor);
  const bytes = io ? io.bytes : 8;
  const { view } = reader;
  let where = reader.where;
  if (where + length * bytes > view.byteLength) throw new RangeError("minECS - payload is truncated");
  const out = new Constructor(length);
  for (let i = 0; i < length; i++, where += bytes) {
    out[i] = io
      ? io.read(view, where)
      : Constructor === BigInt64Array
        ? view.getBigInt64(where)
        : view.getBigUint64(where);
  }
  reader.where = where;
  return out;
};

const keep = <T extends object>(reader: Reader, value: T): T => {
  reader.objects.push(value);
  return value;
};

const readFloat64 = (reader: Reader) => {
  const value = reader.view.getFloat64(reader.where);
  reader.where += 8;
  return value;
};

const setKey = (out: any, key: string, value: any) => {
  // Assigning "__proto__" would set the prototype instead of creating the key.
  if (key === "__proto__") {
    Object.defineProperty(out, key, { value, writable: true, enumerable: true, configurable: true });
  } else out[key] = value;
};

/** Reads what `writeShapes` wrote. */
export const readShapes = (reader: Reader) => {
  const count = reader.varint();
  for (let i = 0; i < count; i++) {
    const number = reader.varint();
    const length = reader.varint();
    const keys: string[] = [];
    for (let k = 0; k < length; k++) keys.push(reader.text());
    reader.shapes.set(number, keyCodecFor(keys));
  }
};

/** An object literal is faster to build and smaller than adding keys one by one. */
const compileRead = (keys: string[]): KeyCodec["read"] => {
  if (keys.includes("__proto__")) return null;
  const names = keys.map((key) => JSON.stringify(key));
  const body = `const out = { ${names.map((name) => `${name}: undefined`).join(", ")} };
    reader.objects.push(out);
    ${names.map((name) => `out[${name}] = read(reader);`).join("\n")}
    return out;`;
  try {
    return new Function("read", `"use strict"; return (reader) => { ${body} };`)(readValue);
  } catch {
    // Code generation is not allowed here.
    return null;
  }
};

const readShaped = (reader: Reader, shape: KeyCodec) => {
  if (shape.read !== null) return shape.read(reader);
  const { keys } = shape;
  if (++shape.built === COMPILE_AFTER) shape.read = compileRead(keys);
  const out: any = keep(reader, {});
  for (let i = 0; i < keys.length; i++) setKey(out, keys[i], readValue(reader));
  return out;
};

/** Whether `writeValue` writes what toJSON returns. */
export const isSentAsJSON = (value: any): boolean =>
  typeof value.toJSON === "function" &&
  !(Array.isArray(value) || value instanceof Map || value instanceof Set || value instanceof Date) &&
  !(ArrayBuffer.isView(value) && typedId(value) >= 0);

/** An empty object of the kind that comes next, which `fillObject` can turn into it. */
export const emptyLike = (reader: Reader): object => {
  switch (reader.u8()) {
    case ARRAY:
      return [];
    case MAP:
      return new Map();
    case SET:
      return new Set();
    case DATE:
      return new Date(0);
    case TYPED:
      return new TYPED_CONSTRUCTORS[reader.u8()](reader.varint());
    default:
      return {};
  }
};

/** Gives `target` the content of an object of the same kind. */
export const fillObject = (target: any, value: any) => {
  if (Array.isArray(target)) {
    target.length = 0;
    target.length = value.length;
    for (let i = 0; i < value.length; i++) if (i in value) target[i] = value[i];
  } else if (target instanceof Map) {
    target.clear();
    for (const [key, item] of value) target.set(key, item);
  } else if (target instanceof Set) {
    target.clear();
    for (const item of value) target.add(item);
  } else if (target instanceof Date) target.setTime(value.getTime());
  else if (ArrayBuffer.isView(target)) (target as Uint8Array).set(value);
  else {
    for (const key of Object.keys(target)) delete target[key];
    for (const key of Object.keys(value)) setKey(target, key, value[key]);
  }
};

/** The objects in a value, in the order `writeValue` numbers them. */
export const objectsIn = (value: any): object[] => {
  const seen = new Set<object>();
  const walk = (v: any) => {
    if (v === null || typeof v !== "object" || seen.has(v)) return;
    seen.add(v);
    if (v instanceof Date || ArrayBuffer.isView(v)) return;
    if (Array.isArray(v) || v instanceof Set) for (const part of v) walk(part);
    else if (v instanceof Map) {
      for (const [key, part] of v) {
        walk(key);
        walk(part);
      }
    } else for (const key of Object.keys(v)) walk(v[key]);
  };
  walk(value);
  return Array.from(seen);
};

export const readValue = (reader: Reader): any => {
  const tag = reader.u8();
  switch (tag) {
    case UNDEFINED:
      return undefined;
    case NULL:
      return null;
    case FALSE:
      return false;
    case TRUE:
      return true;
    case NUMBER:
      return readFloat64(reader);
    case TEXT:
      return reader.text();
    case BIGINT:
      return BigInt(reader.text());
    case DATE:
      return keep(reader, new Date(readFloat64(reader)));
    case TYPED:
      return keep(reader, readTyped(reader));
    case REF: {
      const { objects } = reader;
      const back = reader.varint();
      if (back < 1 || back > objects.length) throw new Error("minECS - broken object reference in payload");
      return objects[objects.length - back];
    }
    case HELD: {
      const column = reader.varint();
      const eid = reader.varint();
      const found = reader.held?.(column, eid, reader.varint());
      if (!found) throw new Error("minECS - delta refers to an object this world does not have; was one skipped?");
      return keep(reader, found);
    }
    case ARRAY: {
      const length = reader.varint();
      const out: any[] = keep(reader, []);
      for (let i = 0; i < length; i++) {
        if (reader.bytes[reader.where] === HOLE) reader.where++;
        else out[i] = readValue(reader);
      }
      // Holes at the end. Setting the length is slow, even to the same value.
      if (out.length !== length) out.length = length;
      return out;
    }
    case OBJECT: {
      const count = reader.varint();
      const out: any = keep(reader, {});
      for (let i = 0; i < count; i++) {
        const key = reader.text();
        setKey(out, key, readValue(reader));
      }
      return out;
    }
    case SHAPED: {
      const shape = reader.shapes.get(reader.varint());
      if (shape === undefined) throw new Error("minECS - broken shape reference in payload");
      return readShaped(reader, shape);
    }
    case MAP: {
      const count = reader.varint();
      const out = keep(reader, new Map());
      for (let i = 0; i < count; i++) {
        const key = readValue(reader);
        out.set(key, readValue(reader));
      }
      return out;
    }
    case SET: {
      const count = reader.varint();
      const out = keep(reader, new Set());
      for (let i = 0; i < count; i++) out.add(readValue(reader));
      return out;
    }
    default:
      throw new Error(`minECS - unknown value tag ${tag} in payload`);
  }
};
