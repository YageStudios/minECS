// Capture the TS representation before translating the descriptors or value codec.
// Run at the repository root. --record refreshes the data consumed by the Rust tests.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { build } from "esbuild";

const { outputFiles } = await build({
  stdin: {
    contents:
      'export * from "./src/index.ts"; export * from "./src/BinaryIO.ts"; export * from "./src/ValueCodec.ts"; export * from "./src/Storage.ts";',
    resolveDir: process.cwd(),
  },
  platform: "node",
  bundle: true,
  write: false,
  format: "cjs",
});
function reference() {
  const mod = { exports: {} };
  new Function("module", "exports", outputFiles[0].text)(mod, mod.exports);
  return mod.exports;
}
const ts = reference();

class Desc extends ts.Schema {}
const numeric = ["number", "int8", "uint8", "int16", "uint16", "int32", "uint32", "float32", "float64"];
const fields = {
  text: "string",
  entity: "Entity",
  flag: "boolean",
  ...Object.fromEntries(numeric.map((name) => [name, name])),
  refs: ["Entity"],
  int64: "int64",
  uint64: "uint64",
  narrow: ["float32", 3],
  bits: ["boolean", 2],
  strings: ["string", 2],
  numbers: ["int64", 2],
  tag: { 0: "First", 4: "Other", First: 0, Other: 4 },
  map: { set: "number" },
};
for (const [name, kind] of Object.entries(fields)) {
  if (["flag", "number", "entity"].includes(name)) ts.nullable()(Desc.prototype, name);
  ts.type(kind)(Desc.prototype, name);
}
ts.Component()(Desc);

const world = ts.createWorld(16);
const store = world(Desc).store;
const result = {
  types: Object.entries(ts.TYPES).map(([key, kind]) => [ts.TYPES_ENUM[key], kind.name, ts.TYPES_NAMES[key]]),
  unsigned: Object.entries(ts.UNSIGNED_MAX),
  alternates: ts.altNumberTypes,
  simple: Object.entries(ts.simpleToTypeKey).map(([name, key]) => [name, key, ts.simpleToBitecs[name]?.name ?? null]),
  columns: Object.keys(store).map((key) => [key, store[key].constructor.name, store[key][0]?.constructor.name ?? null]),
  entityTypes: Desc.entityTypes,
  enumLookup: ["FIRST", "4", 0, "missing"].map((item) => ts.StringToEnum(item, fields.tag)),
};
const cases = [
  { flag: null, number: null, entity: null },
  { flag: true, number: undefined, entity: undefined },
  { entity: 1.25, int64: -0, uint64: -23.5, refs: [3.5] },
  { narrow: [1 / 3, -0], bits: [true, false], strings: ["a", "b", "c"], numbers: [2, 3, 4] },
  { tag: 4, map: { x: 1 } },
  { map: { a: "1" } },
  { tag: 1 },
  { missing: 1 },
  { number: NaN, float32: Infinity, float64: -Infinity },
  { uint16: 55, narrow: [1, 2, 3, 4] },
];
function show(value) {
  if (ArrayBuffer.isView(value) || Array.isArray(value)) return Array.from(value, show);
  if (value === undefined) return "<undefined>";
  if (Object.is(value, -0)) return "-0";
  if (typeof value === "number") return String(value);
  return value;
}
result.validation = cases.map((data) => {
  const eid = ts.addEntity(world);
  let error = null;
  try {
    ts.addComponent(world, Desc, eid, data);
  } catch (err) {
    error = err.error?.message ?? err.message;
  }
  return {
    error,
    values: Object.keys(data).map((key) => show(world(Desc, eid)[key])),
  };
});

const inputs = [
  0,
  -0,
  1 / 3,
  -2.5,
  127.5,
  255.9,
  -256.9,
  65535,
  -65537,
  2 ** 32 + 1,
  -(2 ** 33) - 3,
  1e100,
  Number.MIN_VALUE,
  Number.MAX_SAFE_INTEGER,
  NaN,
  -Infinity,
  Infinity,
  undefined,
  null,
  true,
  "0xff",
  "0o123",
  "-Infinity",
  "abc",
];
const accessor = world(Desc, 0);
result.conversions = Object.fromEntries(
  numeric.map((key) => [
    key,
    inputs
      .map((input) => {
        accessor[key] = input;
        const bytes = new DataView(new ArrayBuffer(8));
        bytes.setFloat64(0, accessor[key]);
        return Buffer.from(bytes.buffer).toString("hex");
      })
      .join(""),
  ]),
);

