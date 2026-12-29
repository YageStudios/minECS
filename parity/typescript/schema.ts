import { Component, Schema, defaultValue, getComponentByType, nullable, required, type } from "../../src/index";
import { decode } from "./values";

interface Field {
  type: FieldType;
  default?: unknown;
  required?: boolean;
  /** true models @type(T) @nullable(). Use "aboveType" for @nullable() @type(T). */
  nullable?: boolean | "aboveType";
}
type Fields = Record<string, Field | FieldType>;
type FieldType =
  | string
  | [FieldType, number?]
  | { set: FieldType }
  | { enum: Record<string, number> }
  | { nested: Fields };

function fieldType(t: FieldType): any {
  if (typeof t === "string") return t;
  if (Array.isArray(t)) return t.length === 1 ? [fieldType(t[0])] : [fieldType(t[0]), t[1]];
  if ("set" in t) return { set: fieldType(t.set) };
  if ("nested" in t) return schema("Nested", t.nested);
  return Object.fromEntries(
    Object.entries(t.enum).flatMap(([name, value]) => [
      [name, value],
      [value, name],
    ]),
  );
}

function schema(name: string, fields: Fields) {
  const C = { [name]: class extends Schema {} }[name];
  for (const [key, spec] of Object.entries(fields)) {
    const field: Field = typeof spec === "object" && "type" in spec ? spec : { type: spec };
    // Property decorators execute bottom to top.
    if ("default" in field) defaultValue(decode(field.default))(C.prototype, key);
    if (field.required) required()(C.prototype, key);
    if (field.nullable === true) nullable()(C.prototype, key);
    type(fieldType(field.type))(C.prototype, key);
    if (field.nullable === "aboveType") nullable()(C.prototype, key);
  }
  return C;
}

export function registerComponent(name: string, fields: Fields = {}, category = 0): typeof Schema {
  const C = schema(name, fields);
  Component(name, category)(C);
  return C;
}

export function component(name: string) {
  const result = getComponentByType(name);
  if (!result) throw new Error(`unknown trace component ${name}`);
  return result;
}
