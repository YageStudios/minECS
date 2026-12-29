import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { checkObservation, difference, minimize, traceText } from "./compare.mjs";
import { randomized, simulation } from "./generators/operations.mjs";
import { multiWorld } from "./generators/multi-world.mjs";
import { lockstep } from "./generators/lockstep.mjs";
import { compileReference } from "./reference.mjs";

const make = await compileReference();
const file = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

test("each checked-in trace has an isolated TS registry and a stable recording", () => {
  for (const fixture of readdirSync(new URL("./fixtures", import.meta.url))) {
    if (!fixture.endsWith(".json")) continue;
    const operations = JSON.parse(file("./fixtures/" + fixture));
    const recording = file("./reference/" + fixture + "l")
      .trimEnd()
      .split("\n")
      .map(JSON.parse);
    const observed = operations.map(make());
    assert.equal(difference(recording, observed), undefined, fixture);
  }
});

test("first divergence includes key order, missing properties, type and byte offsets", () => {
  assert.deepEqual(difference({ x: 0, y: 1 }, { y: 1, x: 0 }), { path: ".keys[0]", expected: "x", actual: "y" });
  assert.deepEqual(difference({ a: { $: "undefined" } }, {}), {
    path: ".a",
    expected: { $: "undefined" },
    actual: { $: "missing" },
  });
  assert.equal(difference({ a: [-0] }, { a: [0] }).path, ".a[0]");
  assert.equal(difference(null, {}).path, "");
  assert.equal(difference([1], { 0: 1 }).path, "");
  assert.deepEqual(difference({ mode: "binary", data: "AQID" }, { mode: "binary", data: "AQIDAA==" }), {
    path: ".bytes[3]",
    expected: { $: "missing" },
    actual: 0,
  });
});

test("reduction retains the failing field and discards unrelated steps", async () => {
  const operations = ["createWorld", "a", "b", "dependency", "x", "extra", "trigger", "tail"].map((op) => ({ op }));
  const replay = async (ops) => {
    const i = ops.findIndex((op) => op.op === "trigger");
    const path = ops.some((op) => op.op === "dependency") ? ".x" : ".wrongReason";
    return { direction: "TypeScript ↔ Rust", i, op: ops[i], path };
  };
  const reduced = await minimize(operations, await replay(operations), replay);
  assert.deepEqual(reduced, [{ op: "createWorld" }, { op: "dependency" }, { op: "trigger" }]);
});

test("a seed reproduces exactly and maintains valid operations", () => {
  for (let seed = 0; seed < 5; seed++) {
    const ops = randomized(seed, 100);
    assert.deepEqual(ops, randomized(seed, 100));
    const run = make();
    for (const op of ops) {
      const { error } = run(op);
      assert.equal(error, undefined, JSON.stringify(op));
    }
  }
});

test("the seeded movement host and replica reach identical bytes", () => {
  const run = make();
  const ops = simulation(17, 300);
  let hash;
  for (const op of ops.slice(0, -2)) {
    const { error, result } = run(op);
    assert.equal(error, undefined);
    if (op.as === "hostHash") hash = result;
    if (op.as === "replicaHash") assert.equal(result, hash);
  }
  const host = run(ops.at(-2));
  const peer = run(ops.at(-1));
  assert.equal(host.result.mode, "binary");
  assert.equal(host.result.data, peer.result.data);
});

test("a generated negative zero survives stdin and reduced fixture serialization", () => {
  const op = simulation(0, 1).find((op) => op.component === "Velocity");
  assert.ok(Object.is(op.data.y, -0));
  assert.deepEqual(JSON.parse(traceText(op)).data.y, { $: "-0" });
  assert.deepEqual(JSON.parse(traceText([NaN, Infinity, -Infinity])), [{ $: "nan" }, { $: "inf" }, { $: "-inf" }]);
});

test("matching errors or stale local worlds cannot satisfy an explicit lockstep checkpoint", () => {
  const action = { expectError: null, matchWorlds: ["typed"] };
  assert.deepEqual(checkObservation(action, { error: "stale packet" }), {
    direction: "trace ↔ result",
    path: ".error",
    expected: null,
    actual: "stale packet",
  });
  assert.deepEqual(checkObservation(action, { worlds: { main: { frame: 2 }, typed: { frame: 1 } } }), {
    direction: "main ↔ typed",
    path: ".worlds.typed.frame",
    expected: 2,
    actual: 1,
  });
  assert.equal(checkObservation({ expectError: "invalid" }, { error: "invalid" }), undefined);
});