// The main registry is already frozen. Use a fresh instance of the same
// bundle so each probe can also run the component's compiled validator.
const defs = reference();
class Child extends defs.Schema {}
defs.type("number")(Child.prototype, "q");
const nullableTypes = {
  number: ["number", 1],
  text: ["string", null],
  mixed: ["string", 7],
  object: ["object", {}],
  target: ["Entity", 1],
  targets: ["EntityArray", []],
  entities: [["Entity"], []],
  array: [["number"], []],
  fixed: [
    ["int8", 2],
    [1, 2],
  ],
  nested: [Child, {}],
  invalidNested: [Child, 7],
  children: [[Child], []],
  map: [{ set: "number" }, {}],
  invalidMap: [{ set: "number" }, "bad"],
  enum: [{ 1: "Q", Q: 1 }, 1],
  invalidEnum: [{ 1: "Q", Q: 1 }, "bad"],
};
result.nullable = {};
for (const [name, [kind, value]] of Object.entries(nullableTypes)) {
  const observed = [];
  for (const aboveType of [false, true]) {
    for (const hasDefault of [false, true]) {
      class Probe extends defs.Schema {}
      if (hasDefault) defs.defaultValue(value)(Probe.prototype, "v");
      if (!aboveType) defs.nullable()(Probe.prototype, "v");
      defs.type(kind)(Probe.prototype, "v");
      if (aboveType) defs.nullable()(Probe.prototype, "v");
      defs.Component(name + observed.length)(Probe);
      observed.push([Probe.schema.properties.v.type, Probe.validate({ v: null }), Probe.validate({})]);
    }
  }
  result.nullable[name] = observed;
}

// Only @type and @defaultValue remove a leading underscore. A second
// declaration can contribute a type to the key left behind by @nullable.
const hidden = [];
for (const order of ["absent", "before", "after"]) {
  for (const required of [false, true]) {
    for (const hasDefault of [false, true]) {
      class Probe extends defs.Schema {}
      if (hasDefault) defs.defaultValue("d")(Probe.prototype, "_z");
      if (required) defs.required()(Probe.prototype, "_z");
      if (order === "before") defs.nullable()(Probe.prototype, "_z");
      defs.type("string")(Probe.prototype, "_z");
      if (order === "after") defs.nullable()(Probe.prototype, "_z");
      defs.Component("Hidden" + hidden.length)(Probe);
      hidden.push(Probe);
    }
  }
}
for (const literalFirst of [true, false]) {
  for (const kind of ["number", ["number"]]) {
    class Probe extends defs.Schema {}
    const literal = () => {
      defs.required()(Probe.prototype, "_z");
      defs.nullable()(Probe.prototype, "_z");
      defs.type("string")(Probe.prototype, "_z");
    };
    if (literalFirst) literal();
    defs.defaultValue(1)(Probe.prototype, "__z");
    defs.type(kind)(Probe.prototype, "__z");
    if (!literalFirst) literal();
    defs.Component("Hidden" + hidden.length)(Probe);
    hidden.push(Probe);
  }
}
const hiddenWorld = defs.createWorld(4);
result.hidden = hidden.map((Probe) => [
  Object.keys(hiddenWorld(Probe).store),
  Object.keys(Probe.schema.properties),
  Probe.schema.properties._z?.type ?? null,
  Probe.schema.required,
  [{}, { z: "v" }, { _z: null }, { z: null }, { z: "v", _z: null }, { _z: 1 }, { _z: [1] }].map((input) =>
    Probe.validate(input),
  ),
]);

