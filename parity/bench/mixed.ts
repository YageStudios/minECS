import { BenchPosition, BenchVelocity, BenchHealth, BenchDeltaVector } from "./components";
import {
  createWorld,
  addEntity,
  addComponent,
  removeEntity,
  stepWorld,
  serializeWorld,
  deserializeWorld,
  applyDelta,
  createDeltaSerializer,
  SerialMode,
} from "../../src";
import { n, sample, measure } from "./measure";

sample(() => {
  const game = createWorld(20000);
  for (let i = 0; i < 5000; i++) {
    const eid = addEntity(game);
    addComponent(game, BenchPosition, eid, { x: i, y: i });
    addComponent(game, BenchVelocity, eid, { vx: 1, vy: 1 });
    addComponent(game, BenchHealth, eid, { hp: 100, maxHp: 100 });
  }
  const spawned: number[] = [];
  measure("spawnDespawnStep", () => {
    for (let frame = 0; frame < 100; frame++) {
      for (let j = 0; j < 50; j++) {
        const eid = addEntity(game);
        addComponent(game, BenchPosition, eid, { x: frame, y: j });
        addComponent(game, BenchVelocity, eid, { vx: 1, vy: -1 });
        spawned.push(eid);
      }
      for (let j = 0; j < 30; j++) {
        const eid = spawned.shift();
        if (eid === undefined) throw Error("spawn queue empty");
        removeEntity(game, eid);
      }
      stepWorld(game);
    }
  });
  if (game.entitySparseSet.dense.length !== 7000 || game(BenchPosition, 0).x !== 100) throw Error("mixed");

  const w = createWorld(2 * n);
  for (let i = 0; i < n; i++) {
    const e = addEntity(w);
    addComponent(w, BenchPosition, e, { x: i, y: i * 2 });
    addComponent(w, BenchVelocity, e, { vx: 1, vy: -1 });
    addComponent(w, BenchDeltaVector, e, { samples: Float32Array.from({ length: 8 }, (_, j) => i + j) });
  }
  const full = measure("vectorBinary", () => serializeWorld(SerialMode.BINARY, w));
  const peer = measure("vectorLoad", () => deserializeWorld(full, createWorld(5000)));
  const d = createDeltaSerializer(w);
  d.serialize();
  const delta = measure("vectorChangeSend", () => {
    for (let e = 0; e < n; e += 10) w(BenchDeltaVector, e).samples[(e + 1) % 8]++;
    return d.serialize();
  });
  measure("vectorApply", () => applyDelta(delta, peer));
  if (peer(BenchDeltaVector, 0).samples[1] !== 2 || delta.byteLength >= full.byteLength) throw Error("vector");
  return { full, delta };
});
