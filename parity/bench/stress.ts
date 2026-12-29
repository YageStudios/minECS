// This is the benchmark-stress.test.ts pattern with both packets retained for exchange.
import {
  addComponent,
  addEntity,
  applyDelta,
  Component,
  createDeltaSerializer,
  createWorld,
  defaultValue,
  defineQuery,
  deleteWorld,
  deserializeWorld,
  getSystem,
  removeEntity,
  Schema,
  SerialMode,
  serializeWorld,
  stepWorld,
  System,
  SystemImpl,
  type,
  type World,
} from "../../src";

@Component()
class StressPos extends Schema {
  @type("number") x: number;
  @type("number") y: number;
}

@Component()
class StressVel extends Schema {
  @type("float32") @defaultValue(1) vx: number;
  @type("float32") @defaultValue(-1) vy: number;
}

@Component()
class StressName extends Schema {
  @type("string") name: string;
}

@Component()
class StressTag extends Schema {}

@System(StressPos, StressVel)
class StressMove extends SystemImpl {
  run = (w: World, e: number) => {
    const p = w(StressPos, e);
    const v = w(StressVel, e);
    p.x += v.vx;
    p.y += v.vy;
  };
}

export function produce(n: number) {
  const moving = defineQuery([StressPos, StressVel]);
  const world = createWorld(n);
  if (!getSystem(world, StressMove)) throw Error("Missing movement system");
  for (let i = 0; i < n; i++) {
    const eid = addEntity(world);
    addComponent(world, StressPos, eid, { x: i, y: -i });
    if (i % 2) addComponent(world, StressVel, eid);
    if (i % 7 === 0) addComponent(world, StressTag, eid);
    if (i % 1000 === 0) addComponent(world, StressName, eid, { name: "e" + i });
  }
  if (moving(world).length !== Math.floor(n / 2)) throw Error("Wrong movement query size");
  for (let i = 0; i < 6; i++) stepWorld(world);
  const stream = createDeltaSerializer(world);
  const full = stream.serialize();
  for (let i = 0; i < 1000; i++) removeEntity(world, i * 3);
  stepWorld(world);
  const delta = stream.serialize();
  const final = serializeWorld(SerialMode.BINARY, world);
  deleteWorld(world);
  return { full, delta, final };
}

export function receive(full: Uint8Array, delta: Uint8Array, n: number) {
  const peer = deserializeWorld(full);
  applyDelta(delta, peer);
  if (peer.entitySparseSet.dense.length !== n - 1000 || peer.frame !== 7) throw Error("Invalid replica state");
  const final = serializeWorld(SerialMode.BINARY, peer);
  deleteWorld(peer);
  return final;
}
