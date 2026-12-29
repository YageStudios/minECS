// Top-level overrides can keep aliases and run arbitrary callbacks. A JSON trace
// cannot observe these caller-side effects. See minecs/tests/overrides.rs.
import assert from "node:assert/strict";
import { compileFunction } from "node:vm";
import { build } from "esbuild";

const { outputFiles } = await build({
  entryPoints: ["src/index.ts"],
  platform: "node",
  bundle: true,
  write: false,
  format: "cjs",
});
const reference = { exports: {} };
compileFunction(outputFiles[0].text, ["module", "exports"])(reference, reference.exports);
const { Component, Schema, type, defaultValue, addEntity, addComponent, hasComponent, createWorld } = reference.exports;

class Probe extends Schema {}
type("number")(Probe.prototype, "a");
type(["number"])(Probe.prototype, "first");
type(["number"])(Probe.prototype, "trigger");
type("string")(Probe.prototype, "tail");
type(["number"])(Probe.prototype, "last");
type("number")(Probe.prototype, "bonus");
defaultValue(13)(Probe.prototype, "bonus");
type("string")(Probe.prototype, "present");
type("string")(Probe.prototype, "added");
type("string")(Probe.prototype, "explicit");
defaultValue("empty")(Probe.prototype, "explicit");
Component()(Probe);

class Variant extends Schema {}
type(["number"])(Variant.prototype, "item");
type("string")(Variant.prototype, "item");
Component()(Variant);

// Any array member of a union enables typed array conversion.
{
  const game = createWorld(2);
  const numbers = new Uint8Array([4, 5]);
  const data = { item: numbers };
  addComponent(game, Variant, addEntity(game), data);
  addComponent(game, Variant, addEntity(game), { item: "fallback" });
  assert.equal(data.item, numbers);
  numbers[0] = 9;
  assert.deepEqual(game(Variant, 0).item, [4, 5]);
  assert.equal(game(Variant, 1).item, "fallback");
}

for (const mode of ["plain", "copy", "throw"]) {
  const world = createWorld(4);
  const eid = addEntity(world);
  const events = [];
  const project = (name, output) => ({
    toJSON() {
      events.push(name);
      if (name === "inner" && mode === "throw") throw new Error("inside copy");
      return output;
    },
  });
  const inner = project("inner", 7);
  const first = new Uint8Array([11]);
  const trigger = mode === "plain" ? [2] : new Uint8Array([2]);
  const tail = project("tail", "ok");
  const last = mode === "plain" ? [3] : new Uint8Array([3]);
  // Use reverse property order to distinguish store enumeration from bag enumeration.
  const input = { last, tail, trigger, first: project("first", first), a: project("outer", inner) };
  const add = () => addComponent(world, Probe, eid, input);
  if (mode === "plain") {
    assert.throws(add, (err) => err.error.message === "Invalid schema for component Probe on entity 0");
    assert.deepEqual(events, ["outer", "first", "tail"]);
    assert.equal(input.bonus, 13);
    assert.equal(input.tail, "ok");
  } else if (mode === "throw") {
    assert.throws(add, /inside copy/);
    assert.deepEqual(events, ["outer", "first", "inner"]);
  } else {
    add();
    assert.deepEqual(events, ["outer", "first", "inner", "tail"]);
    const row = world(Probe, eid);
    assert.equal(row.a, 7);
    assert.equal(row.bonus, 13);
    assert.equal(row.tail, "ok");
    assert.deepEqual(row.first, [11]);
    assert.deepEqual(row.trigger, [2]);
    assert.deepEqual(row.last, [3]);
    assert.equal(row.explicit, "empty");
  }
  assert.equal(hasComponent(world, Probe, eid), mode === "copy");
  assert.equal(input.a, inner);
  assert.equal(input.first, first);
  assert.equal(input.trigger, trigger);
  assert.equal(input.last, last);
  if (mode !== "plain") {
    assert.equal(input.tail, tail);
    assert.equal(Object.hasOwn(input, "bonus"), false);
  }
}

// A copied own key wins even when undefined. A key missing at the time of
// the copy can still be supplied through an alias by an earlier callback.
const world = createWorld(4);
const eid = addEntity(world);
const input = {
  trigger: new Uint8Array([2]),
  tail: {
    toJSON() {
      input.last = new Uint8Array([3]);
      input.present = "replaced";
      input.added = "late";
      input.explicit = "ignored";
      return "ran";
    },
  },
  present: "original",
  explicit: undefined,
};
addComponent(world, Probe, eid, input);
const row = world(Probe, eid);
assert.deepEqual(row.last, [3]);
assert.equal(row.present, "original");
assert.equal(row.added, "late");
assert.equal(row.explicit, "empty");
assert.equal(input.present, "replaced");
assert.equal(input.explicit, "ignored");
assert.ok(input.last instanceof Uint8Array);

// A projection on a protected bag happens on the private copy. The typed
// field later in store order must not make the first callback run twice.
for (const protect of [Object.freeze, Object.seal, Object.preventExtensions]) {
  const game = createWorld(1);
  const id = addEntity(game);
  const events = [];
  const source = {
    toJSON() {
      events.push("project");
      return 7;
    },
  };
  const trigger = new Uint8Array([2]);
  const input = protect({ a: source, trigger, bonus: undefined });
  addComponent(game, Probe, id, input);
  assert.deepEqual(events, ["project"]);
  assert.equal(input.a, source);
  assert.equal(input.trigger, trigger);
  assert.equal(input.bonus, undefined);
  const row = game(Probe, id);
  assert.equal(row.a, 7);
  assert.equal(row.bonus, 13);
  assert.deepEqual(row.trigger, [2]);
  assert.throws(
    () => {
      input.newField = 8;
    },
    { message: "Cannot add property newField, object is not extensible" },
  );
  if (protect === Object.freeze) {
    assert.throws(
      () => {
        input.a = 8;
      },
      { message: "Cannot assign to read only property 'a' of object '#<Object>'" },
    );
  } else {
    input.a = 8;
    assert.equal(input.a, 8);
  }
  assert.equal(Reflect.deleteProperty(input, "a"), protect === Object.preventExtensions);
  assert.equal(Reflect.deleteProperty(input, "missing"), true);
}
