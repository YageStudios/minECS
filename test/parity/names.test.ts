// Separate file: a non-Latin1 component name used to break every binary payload
import { expect, test } from "vitest";
import { Component, type } from "../../src/Decorators";
import { Schema } from "../../src/Schema";
import { defineQuery } from "../../src/Query";
import { addComponent, addEntity, createWorld, removeComponent } from "../../src/World";
import { SNAPSHOT_MODES, expectSame, join, link } from "./helpers";

@Component("NmÜñí_座標")
class NmUnicode extends Schema {
  @type("number")
  x: number;
}

const query = defineQuery([NmUnicode]);

const setup = () => {
  const world = createWorld(32);
  query(world);
  const eid = addEntity(world);
  addComponent(world, NmUnicode, eid, { x: 5 });
  return { world, eid };
};

test.each(SNAPSHOT_MODES)("%s snapshot of a component with a non-Latin1 name", (mode) => {
  const { world, eid } = setup();
  const clone = join(world, mode);
  expect(clone(NmUnicode, eid).x).toBe(5);
  expect([...query(clone)]).toEqual([eid]);
  expectSame(clone, world);
});

test("deltas of a component with a non-Latin1 name", () => {
  const { world, eid } = setup();
  const { sync } = link(world);
  sync();
  world(NmUnicode, eid).x = 6;
  sync();
  removeComponent(world, NmUnicode, eid);
  sync();
});
