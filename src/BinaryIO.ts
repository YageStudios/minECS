/* eslint-disable @typescript-eslint/no-non-null-assertion */
import type { KeyCodec } from "./ValueCodec";

/****************************************************
 *
 * Typed IO tables (resolved once per column instead of
 * building `set${Type}` method names per element)
 *
 ****************************************************/

export type TypedIO = {
  /** Which case of `readInto` handles this type. */
  id: number;
  bytes: number;
  write: (view: DataView, where: number, value: number) => void;
  read: (view: DataView, where: number) => number;
};

const io = (
  id: number,
  bytes: number,
  write: (view: DataView, where: number, value: number) => void,
  read: (view: DataView, where: number) => number,
): TypedIO => ({ id, bytes, write, read });

const Int8IO = io(
  0,
  1,
  (v, w, x) => v.setInt8(w, x),
  (v, w) => v.getInt8(w),
);
const Uint8IO = io(
  1,
  1,
  (v, w, x) => v.setUint8(w, x),
  (v, w) => v.getUint8(w),
);
const Int16IO = io(
  2,
  2,
  (v, w, x) => v.setInt16(w, x),
  (v, w) => v.getInt16(w),
);
const Uint16IO = io(
  3,
  2,
  (v, w, x) => v.setUint16(w, x),
  (v, w) => v.getUint16(w),
);
const Int32IO = io(
  4,
  4,
  (v, w, x) => v.setInt32(w, x),
  (v, w) => v.getInt32(w),
);
const Uint32IO = io(
  5,
  4,
  (v, w, x) => v.setUint32(w, x),
  (v, w) => v.getUint32(w),
);
const Float32IO = io(
  6,
  4,
  (v, w, x) => v.setFloat32(w, x),
  (v, w) => v.getFloat32(w),
);
const Float64IO = io(
  7,
  8,
  (v, w, x) => v.setFloat64(w, x),
  (v, w) => v.getFloat64(w),
);

/** Same as `values[at] = io.read(view, where)`, with a separate store for every type, which loads much faster. */
export const readInto = (values: any, at: number, view: DataView, where: number, id: number) => {
  switch (id) {
    case 0:
      values[at] = view.getInt8(where);
      return;
    case 1:
      values[at] = view.getUint8(where);
      return;
    case 2:
      values[at] = view.getInt16(where);
      return;
    case 3:
      values[at] = view.getUint16(where);
      return;
    case 4:
      values[at] = view.getInt32(where);
      return;
    case 5:
      values[at] = view.getUint32(where);
      return;
    case 6:
      values[at] = view.getFloat32(where);
      return;
    case 7:
      values[at] = view.getFloat64(where);
      return;
  }
};

/** Same as `values[at]`, with a separate load for every type, which is much faster for columns of mixed types. */
export const elementAt = (values: any, at: number, id: number): number => {
  switch (id) {
    case 0:
      return values[at];
    case 1:
      return values[at];
    case 2:
      return values[at];
    case 3:
      return values[at];
    case 4:
      return values[at];
    case 5:
      return values[at];
    case 6:
      return values[at];
    default:
      return values[at];
  }
};

/** Same as `io.write(view, where, value)`. */
export const writeElement = (view: DataView, where: number, value: number, id: number) => {
  switch (id) {
    case 0:
      view.setInt8(where, value);
      return;
    case 1:
      view.setUint8(where, value);
      return;
    case 2:
      view.setInt16(where, value);
      return;
    case 3:
      view.setUint16(where, value);
      return;
    case 4:
      view.setInt32(where, value);
      return;
    case 5:
      view.setUint32(where, value);
      return;
    case 6:
      view.setFloat32(where, value);
      return;
    case 7:
      view.setFloat64(where, value);
      return;
  }
};

type TypedArrayConstructor = new (...args: any[]) => ArrayBufferView;

export const TYPED_IO = new Map<TypedArrayConstructor, TypedIO>([
  [Int8Array, Int8IO],
  [Uint8Array, Uint8IO],
  [Uint8ClampedArray, Uint8IO],
  [Int16Array, Int16IO],
  [Uint16Array, Uint16IO],
  [Int32Array, Int32IO],
  [Uint32Array, Uint32IO],
  [Float32Array, Float32IO],
  [Float64Array, Float64IO],
]);

export const INDEX_IO: Record<string, TypedIO> = {
  Uint8: Uint8IO,
  Uint16: Uint16IO,
  Uint32: Uint32IO,
};

export const typedIOFor = (arr: ArrayBufferView): TypedIO => {
  const result = TYPED_IO.get(arr.constructor as TypedArrayConstructor);
  if (!result) throw new Error(`minECS - Unsupported typed array ${arr.constructor.name}`);
  return result;
};

/****************************************************
 *
 * Byte-level string IO (one byte per UTF-16 code unit,
 * identical to the historical charCodeAt/setUint8 loop)
 *
 ****************************************************/

const LATIN1_CHUNK = 8192;
const SHORT_TEXT = 64;

export const writeLatin1 = (bytes: Uint8Array, where: number, str: string) => {
  const length = str.length;
  if (where + length > bytes.length) {
    throw new RangeError("minECS - serialization buffer too small");
  }
  for (let i = 0; i < length; i++) {
    bytes[where + i] = str.charCodeAt(i);
  }
  return where + length;
};

