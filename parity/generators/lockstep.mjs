import { checkedTrace, random } from "./operations.mjs";

// A full snapshot changes delta tracking. Keep a third game for snapshots
// so the other two streams can produce ordinary incremental list patches.
export function lockstep(seed, frames) {
  const rand = random(seed);
  const ops = [
    { op: "registerComponent", name: "Position", generated: true },
    { op: "registerComponent", name: "Velocity", generated: true },
    {
      op: "registerComponent",
      name: "Packed",
      fields: { x: { type: "float32", required: true }, y: { type: "int8", default: -7 } },
    },
    { op: "registerComponent", name: "Precise", fields: { x: "number", y: "uint32" } },
    { op: "registerComponent", name: "Name", fields: { label: "string", state: "object" } },
    { op: "registerSystem", name: "Movement", components: ["Position", "Velocity"], implementation: "movement" },
    {
      op: "registerSystem",
      name: "Counters",
      components: ["Packed"],
      onInit: [{ op: "increment", component: "Packed", field: "y", value: 1 }],
      onRun: [{ op: "increment", component: "Packed", field: "x", value: 0.125 }],
    },
    { op: "registerSystem", name: "Display", components: ["Name"], draw: true },
    { op: "createWorld", size: 17 },
    { op: "createWorld", world: "typed", size: 17 },
    { op: "createWorld", world: "snapshotSource", size: 17 },
    { op: "createDeltaSerializer", as: "dynamic" },
    { op: "createDeltaSerializer", world: "typed", as: "generated" },
  ];

  let checkpoint = 0;
  function verify() {
    const first = checkpoint === 0;
    const view = ++checkpoint % 2 === 0;
    ops.push(
      { op: "serializeWorld", world: "snapshotSource", as: "full", mode: view ? "view" : "binary" },
      { op: "generateDelta", serializer: "dynamic", as: "bag", view, ...(first && { sameAs: "full" }) },
      { op: "generateDelta", world: "typed", serializer: "generated", as: "row", view: !view, sameAs: "bag" },
      { op: first ? "deserializeWorld" : "applyDelta", world: "replica", from: "row" },
      { op: "deserializeWorld", world: "restored", from: "full" },
      { op: "serializeWorld", world: "restored", as: "loaded", sameAs: "full" },
      { op: "serializeWorld", world: "replica", as: "synced", sameAs: "full" },
    );
  }

  function play(action) {
    const typed = { ...action, world: "typed" };
    if (action.op === "addComponent") {
      typed.generated = true;
      if (action.component !== "Name") typed.requireBinding = true;
    }
    if (action.op === "sum") typed.generated = true;
    ops.push(action, typed, { ...action, world: "snapshotSource", matchWorlds: ["main", "typed"] });
    verify();
  }

  verify();
  for (let id = 0; id < 17; id++) play({ op: "addEntity" });
  function spawn(entity) {
    play({ op: "addComponent", component: "Position", entity, data: { y: -entity, x: rand(19) / 17 } });
    play({ op: "addComponent", component: "Velocity", entity, data: { x: rand(21) / 11, y: -rand(17) / 7 } });
    play({ op: "addComponent", component: "Packed", entity, data: { x: rand(31) / 13, y: rand(1024) - 512 } });
    play({ op: "addComponent", component: "Precise", entity, data: { x: Number.MIN_VALUE, y: -1.25 } });
  }
  spawn(0);
  spawn(16);
  play({ op: "addComponent", component: "Name", entity: 16, data: { label: "北", state: { count: 0 } } });
  play({
    op: "addComponent",
    component: "Packed",
    entity: 1,
    data: { y: 8 },
    expectError: "Invalid schema for component Packed on entity 1",
  });
  play({ op: "addComponent", component: "Packed", entity: 1, data: { x: 1 / 3 } });
  play({ op: "addComponent", component: "Packed", entity: 1, data: { x: "duplicate" } });
  play({ op: "addComponent", component: "Position", entity: 1 });
  play({ op: "query", components: ["Position", "Packed"] });
  // Fractional float32 sum, aliased subnormal addition and uint32 wrap.
  play({ op: "sum", component: "Packed", entity: 0, other: 1, field: "x" });
  play({ op: "sum", component: "Precise", entity: 0, other: 0, field: "x" });
  play({ op: "sum", component: "Precise", entity: 0, other: 16, field: "y" });

  for (let tick = 0; tick < frames; tick++) {
    if (tick % 11 === 0) {
      play({ op: "set", component: "Velocity", entity: 16, field: "x", value: (rand(500) - 250) / 29 });
      play({ op: "sum", component: "Packed", entity: 0, other: rand(2), field: "y" });
    }
    if (tick % 13 === 0) {
      play({ op: "setIndex", component: "Name", entity: 16, field: "state", index: "count", value: tick });
      play({ op: "stepWorldDraw" });
    }
    if (tick % 19 === 0) {
      play({ op: "removeComponent", component: "Velocity", entity: 0 });
      play({ op: "peek", components: ["Velocity", "Position"] });
      play({ op: "addComponent", component: "Velocity", entity: 0, data: { x: 0.25, y: -0 } });
    }
    if (tick % 31 === 0) {
      play({ op: "disableComponent", component: "Name", entity: 16 });
      play({ op: "removeEntity", entity: 16 });
      play({ op: "addEntity" });
      spawn(16);
      play({ op: "addComponent", component: "Name", entity: 16, reset: false, data: { label: "again" } });
    }
    play({ op: tick % 23 === 0 ? "stepWorldTiming" : "stepWorld" });
  }
  return checkedTrace(ops);
}