// @Component adds a string alternative even when a decorator has already
// created a "type" property. Only typed columns survive in the raw store.
const reserved = reference();
const typeProbes = {
  Text: "string",
  Object: "object",
  Enum: { 1: "First", First: 1 },
  Number: "number",
  DefaultNumber: "number",
  Bool: "boolean",
  Fixed: ["int8", 2],
};
result.reserved = {};
for (const [name, kind] of Object.entries(typeProbes)) {
  class Probe extends reserved.Schema {}
  if (name === "DefaultNumber") reserved.defaultValue(44)(Probe.prototype, "type");
  reserved.type(kind)(Probe.prototype, "type");
  reserved.Component(name)(Probe);
  result.reserved[name] = [
    Probe.schema.properties.type.type,
    [{}, { type: "text" }, { type: 1 }, { type: null }, { type: false }, { type: [1] }, { type: {} }].map((v) =>
      Probe.validate(v),
    ),
  ];
}
const rawTypeWorld = reserved.createWorld(4);
const rawTypeEntity = reserved.addEntity(rawTypeWorld);
for (const name of ["Number", "DefaultNumber", "Bool", "Fixed"]) {
  const Probe = reserved.getComponentByType(name);
  reserved.addComponent(rawTypeWorld, Probe, rawTypeEntity);
  const column = rawTypeWorld(Probe).store.type;
  const before = show(column[rawTypeEntity]);
  if (name === "Fixed") column[rawTypeEntity].set([77, 78]);
  else column[rawTypeEntity] = 77;
  const loaded = [reserved.SerialMode.JSON, reserved.SerialMode.BINARY].map((mode) => {
    const payload = reserved.serializeWorld(mode, rawTypeWorld);
    return show(reserved.deserializeWorld(payload, reserved.createWorld(4))(Probe).store.type[rawTypeEntity]);
  });
  reserved.removeComponent(rawTypeWorld, Probe, rawTypeEntity);
  reserved.addComponent(rawTypeWorld, Probe, rawTypeEntity);
  result.reserved[name].push(before, ...loaded, show(column[rawTypeEntity]));
}

const pair = { second: -0, 1: "first", ["__proto__"]: true };
const graph = [
  pair,
  new Map([[pair, new Set([pair, 1])]]),
  new Date(123),
  new Array(2),
  undefined,
  null,
  false,
  1.25,
  -Infinity,
  NaN,
  18446744073709551615n,
  "ä漢😀",
  "\ud800",
  "hi",
];
graph.push(graph);
const arrays = [
  Int8Array,
  Uint8Array,
  Uint8ClampedArray,
  Int16Array,
  Uint16Array,
  Int32Array,
  Uint32Array,
  Float32Array,
  Float64Array,
].map((type) => new type([-1, 1.5, 256, NaN, -0]));
arrays.push(new BigInt64Array([-2n, 9n]), new BigUint64Array([18446744073709551615n]));
const projection = { toJSON: () => ({ outer: [pair] }) };
const held = {};
ts.getScratch(256);
const table = ts.createObjectTable(ts.createShapeTable(), (value) =>
  value === held ? { column: 257, eid: 70000, id: 3 } : null,
);
let pos = 0;
for (const value of [graph, arrays, pair, projection, projection, held, held, {}, { n: 9 }, { n: -2 }]) {
  pos = ts.writeValue(pos, value, table);
}
result.values = Buffer.from(ts.scratchBytes.subarray(0, pos)).toString("hex");
result.shapes = Buffer.from(ts.scratchBytes.subarray(pos, ts.writeShapes(pos, table))).toString("hex");
result.objectNumbers = table.numbers.slice(0, table.count);
// The internal raw layout groups fixed columns by backing type. Growing
// reslices the copied parent buffer and shifts later columns.
const raw = ts.createStore({ x: ["f32", 2], y: ["f32", 3] }, 3);
raw.x[ts.$parentArray].set([1, 2, 3, 4, 5, 6]);
raw.y[ts.$parentArray].set([7, 8, 9, 10, 11, 12, 13, 14, 15]);
ts.resizeStore(raw, 5);
result.rawResize = [Array.from(raw.x[ts.$parentArray]), Array.from(raw.y[ts.$parentArray])];
const nested = ts.createStore({ nested: { x: "f32" } }, 1);
try {
  ts.resizeStore(nested, 3);
} catch (error) {
  result.rawNestedResize = { error: error.message, size: nested[ts.$storeSize] };
}

const path = new URL("./schema-reference.json", import.meta.url);
if (process.argv.includes("--record")) writeFileSync(path, JSON.stringify(result, null, 2) + "\n");
else assert.deepEqual(result, JSON.parse(readFileSync(path, "utf8")));