export const readLatin1 = (bytes: Uint8Array, where: number, length: number): string => {
  if (length <= SHORT_TEXT && where + length <= bytes.length) {
    // A plain array is about twice as fast as a subarray here.
    const units: number[] = new Array(length);
    for (let i = 0; i < length; i++) units[i] = bytes[where + i];
    return String.fromCharCode.apply(null, units);
  }
  if (length <= LATIN1_CHUNK) {
    return String.fromCharCode.apply(null, bytes.subarray(where, where + length) as unknown as number[]);
  }
  let out = "";
  for (let i = 0; i < length; i += LATIN1_CHUNK) {
    const end = Math.min(length, i + LATIN1_CHUNK);
    out += String.fromCharCode.apply(null, bytes.subarray(where + i, where + end) as unknown as number[]);
  }
  return out;
};

/****************************************************
 *
 * Scratch buffer
 *
 ****************************************************/

// Reusable scratch buffer: allocated once (and grown on demand) instead of a fresh
// `maxBytes` allocation per call. The returned buffer is always a trimmed copy.
const SCRATCH_START = 1 << 18;
export let scratchBuffer: ArrayBuffer | null = null;
export let scratchView: DataView | null = null;
export let scratchBytes: Uint8Array | null = null;

const setScratch = (buffer: ArrayBuffer) => {
  scratchBuffer = buffer;
  scratchView = new DataView(buffer);
  scratchBytes = new Uint8Array(buffer);
};

/** Makes sure the scratch buffer holds at least `bytes` bytes (its first use, or a larger `maxBytes`). */
export const getScratch = (bytes: number) => {
  // Every writer reserves its room, so the buffer starts small and grows to what worlds need; a
  // `maxBytes`-sized buffer up front held 20 MB in every realm that ever serialized.
  if (!scratchBuffer) setScratch(new ArrayBuffer(Math.min(bytes, SCRATCH_START)));
};

/**
 * Makes room for `n` more bytes at `where`, growing the scratch buffer (at least doubling it) and
 * keeping the `where` bytes already written. `maxBytes` is only the starting size, so large worlds
 * never fail for lack of space. Writers re-read scratchView/scratchBytes after calling this.
 */
export const reserve = (where: number, n: number) => {
  const need = where + n;
  const buffer = scratchBuffer!;
  if (need <= buffer.byteLength) return;
  let size = Math.max(buffer.byteLength * 2, 1024);
  while (size < need) size *= 2;
  const next = new ArrayBuffer(size);
  new Uint8Array(next).set(new Uint8Array(buffer, 0, where));
  setScratch(next);
};

/****************************************************
 *
 * Varints and text
 *
 ****************************************************/

/** Unsigned LEB128. */
export const writeVarint = (where: number, value: number): number => {
  reserve(where, 8);
  const bytes = scratchBytes!;
  while (value > 127) {
    bytes[where++] = (value % 128) | 128;
    value = Math.floor(value / 128);
  }
  bytes[where++] = value;
  return where;
};

/** Varint of `length * 2 + wide`, then one byte per UTF-16 code unit, or two when a unit does not fit in one. */
export const writeText = (where: number, str: string): number => {
  const length = str.length;
  if (length < 64) {
    // Checked while writing.
    if (where + length >= scratchBytes!.length) reserve(where, length + 1);
    const bytes = scratchBytes!;
    let i = 0;
    for (; i < length; i++) {
      const unit = str.charCodeAt(i);
      if (unit > 0xff) break;
      bytes[where + 1 + i] = unit;
    }
    if (i === length) {
      bytes[where] = length * 2;
      return where + 1 + length;
    }
  }
  let wide = 0;
  for (let i = 0; i < length; i++) {
    if (str.charCodeAt(i) > 0xff) {
      wide = 1;
      break;
    }
  }
  where = writeVarint(where, length * 2 + wide);
  reserve(where, length * (1 + wide));
  if (!wide) return writeLatin1(scratchBytes!, where, str);
  const bytes = scratchBytes!;
  for (let i = 0; i < length; i++) {
    const unit = str.charCodeAt(i);
    bytes[where++] = unit >> 8;
    bytes[where++] = unit & 0xff;
  }
  return where;
};

export class Reader {
  /** Objects read so far, for references to them. */
  objects: object[] = [];
  /** The key lists that objects refer to, by number. */
  shapes: Map<number, KeyCodec> = new Map();
  /** Looks up an object the receiving world already holds. */
  held: ((column: number, eid: number, id: number) => object | undefined) | null = null;

  constructor(
    public view: DataView,
    public bytes: Uint8Array,
    public where: number,
  ) {}

  u8() {
    return this.view.getUint8(this.where++);
  }

  u16() {
    const value = this.view.getUint16(this.where);
    this.where += 2;
    return value;
  }

  u32() {
    const value = this.view.getUint32(this.where);
    this.where += 4;
    return value;
  }

  varint() {
    let value = 0;
    let scale = 1;
    for (;;) {
      const byte = this.u8();
      value += (byte & 127) * scale;
      if (byte < 128) return value;
      scale *= 128;
    }
  }

  text(): string {
    const header = this.varint();
    const length = Math.floor(header / 2);
    const start = this.where;
    if (header % 2 === 0) {
      this.where = start + length;
      if (this.where > this.bytes.length) throw new RangeError("minECS - payload is truncated");
      return readLatin1(this.bytes, start, length);
    }
    this.where = start + length * 2;
    if (this.where > this.bytes.length) throw new RangeError("minECS - payload is truncated");
    const units = new Uint16Array(Math.min(length, LATIN1_CHUNK));
    let out = "";
    for (let i = 0; i < length; i += units.length) {
      const count = Math.min(units.length, length - i);
      for (let j = 0; j < count; j++) {
        const at = start + (i + j) * 2;
        units[j] = (this.bytes[at] << 8) | this.bytes[at + 1];
      }
      out += String.fromCharCode.apply(null, units.subarray(0, count) as unknown as number[]);
    }
    return out;
  }
}
