import { mkdirSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { checkedTrace } from "./operations.mjs";

const size = Number(process.argv[2] ?? 4097);
if (!Number.isSafeInteger(size) || size < 3) {
  throw new Error("Expected at least three slots for the root, first and last entities");
}

// Each operation emits every existing slot. Two levels of init hooks avoid
// quadratic replay output or storing a separate spawn action for each entity.
const batch = Math.ceil(Math.sqrt(size - 1));
const spawn = (component, count) => Array.from({ length: count }, () => ({ op: "spawn", component }));
const last = size - 1;
const ops = [
  { op: "registerComponent", name: "Root" },
  { op: "registerComponent", name: "Batch" },
  { op: "registerComponent", name: "Slot" },
  { op: "registerComponent", name: "StressName", fields: { name: "string" } },
  {
    op: "registerSystem",
    name: "Populate",
    components: ["Root"],
    onInit: [...spawn("Batch", Math.floor(last / batch)), ...spawn("Slot", last % batch)],
  },
  {
    op: "registerSystem",
    name: "PopulateGroup",
    components: ["Batch"],
    onInit: [{ op: "addComponent", component: "Slot" }, ...spawn("Slot", batch - 1)],
  },
  {
    op: "registerSystem",
    name: "Rename",
    components: ["Slot"],
    onRun: [
      { ifFrame: 1, op: "addComponent", component: "StressName", data: { name: "filled" } },
      { ifFrame: 2, op: "removeComponent", component: "StressName" },
      { ifFrame: 3, op: "addComponent", component: "StressName" },
    ],
  },
  { op: "createWorld", size },
  { op: "addEntity", as: "root" },
  { op: "addComponent", entity: "root", component: "Root" },
  { op: "addComponent", entity: last, component: "StressName", data: { name: "尾🪐" } },
  { op: "createDeltaSerializer", as: "stream" },
  { op: "generateDelta", serializer: "stream", as: "baseline" },
  { op: "deserializeWorld", world: "peer", from: "baseline" },
];

for (const state of ["filled", "removed", "cleared"]) {
  ops.push(
    { op: "stepWorld" },
    { op: "generateDelta", serializer: "stream", as: state },
    { op: "applyDelta", world: "peer", from: state },
    { op: "get", world: "peer", entity: last, component: "StressName", field: "name" },
  );
}
ops.push(
  { op: "set", entity: last, component: "StressName", field: "name", value: "reuse" },
  { op: "removeEntity", entity: last },
  { op: "addEntity", as: "reused" },
  { op: "addComponent", entity: "reused", component: "StressName", reset: false },
  { op: "generateDelta", serializer: "stream", as: "recycle" },
  { op: "applyDelta", world: "peer", from: "recycle" },
  { op: "serializeWorld", as: "final" },
  { op: "serializeWorld", world: "peer", as: "copy", sameAs: "final" },
);

const dir = new URL("../reports/local/", import.meta.url);
mkdirSync(dir, { recursive: true });
const path = fileURLToPath(new URL("dynamic-density-" + size + ".json", dir));
writeFileSync(path, JSON.stringify(checkedTrace(ops)) + "\n");
console.log(path);
