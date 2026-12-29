import { benchmark350Components as components } from "../../test/helpers/benchmark350Components";
import {
  addComponent,
  addEntity,
  createWorld,
  serializeWorld,
  deserializeWorld,
  createDeltaSerializer,
  applyDelta,
  SerialMode,
} from "../../src";
import { componentList } from "../../src/Component";
import { measure, n, sample } from "./measure";
const group = (prefix: string) => components.filter((c) => c.type.startsWith(prefix + "_"));
const [two, five, mixed, tag, scalar, array, hybrid, meta, heavy] = [
  "Num2",
  "Num5",
  "Mixed",
  "Tag",
  "TypedScalar",
  "TypedArray",
  "TypedHybrid",
  "Meta",
  "Heavy",
].map(group);

sample(() => {
  if (n !== 800) {
    const w = measure("world350", () => createWorld(n));
    if (w.componentMap.size !== 350) throw Error("component count");
    if (n === 1000) {
      const populated = measure("populate350", () => {
        const world = createWorld(5000);
        for (let i = 0; i < 1000; i++) {
          const eid = addEntity(world);
          addComponent(world, components[0], eid);
          addComponent(world, components[1], eid);
          addComponent(world, components[100], eid);
        }
        return world;
      });
      if (populated.entitySparseSet.dense.length !== 1000) throw Error("populate");
      const tags = [];
      const typed = [];
      const mixedStores = [];
      for (const schema of componentList) {
        const fields = Object.keys(schema.schema?.properties ?? {}).filter((key) => key !== "type");
        if (!fields.length) tags.push(schema);
        else if (fields.every((key) => schema.primativesSchema?.[key])) typed.push(schema);
        else mixedStores.push(schema);
      }
      for (const [name, schemas, expected] of [
        ["tagStores", tags, 50],
        ["typedStores", typed, 220],
        ["mixedStores", mixedStores, 80],
      ] as const) {
        const stores = measure(name, () => schemas.map((schema) => schema.createStore(n)));
        if (stores.length !== expected || stores.some((store) => !store)) throw Error(name);
      }
    }
    return { full: new ArrayBuffer(0), delta: new ArrayBuffer(0) };
  }
  const w = createWorld(3 * n);
  for (let i = 0; i < n; i++) {
    const e = addEntity(w);
    addComponent(w, two[i % 100], e, { a: i, b: 2 * i });
    addComponent(w, five[i % 60], e, { v1: i, v2: i + 1, v3: i + 2, v4: i + 3 });
    addComponent(w, mixed[i % 40], e, { name: "ent_" + i, val: 3 * i, active: i % 2 === 0 });
    addComponent(w, tag[i % 50], e);
    addComponent(w, scalar[i % 10], e, { x: i % 127, y: (2 * i) % 127 });
    addComponent(w, array[i % 10], e, { values: Array.from({ length: 8 }, (_, j) => i + j) });
    addComponent(w, hybrid[i % 10], e, { value: i, history: Array.from({ length: 4 }, (_, j) => i + j) });
    addComponent(w, meta[i % 40], e, { id: i, label: "label_" + i });
    addComponent(w, heavy[i % 30], e);
  }
  const full = measure("binary350", () => serializeWorld(SerialMode.BINARY, w));
  const peer = measure("load350", () => deserializeWorld(full));
  const d = createDeltaSerializer(w);
  d.serialize();
  const mutate = (tick: number) => {
    for (let i = 0; i < n; i += 2) (w(array[i % 10], i) as any).values[(2 * i + tick) % 8]++;
  };
  mutate(0);
  applyDelta(d.serialize(), peer);
  mutate(1);
  const patch = measure("delta350", () => d.serialize());
  measure("apply350", () => applyDelta(patch, peer));
  if ((peer(array[0], 0) as any).values[1] !== 2) throw Error("delta");
  return { full, delta: patch };
});
