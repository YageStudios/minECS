// JSON is just the test transport. The ordered object graph and its primitive leaves are observable.
const constructors = {
  Int8Array,
  Uint8Array,
  Uint8ClampedArray,
  Int16Array,
  Uint16Array,
  Int32Array,
  Uint32Array,
  Float32Array,
  Float64Array,
  BigInt64Array,
  BigUint64Array,
};

export function encode(value: any, seen = new Map<object, number>()): any {
  const visit = (item: unknown) => encode(item, seen);
  if (value === undefined) return { $: "undefined" };
  if (typeof value === "number") {
    if (Object.is(value, -0)) return { $: "-0" };
    if (Number.isNaN(value)) return { $: "nan" };
    if (!Number.isFinite(value)) return { $: value > 0 ? "inf" : "-inf" };
  }
  if (typeof value === "string" && /[\ud800-\udfff]/u.test(value)) {
    return { $: "utf16", units: Array.from({ length: value.length }, (_, i) => value.charCodeAt(i)) };
  }
  if (typeof value === "bigint") return { $: "bigint", value: value.toString() };
  if (value === null || typeof value !== "object") return value;
  if (seen.has(value)) return { $: "ref", id: seen.get(value) };
  seen.set(value, seen.size);
  if (Array.isArray(value)) {
    return Array.from({ length: value.length }, (_, i) => (i in value ? visit(value[i]) : { $: "hole" }));
  }
  if (ArrayBuffer.isView(value)) {
    return { $: "typed", name: value.constructor.name, data: Array.from(value as any, visit) };
  }
  if (value instanceof Date) return { $: "date", ms: visit(value.getTime()) };
  if (value instanceof Map) return { $: "map", entries: [...value].map(([k, v]) => [visit(k), visit(v)]) };
  if (value instanceof Set) return { $: "set", values: [...value].map(visit) };
  const entries = Object.entries(value).map(([k, v]) => [k, visit(v)]);
  return Object.prototype.hasOwnProperty.call(value, "$") ? { $: "object", entries } : Object.fromEntries(entries);
}

export function decode(value: any, seen: any[] = []): any {
  if (value === null || typeof value !== "object") return value;
  const visit = (item: unknown) => decode(item, seen);
  const keep = <T>(obj: T) => {
    seen.push(obj);
    return obj;
  };
  if (Array.isArray(value)) {
    const array = keep(new Array(value.length));
    value.forEach((item, i) => {
      if (item?.$ !== "hole") array[i] = visit(item);
    });
    return array;
  }
  switch (value.$) {
    case "undefined":
      return undefined;
    case "-0":
      return -0;
    case "nan":
      return NaN;
    case "inf":
      return Infinity;
    case "-inf":
      return -Infinity;
    case "bigint":
      return BigInt(value.value);
    case "utf16":
      return value.units.map((unit: number) => String.fromCharCode(unit)).join("");
    case "ref":
      if (!(value.id in seen)) throw new Error(`unknown object reference ${value.id}`);
      return seen[value.id];
    case "date":
      return keep(new Date(visit(value.ms)));
    case "typed": {
      const Ctor = constructors[value.name as keyof typeof constructors];
      return keep(new Ctor(value.data.map(visit)));
    }
    case "map": {
      const map = keep(new Map());
      for (const [k, v] of value.entries) map.set(visit(k), visit(v));
      return map;
    }
    case "set": {
      const set = keep(new Set());
      for (const item of value.values) set.add(visit(item));
      return set;
    }
    case "object":
    case undefined: {
      const obj = keep({});
      for (const [k, v] of value.$ ? value.entries : Object.entries(value)) {
        Object.defineProperty(obj, k, { value: visit(v), enumerable: true, writable: true, configurable: true });
      }
      return obj;
    }
    default:
      throw new Error(`unknown tagged value ${value.$}`);
  }
}
