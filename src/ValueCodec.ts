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
export const writeValue = (where: number, value: any): number => {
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

  if (Array.isArray(value)) {
    const length = value.length;
    where = writeVarint(writeTag(where, ARRAY), length);
    for (let i = 0; i < length; i++) {
      const item = value[i];
      where = item === undefined && !(i in value) ? writeTag(where, HOLE) : writeValue(where, item);
    }
    return where;
  }
  if (value instanceof Map) {
    where = writeVarint(writeTag(where, MAP), value.size);
    for (const [k, v] of value) where = writeValue(writeValue(where, k), v);
    return where;
  }
  if (value instanceof Set) {
    where = writeVarint(writeTag(where, SET), value.size);
    for (const item of value) where = writeValue(where, item);
    return where;
  }
  if (value instanceof Date) return writeFloat64(writeTag(where, DATE), value.getTime());
  if (ArrayBuffer.isView(value)) {
    const id = typedId(value);
    if (id >= 0) return writeTyped(where, id, value);
  }
  if (typeof value.toJSON === "function") return writeValue(where, value.toJSON());

  const keys = Object.keys(value);
  where = writeVarint(writeTag(where, OBJECT), keys.length);
  for (let i = 0; i < keys.length; i++) where = writeValue(writeText(where, keys[i]), value[keys[i]]);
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

const readFloat64 = (reader: Reader) => {
  const value = reader.view.getFloat64(reader.where);
  reader.where += 8;
  return value;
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
      return new Date(readFloat64(reader));
    case TYPED:
      return readTyped(reader);
    case ARRAY: {
      const length = reader.varint();
      const out: any[] = [];
      for (let i = 0; i < length; i++) {
        if (reader.bytes[reader.where] === HOLE) reader.where++;
        else out[i] = readValue(reader);
      }
      out.length = length;
      return out;
    }
    case OBJECT: {
      const count = reader.varint();
      const out: any = {};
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
      const out = new Map();
      for (let i = 0; i < count; i++) {
        const key = readValue(reader);
        out.set(key, readValue(reader));
      }
      return out;
    }
    case SET: {
      const count = reader.varint();
      const out = new Set();
      for (let i = 0; i < count; i++) out.add(readValue(reader));
      return out;
    }
    default:
      throw new Error(`minECS - unknown value tag ${tag} in payload`);
  }
};
