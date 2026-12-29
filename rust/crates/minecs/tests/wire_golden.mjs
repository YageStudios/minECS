// Run from the repository root. Only the checked-in TypeScript implementation writes these bytes.
import { build } from "esbuild";
import { readFileSync, writeFileSync } from "node:fs";
import { deepStrictEqual, equal, throws } from "node:assert/strict";

const { outputFiles } = await build({
  entryPoints: ["src/index.ts"],
  bundle: true,
  format: "esm",
  platform: "node",
  write: false,
});
const url = "data:text/javascript;base64," + Buffer.from(outputFiles[0].contents).toString("base64");
const ecs = await import(url);
const {
  Schema,
  type,
  Component,
  defineQuery,
  createWorld,
  addEntity,
  addComponent,
  removeEntity,
  disableComponent,
  stepWorld,
  serializeWorld,
  deserializeWorld,
  SerialMode,
  createDeltaSerializer,
  applyDelta,
} = ecs;

class Tag extends Schema {}
Component("地球🚀")(Tag);
class Data extends Schema {}
type("string")(Data.prototype, "title");
type("object")(Data.prototype, "graph");
type("boolean")(Data.prototype, "flag");
type("int16")(Data.prototype, "small");
type("number")(Data.prototype, "x");
type(["float32", 3])(Data.prototype, "v");
Component("Data")(Data);

const q = defineQuery([Tag, Data]);
const fixtures = {};
const capture = (name, bytes) => {
  const view = Buffer.from(bytes);
  fixtures[name] = view.toString("base64");
  return view;
};
const full = (world) => Buffer.from(serializeWorld(SerialMode.BINARY, world));
const world = createWorld(128);
capture("empty", full(world));
q(world);
for (let eid = 0; eid < 4; eid++) {
  equal(addEntity(world), eid);
  addComponent(world, Data, eid);
  addComponent(world, Tag, eid);
}
const first = world(Data, 0);
first.title = "ß\0Ā🚀";
first.x = -0;
first.v = [0, 0.1, -Infinity];
first.small = -32000;
first.flag = true;
const node = { value: 7 };
// Position 1 must be a hole, distinct from the explicit undefined at 2.
const tail = [node, undefined, undefined, null, -0, 8n];
delete tail[1];
first.graph = { node, tail };
world(Data, 1).graph = [node, new Uint32Array([0xffffffff, 31])];
world(Data, 2).graph = { date: new Date(123456), things: new Map([[node, new Set([1, 2])]]) };
const cycle = {};
cycle.self = cycle;
world(Data, 3).graph = cycle;
const send = createDeltaSerializer(world);
const initial = capture("baseline", send.serialize());
const replica = deserializeWorld(initial);
deepStrictEqual(full(replica), initial);
const delta = (name) => {
  const payload = capture(name, send.serializeView());
  applyDelta(payload, replica);
  // Serialize the replica, not the sender. A full snapshot changes the next delta.
  return full(replica);
};
delta("whole_lists");
delta("idle");

// Sequence numbers are independent of the platform pointer width. Exercise
// both sides of 2**32 by replacing only the one-byte sequence in two packets.
const future = deserializeWorld(initial);
for (const [name, number] of [
  ["whole_lists", [255, 255, 255, 255, 15]],
  ["idle", [128, 128, 128, 128, 16]],
]) {
  const bytes = Buffer.from(fixtures[name], "base64");
  applyDelta(Buffer.concat([bytes.subarray(0, 4), Buffer.from(number), bytes.subarray(5)]), future);
}
deepStrictEqual(full(future), initial);

stepWorld(world);
world(Data, 3).graph = { same: node };
first.v[1] = 0;
first.x = NaN;
disableComponent(world, Tag, 2);
removeEntity(world, 1);
delta("held_and_removed");
stepWorld(world);
q(world);
first.graph.node.value = 11;
first.v = [1, 2, 3];
world(Data, 2).x = 9;
world(Data, 1).x = 7;
delta("shared_and_reordered");
first.x = 1;
first.title = "temp";
capture("snapshot", full(world));
first.x = NaN;
first.title = "ß\0Ā🚀";
delta("forced_resend");
defineQuery([Data])(world);
delta("new_query");
send.reset();
const restart = capture("reset", send.serialize());
deepStrictEqual(full(replica), restart);
delta("after_reset");
const wide = createWorld(65536, { components: [Tag], systems: [] });
addComponent(wide, Tag, addEntity(wide));
capture("wide", full(wide));

// A shape-less entry between shaped and unchanged values retains the next
// visited shape list. This affects bytes even when that shape isn't referenced.
const quirk = createWorld(3);
for (let i = 0; i < 3; i++) addEntity(quirk);
quirk(Data, 2).graph = { name: "X" };
const stream = createDeltaSerializer(quirk);
stream.serialize();
quirk(Data, 0).graph = { k: 1 };
quirk(Data, 1).graph = new Map([[1, 2]]);
void quirk(Data, 2).graph;
capture("shape_alias", stream.serialize());

// Validation precedes dirty marking, but a fixed-array copy can fail after
// other writes. Serialize a snapshot so even unchanged marked fields are visible.
const validation = createWorld(8);
addEntity(validation);
const tracked = createDeltaSerializer(validation);
tracked.serialize();
throws(() => addComponent(validation, Data, 0, { x: "bad" }));
full(validation);
capture("invalid_before_snapshot", tracked.serialize());
throws(() => addComponent(validation, Data, 0, { x: 9, v: [1, 2, 3, 4] }));
full(validation);
capture("partial_before_snapshot", tracked.serialize());

// A fresh registry keeps the earlier fixtures independent of these 63 tags.
const boundary = await import(url + "#mask-boundary");
const tags = Array.from({ length: 63 }, (_, i) => {
  class Tag extends boundary.Schema {}
  boundary.Component("Tag" + String(i).padStart(2, "0"))(Tag);
  return Tag;
});
for (const count of [31, 62]) {
  const options = { components: tags.slice(0, count), systems: [] };
  const host = boundary.createWorld(4, options);
  for (let id = 0; id < 3; id++) boundary.addComponent(host, tags[count - 31], boundary.addEntity(host));
  for (const mode of [SerialMode.BINARY, SerialMode.BASE64, SerialMode.JSON]) {
    const packet = boundary.serializeWorld(mode, host);
    const peer = boundary.deserializeWorld(packet, boundary.createWorld(4, options));
    const json = mode === SerialMode.JSON;
    equal(peer.entityMasks.length, count / 31 + (json ? 0 : 1));
    equal(boundary.hasComponent(peer, tags[count], 0), false);
    boundary.addComponent(peer, tags[count], 2);
    equal(peer.componentMap.get(tags[count]).generationId, count / 31 - (json ? 1 : 0));
    equal(boundary.hasComponent(peer, tags[count], 0), json);
  }
}

const file = new URL("./wire_golden.json", import.meta.url);
if (process.argv.includes("--record")) {
  writeFileSync(file, JSON.stringify(fixtures, null, 2) + "\n");
} else {
  deepStrictEqual(fixtures, JSON.parse(readFileSync(file, "utf8")));
}
console.log(
  Object.keys(fixtures).length,
  "TypeScript binary fixtures",
  process.argv.includes("--record") ? "recorded" : "verified",
);