test("every lockstep action checks two delta streams and both restored snapshots", () => {
  const run = make();
  const saved = new Map();
  const bindings = new Set();
  const sums = new Set();
  let ticks = 0,
    invalid = 0,
    invalidStats = 0,
    actions = 0,
    snapshots = 0,
    packets = 0,
    patches = 0;
  for (const op of lockstep(3, 32)) {
    const observation = run(op);
    const { result, error, worlds } = observation;
    assert.equal(checkObservation(op, observation), undefined);
    if (op.op === "addComponent") {
      assert.ok(Object.hasOwn(observation, "input"));
      if (op.world === "typed" && ["Position", "Velocity", "Packed", "Precise"].includes(op.component)) {
        assert.equal(op.requireBinding, true);
        bindings.add(op.component);
      }
    }
    if (op.op === "sum") {
      assert.equal(op.generated === true, op.world === "typed");
      if (op.generated) {
        sums.add(op.component + "." + op.field);
        if (op.component === "Precise") {
          const { values } = worlds.typed.components.find((c) => c.name === op.component);
          assert.equal(values[op.field][op.entity], op.field === "x" ? 2 * Number.MIN_VALUE : 0xfffffffe);
        }
      }
    }
    if (op.op === "addComponent" && op.component === "Packed" && op.data.x === undefined) {
      assert.equal(error, "Invalid schema for component Packed on entity 1");
      invalid++;
    } else if (op.op === "addComponent" && op.component === "Stats" && op.data.extra) {
      assert.equal(error, `Invalid schema for component Stats on entity ${op.entity}`);
      assert.equal(observation.input.title, "初期");
      assert.equal(observation.input.active, true);
      invalidStats++;
    } else {
      assert.equal(error, undefined, JSON.stringify(op));
    }
    if (op.world === "snapshotSource" && op.op !== "createWorld" && op.op !== "serializeWorld") {
      assert.deepEqual(worlds.main, worlds.typed);
      assert.deepEqual(worlds.main, worlds.snapshotSource);
      if (op.op === "stepWorld" || op.op === "stepWorldTiming") ticks++;
      actions++;
    }
    if (op.op === "serializeWorld") snapshots++;
    if (op.op === "generateDelta") {
      const mode = Buffer.from(result.data, "base64")[2];
      if (mode === 2) patches++;
      packets++;
    }
    if (op.sameAs) assert.deepEqual(result, saved.get(op.sameAs));
    if (op.as) saved.set(op.as, result);
  }
  assert.equal(ticks, 32);
  assert.equal(invalid, 3);
  assert.equal(invalidStats, 3);
  assert.deepEqual(bindings, new Set(["Position", "Velocity", "Packed", "Precise"]));
  assert.deepEqual(sums, new Set(["Packed.x", "Packed.y", "Precise.x", "Precise.y"]));
  assert.equal(packets, (actions + 1) * 2);
  assert.equal(snapshots, (actions + 1) * 3);
  assert.ok(patches > 0, "snapshot checks must leave incremental patch mode reachable");
});

test("Yage drops lazy query bookkeeping but keeps explicit numeric query order", () => {
  const run = make();
  const operations = JSON.parse(file("./fixtures/yage-state-hash.json"));
  const hashes = new Map();
  for (const op of operations) {
    const { result, error } = run(op);
    assert.equal(error, undefined);
    if (op.op !== "hashWorldState") continue;
    assert.match(result, /^[0-9a-f]{16}$/);
    if (op.sameAs) assert.equal(hashes.get(op.sameAs), result);
    hashes.set(op.as, result);
  }
  assert.notEqual(hashes.get("lazy"), hashes.get("ordered"));
  assert.notEqual(hashes.get("ordered"), hashes.get("two"));
  assert.notEqual(hashes.get("committed"), hashes.get("after"));
});

test("100 components and three peers agree after four generations of mask updates", () => {
  const run = make(),
    values = new Map();
  for (const op of multiWorld(2, 50)) {
    const { result, error, worlds } = run(op);
    assert.equal(error, undefined);
    if (op.sameAs) assert.deepEqual(result, values.get(op.sameAs));
    if (op.as) values.set(op.as, result);
    if (op.op === "createWorld") {
      const { components } = worlds[op.world];
      assert.equal(components.length, 100);
      assert.equal(components.at(-1).generation, 3);
    }
  }
});
