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

export type HeldObject = { column: number; eid: number; id: number };

export type ObjectTable = {
  ids: Map<object, number>;
  next: number;
  /** Looks up an object in the values the receiver already has. */
  held: ((value: object) => HeldObject | null) | null;
};

export const createObjectTable = (held: ObjectTable["held"] = null): ObjectTable => ({
  ids: new Map(),
  next: 0,
  held,
});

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

const writeTag = (where: number, tag: number) => {
  reserve(where, 1);
  scratchBytes![where] = tag;
  return where + 1;
};

const writeFloat64 = (where: number, value: number) => {
  reserve(where, 8);
  scratchView!.setFloat64(where, value);
  return where + 8;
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

/** Writes `value` at `where` and returns the position after it. */
export const writeValue = (where: number, value: any, table: ObjectTable): number => {
  switch (typeof value) {
    case "number":
      return writeFloat64(writeTag(where, NUMBER), value);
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

  const { ids } = table;
  const known = ids.get(value);
  if (known !== undefined) return writeVarint(writeTag(where, REF), table.next - known);
  const held = table.held && table.held(value);
  if (held) {
    ids.set(value, table.next++);
    where = writeVarint(writeTag(where, HELD), held.column);
    return writeVarint(writeVarint(where, held.eid), held.id);
  }

  if (Array.isArray(value)) {
    const length = value.length;
    ids.set(value, table.next++);
    where = writeVarint(writeTag(where, ARRAY), length);
    for (let i = 0; i < length; i++) {
      const item = value[i];
      where = item === undefined && !(i in value) ? writeTag(where, HOLE) : writeValue(where, item, table);
    }
    return where;
  }
  if (value instanceof Map) {
    ids.set(value, table.next++);
    where = writeVarint(writeTag(where, MAP), value.size);
    for (const [k, v] of value) where = writeValue(writeValue(where, k, table), v, table);
    return where;
  }
  if (value instanceof Set) {
    ids.set(value, table.next++);
    where = writeVarint(writeTag(where, SET), value.size);
    for (const item of value) where = writeValue(where, item, table);
    return where;
  }
  if (value instanceof Date) {
    ids.set(value, table.next++);
    return writeFloat64(writeTag(where, DATE), value.getTime());
  }
  if (ArrayBuffer.isView(value)) {
    const id = typedId(value);
    if (id >= 0) {
      ids.set(value, table.next++);
      return writeTyped(where, id, value);
    }
  }
  if (typeof value.toJSON === "function") {
    const result = value.toJSON();
    where = writeValue(where, result, table);
    // The object shares its toJSON result's id.
    const id = ids.get(result);
    if (id !== undefined) ids.set(value, id);
    return where;
  }

  ids.set(value, table.next++);
  const keys = Object.keys(value);
  where = writeVarint(writeTag(where, OBJECT), keys.length);
  for (let i = 0; i < keys.length; i++) where = writeValue(writeText(where, keys[i]), value[keys[i]], table);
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
        const value = readValue(reader);
        // Assigning "__proto__" would set the prototype instead of creating the key.
        if (key === "__proto__") {
          Object.defineProperty(out, key, { value, writable: true, enumerable: true, configurable: true });
        } else out[key] = value;
      }
      return out;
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
