// Refresh only when the archived producer or the migration scenario changes.
// Use the actual tagged sources without checking out or modifying another tree.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { relative } from "node:path";
import { build } from "esbuild";
import { compileReference } from "./reference.mjs";

const revision = "73e7fa2523693f914f5e74a66b3936fcde9babaa"; // v0.2.4
const { outputFiles } = await build({
  entryPoints: ["src/index.ts"],
  platform: "node",
  bundle: true,
  write: false,
  format: "cjs",
  plugins: [
    {
      name: "minecs-0.2.4",
      setup(builder) {
        builder.onLoad({ filter: /\/src\/[^/]+\.ts$/ }, ({ path }) => {
          const name = relative(process.cwd(), path).replaceAll("\\", "/");
          if (!name.startsWith("src/")) return;
          const contents = execFileSync("git", ["show", revision + ":" + name], { encoding: "utf8" });
          return { contents, loader: "ts" };
        });
      },
    },
  ],
});
const mod = { exports: {} };
const legacy = new Function("module", "exports", outputFiles[0].text + ";return module.exports")(mod, mod.exports);
const { Component, Schema, type, SerialMode } = legacy;
const operations = [];
function register(name, fields) {
  class C extends Schema {}
  for (const [key, kind] of Object.entries(fields)) type(kind)(C.prototype, key);
  Component(name)(C);
  operations.push({ op: "registerComponent", name, fields });
  return C;
}

const Pose = register("Pose", { x: "number", y: "number", aim: ["float32", 3] });
const Team = register("Team", { id: "uint8", name: "string", stats: "object" });
const world = legacy.createWorld(12);
const active = legacy.defineQuery([Pose, Team]);
function spawn(x, name) {
  const eid = legacy.addEntity(world);
  legacy.addComponent(world, Pose, eid, { x, y: -x, aim: [0, 0.5, 0] });
  legacy.addComponent(world, Team, eid, { id: eid + 1, name, stats: { points: [2, 4] } });
  return eid;
}
const player = spawn(12.5, "blue");
const other = spawn(3, "café");
active(world);
legacy.stepWorld(world);
const stream = legacy.createDeltaSerializer(world);
function packet() {
  const bytes = Buffer.from(stream.serialize());
  assert.equal(bytes.readUInt16BE(), 5);
  return { mode: "binary", data: bytes.toString("base64") };
}
operations.push(
  { op: "deserializeWorld", payload: packet() },
  {
    op: "deserializeWorld",
    world: "json",
    payload: { mode: "jsonText", data: JSON.stringify(legacy.serializeWorld(SerialMode.JSON, world)) },
  },
  {
    op: "deserializeWorld",
    world: "b64",
    payload: { mode: "base64", data: legacy.serializeWorld(SerialMode.BASE64, world) },
  },
  { op: "snapshot" },
  { op: "createDeltaSerializer", as: "relay" },
  { op: "generateDelta", serializer: "relay", as: "baseline" },
  { op: "deserializeWorld", world: "peer", from: "baseline" },
);
for (let frame = 1; frame <= 4; frame++) {
  const pose = world(Pose, player);
  pose.x += 0.25;
  pose.aim[1] += frame;
  world(Team, player).stats.points.push(frame);
  if (frame === 1) legacy.removeEntity(world, other);
  if (frame === 2) spawn(-3.5, "replacement");
  if (frame === 3) legacy.removeComponent(world, Team, player);
  if (frame === 4) legacy.addComponent(world, Team, player, { id: 9, name: "red" });
  legacy.stepWorld(world);
  operations.push(
    { op: "applyDelta", payload: packet() },
    { op: "generateDelta", serializer: "relay", as: "change" + frame },
    { op: "applyDelta", world: "peer", from: "change" + frame },
    { op: "hashWorldState", as: "host" + frame },
    { op: "hashWorldState", world: "peer", sameAs: "host" + frame },
  );
}
operations.push({ op: "snapshot" }, { op: "serializeWorld", as: "current" });

const make = await compileReference();
const run = make();
let result;
for (const op of operations) {
  result = run(op);
  assert.equal(result.error, undefined, JSON.stringify({ op, error: result.error }));
}
const bytes = Uint8Array.from(Buffer.from(result.result.data, "base64"));
assert.equal(bytes[1], 6);
assert.throws(() => legacy.deserializeWorld(bytes), /Mismatched serializer version: 6, expected: 5/);
const path = "parity/fixtures/yage-0.2.4.json";
const trace = "[\n  " + operations.map((op) => JSON.stringify(op)).join(",\n  ") + "\n]\n";
if (process.argv.includes("--record")) writeFileSync(path, trace);
else assert.equal(readFileSync(path, "utf8"), trace);
console.log("Verified 0.2.4 full and incremental packets and version 6 rejection");
