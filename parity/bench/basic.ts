import { BenchPosition, BenchVelocity, BenchHealth, Movement, Health } from "./components";
import {
  createWorld,
  getSystem,
  addEntity,
  removeEntity,
  addComponent,
  removeComponent,
  defineQuery,
  stepWorld,
  hasComponent,
  entityExists,
  serializeWorld,
  deserializeWorld,
  applyDelta,
  createDeltaSerializer,
  SerialMode,
} from "../../src";
import { sample, measure, n } from "./measure";

sample(() => {
  const bare = createWorld(n);
  for (let i = 0; i < n; i++) addEntity(bare);
  measure("removeBare", () => {
    for (let i = 0; i < n; i++) removeEntity(bare, i);
  });
  if (bare.entitySparseSet.dense.length !== 0) throw Error("bare removal");
  const generated = createWorld(n);
  for (let i = 0; i < n; i++) addEntity(generated);
  measure("addNumeric", () => {
    for (let i = 0; i < n; i++) addComponent(generated, BenchPosition, i, { x: i, y: i * 2 });
  });
  if (generated(BenchPosition, n - 1).y !== (n - 1) * 2) throw Error("numeric constructor");
  measure("addNumericTwo", () => {
    for (let i = 0; i < n; i++) {
      addComponent(generated, BenchVelocity, i, { vx: 1, vy: 2 });
      addComponent(generated, BenchHealth, i, { hp: 50, maxHp: 100 });
    }
  });
  if (generated(BenchVelocity, n - 1).vy !== 2 || generated(BenchHealth, n - 1).hp !== 50) throw Error("numeric pair");
  for (let i = 0; i < n; i++) generated(BenchPosition, i);
  measure("generatedReadWrite", () => {
    for (let k = 0; k < 100; k++) for (let i = 0; i < n; i++) generated(BenchPosition, i).x++;
  });
  if (generated(BenchPosition, n - 1).x !== n + 99) throw Error("generated read/write");
  const w = measure("world", () => createWorld(n));
  if (!getSystem(w, Movement) || !getSystem(w, Health)) throw Error("system registration");
  measure("addEntity", () => {
    for (let i = 0; i < n; i++) addEntity(w);
  });
  measure("addPosition", () => {
    for (let i = 0; i < n; i++) addComponent(w, BenchPosition, i, { x: i, y: i * 2 });
  });
  measure("addTwo", () => {
    for (let i = 0; i < n; i++) {
      addComponent(w, BenchVelocity, i, { vx: 1, vy: 2 });
      addComponent(w, BenchHealth, i, { hp: 50, maxHp: 100 });
    }
  });
  const q = measure("defineQuery", () => defineQuery([BenchPosition, BenchHealth]));
  if (measure("queryFirst", () => q(w).length) !== n) throw Error("query");
  measure("queryIterate", () => {
    let sum = 0;
    for (let k = 0; k < 100; k++) {
      const ids = q(w);
      for (let i = 0; i < ids.length; i++) sum += ids[i];
    }
    if (sum !== 50 * n * (n - 1)) throw Error("iterate");
  });
  for (const [name, check] of [
    ["queryHas", (i: number) => q.has(w, i)],
    ["hasComponent", (i: number) => hasComponent(w, BenchPosition, i)],
    ["entityExists", (i: number) => entityExists(w, i)],
  ] as const)
    measure(name, () => {
      let sum = 0;
      for (let i = 0; i < n; i++) sum += Number(check(i));
      if (sum !== n) throw Error(name);
    });
  // Prime lazy accessors before measuring reads, writes and steps.
  for (let i = 0; i < n; i++) {
    w(BenchPosition, i);
    w(BenchVelocity, i);
    w(BenchHealth, i);
  }
  measure("read", () => {
    let sum = 0;
    for (let i = 0; i < n; i++) sum += w(BenchPosition, i).x;
    if (sum !== (n * (n - 1)) / 2) throw Error("read");
  });
  measure("write", () => {
    for (let i = 0; i < n; i++) w(BenchPosition, i).x = i + 1;
  });
  measure("readWrite", () => {
    for (let k = 0; k < 100; k++) for (let i = 0; i < n; i++) w(BenchPosition, i).x++;
  });
  measure("step", () => {
    for (let k = 0; k < 100; k++) stepWorld(w);
  });
  if (w(BenchPosition, n - 1).x !== n + 200 || w(BenchHealth, n - 1).hp !== 100) throw Error("step");
  if (n <= 1000) {
    const json = measure("json", () => serializeWorld(SerialMode.JSON, w));
    if (json.entities.length !== n) throw Error("JSON");
    measure("loadJson", () => deserializeWorld(json));
  }
  const full = measure("binary", () => serializeWorld(SerialMode.BINARY, w));
  const peer = measure("loadBinary", () => deserializeWorld(full));
  const d = createDeltaSerializer(w);
  d.serialize();
  const change = () => {
    for (let i = 0; i < n; i += 10) w(BenchPosition, i).x++;
  };
  change();
  applyDelta(d.serialize(), peer);
  change();
  const patch = measure("delta", () => d.serialize());
  measure("applyDelta", () => applyDelta(patch, peer));
  if (w(BenchPosition, 0).x !== peer(BenchPosition, 0).x) throw Error("replica");
  measure("removeComponent", () => {
    for (let i = 0; i < n; i++) removeComponent(w, BenchVelocity, i);
  });
  measure("removeEntity", () => {
    for (let i = 0; i < n; i++) removeEntity(w, i);
  });
  measure("recycle", () => {
    for (let i = 0; i < n / 2; i++) addEntity(w);
  });
  if (w.entitySparseSet.dense.length !== n / 2) throw Error("recycle");
  return { full, delta: patch };
});
