// Generate operations once. Neither ECS uses its own PRNG when replaying them.
export function random(seed) {
  return (limit) => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return Math.floor((((t ^ (t >>> 14)) >>> 0) / 4294967296) * limit);
  };
}

// Fail on unexpected errors even if both runtimes agree. A stale packet
// after a failed send could otherwise satisfy a later checkpoint.
export function checkedTrace(operations) {
  return operations.map((op) => ({
    expectError: null,
    ...(op.op === "addComponent" && { captureInput: true }),
    ...op,
  }));
}

function setup(size) {
  return [
    { op: "registerComponent", name: "Position", fields: { x: "number", y: "number" } },
    { op: "registerComponent", name: "Velocity", fields: { x: "number", y: "number" } },
    {
      op: "registerComponent",
      name: "Data",
      fields: {
        name: { type: "string", default: "test" },
        payload: "object",
        samples: ["float32", 3],
        priority: "int16",
      },
    },
    { op: "registerComponent", name: "Active" },
    { op: "registerSystem", name: "MovementSystem", components: ["Position", "Velocity"], implementation: "movement" },
    {
      op: "registerSystem",
      name: "Act",
      components: ["Active", "Position"],
      frameMod: 3,
      frameModOffset: 1,
      onRun: [{ op: "increment", component: "Position", field: "x", value: -0.125 }],
    },
    {
      op: "registerSystem",
      name: "Draw",
      components: ["Active"],
      draw: true,
      onRun: [{ op: "query", components: ["Position", "Data"] }],
    },
    { op: "createWorld", size },
    { op: "createDeltaSerializer", as: "delta" },
    { op: "generateDelta", serializer: "delta", as: "start" },
    { op: "deserializeWorld", world: "peer", from: "start" },
  ];
}

export function randomized(seed, steps) {
  const rand = random(seed);
  const size = 8 + rand(9);
  const pick = (items) => items[rand(items.length)];
  const ops = setup(size);
  const aliases = [];
  const fields = ["Active", "Velocity", "Data", "Position"];
  const dynamic = [
    { a: 1, b: { $: "-0" } },
    { b: { $: "-0" }, a: 1 },
    { name: "Δelta" },
    { k: [1, { $: "undefined" }, { $: "hole" }, { $: "nan" }] },
    { $: "set", values: [1, "hi"] },
    {
      $: "map",
      entries: [
        [1, 3],
        ["a", 3],
      ],
    },
    { $: "undefined" },
    null,
    "title",
    { inner: { x: [1, 2, 3] } },
  ];
  for (let i = 0; i < steps; i++) {
    const kind = rand(100);
    if (!aliases.length || (kind < 24 && aliases.length < size)) {
      const entity = `e${i}`;
      aliases.push(entity);
      ops.push(
        { op: "addEntity", as: entity },
        { op: "addComponent", entity, component: "Position", data: { x: rand(200) - 100, y: rand(50) } },
        { op: "addComponent", entity, component: pick(fields) },
      );
      continue;
    }
    const entity = pick(aliases);
    const component = pick(fields);
    const components = [...new Set([component, pick(fields)])];
    const amount = (rand(1_000_000) - 500_000) / 37;
    if (kind < 35) {
      ops.push({ op: "removeEntity", entity });
      aliases.splice(aliases.indexOf(entity), 1);
    } else if (kind < 47) {
      const data = component === "Velocity" ? { x: amount, y: amount / 2 } : {};
      ops.push({ op: "addComponent", entity, component, data, reset: !!rand(2) });
    } else if (kind < 54) {
      ops.push({ op: pick(["removeComponent", "disableComponent"]), entity, component });
    } else if (kind < 60) {
      ops.push({ op: "set", entity, component: "Velocity", field: "x", value: amount });
    } else if (kind < 66) {
      ops.push({ op: "set", entity, component: "Data", field: "payload", value: pick(dynamic) });
    } else if (kind < 69) {
      ops.push({
        op: "copy",
        entity,
        component: "Data",
        field: "payload",
        source: { entity: pick(aliases), component: "Data", field: "payload" },
      });
    } else if (kind < 73) {
      ops.push({ op: "setIndex", entity, component: "Data", field: "samples", index: rand(3), value: amount });
    } else if (kind < 81) {
      ops.push({ op: pick(["query", "queryHas", "peek", "sortQuery"]), components, entity, descending: !!rand(2) });
    } else if (kind < 88) {
      ops.push({ op: pick(["stepWorld", "stepWorldDraw", "stepWorldTiming", "clearWorldTiming", "snapshot"]) });
    } else if (kind < 92) {
      ops.push(
        { op: "serializeWorld", mode: pick(["binary", "json", "view", "base64"]), as: "snap" },
        { op: "deserializeWorld", world: "peer", from: "snap" },
      );
    } else {
      ops.push(
        { op: "generateDelta", serializer: "delta", as: "patch", view: !!rand(2) },
        { op: "applyDelta", from: "patch", world: "peer" },
      );
    }
  }
  ops.push(
    { op: "stepWorld" },
    { op: "generateDelta", serializer: "delta", as: "patch" },
    { op: "applyDelta", from: "patch", world: "peer" },
    { op: "snapshot", world: "peer" },
  );
  return checkedTrace(ops);
}

export function simulation(seed, frames) {
  const rand = random(seed);
  const ops = setup(8);
  for (let entity = 0; entity < 4; entity++) {
    ops.push(
      { op: "addEntity", as: `actor${entity}` },
      { op: "addComponent", component: "Position", entity },
      { op: "addComponent", component: "Active", entity },
      { op: "addComponent", component: "Velocity", entity, data: { x: rand(1000) / 13, y: -rand(1000) / 17 } },
    );
  }
  for (let i = 0; i < frames; i++) {
    if (i % 53 === 0) {
      ops.push({ op: "set", entity: rand(4), component: "Velocity", field: "x", value: (rand(2000) - 1000) / 71 });
    }
    if (i % 37 === 0) ops.push({ op: "stepWorldDraw" });
    ops.push({ op: "stepWorld" });
    if (i % 127 === 0 || i === frames - 1) {
      ops.push(
        { op: "generateDelta", serializer: "delta", as: "patch" },
        { op: "applyDelta", world: "peer", from: "patch" },
        { op: "hashWorldState", as: "hostHash" },
        { op: "hashWorldState", world: "peer", as: "replicaHash", sameAs: "hostHash" },
      );
    }
  }
  ops.push(
    { op: "serializeWorld", as: "final" },
    { op: "serializeWorld", world: "peer", as: "replica", sameAs: "final" },
  );
  return checkedTrace(ops);
}
