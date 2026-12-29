import { Schema, Component, System, SystemImpl, type, defaultValue } from "../../src";
import type { World } from "../../src";
@Component()
export class BenchPosition extends Schema {
  @type("number") @defaultValue(0) x: number;
  @type("number") @defaultValue(0) y: number;
}
@Component()
export class BenchVelocity extends Schema {
  @type("number") @defaultValue(0) vx: number;
  @type("number") @defaultValue(0) vy: number;
}
@Component()
export class BenchHealth extends Schema {
  @type("number") @defaultValue(100) hp: number;
  @type("number") @defaultValue(100) maxHp: number;
}
@Component()
export class BenchTag extends Schema {}
@Component()
export class BenchData extends Schema {
  @type("string") @defaultValue("") name: string;
  @type("number") @defaultValue(0) score: number;
  @type("boolean") @defaultValue(false) active: boolean;
}
@Component()
export class BenchDeltaVector extends Schema {
  @type(["float32", 8]) samples: Float32Array;
}
@System(BenchPosition, BenchVelocity)
export class Movement extends SystemImpl {
  run = (w: World, e: number) => {
    w(BenchPosition, e).x += w(BenchVelocity, e).vx;
    w(BenchPosition, e).y += w(BenchVelocity, e).vy;
  };
}
@System(BenchHealth)
export class Health extends SystemImpl {
  static depth = 1;
  run = (w: World, e: number) => {
    const hp = w(BenchHealth, e).hp;
    if (hp < w(BenchHealth, e).maxHp) w(BenchHealth, e).hp = hp + 1;
  };
}
