import { afterEach, describe, expect, test, vi } from "vitest";
import {
  addComponent,
  addEntity,
  Component,
  createWorld,
  defaultValue,
  removeEntity,
  Schema,
  stepWorld,
  System,
  SystemImpl,
  type,
  type World,
} from "../../src";

@Component()
class SyA extends Schema {
  @type("number")
  @defaultValue(0)
  n!: number;
}

let hook: ((system: SystemImpl, world: World, eid: number) => void) | null = null;
let log: string[] = [];

@System(SyA)
class SyFirstCompiled extends SystemImpl {
  run(world: World, eid: number) {
    log.push(`first ${eid}`);
    hook?.(this, world, eid);
  }
}

@System(SyA)
class SySecondCompiled extends SyFirstCompiled {
  run = (_: World, eid: number) => {
    log.push(`second ${eid}`);
  };
}

// The loop is kept per class, so these must not run before code generation is blocked.
@System(SyA)
class SyFirstBlocked extends SystemImpl {
  run(world: World, eid: number) {
    log.push(`first ${eid}`);
    hook?.(this, world, eid);
  }
}

@System(SyA)
class SySecondBlocked extends SyFirstBlocked {
  run = (_: World, eid: number) => {
    log.push(`second ${eid}`);
  };
}

const setup = (count: number, systems: (typeof SystemImpl<any>)[]) => {
  const world = createWorld(20, { components: [SyA], systems });
  for (let i = 0; i < count; i++) addComponent(world, SyA, addEntity(world));
  log = [];
  return world;
};

const both = ["compiled", "code generation blocked"] as const;

describe.each(both)("the entity loop (%s)", (mode) => {
  const blocked = mode !== "compiled";
  const systems = blocked ? [SyFirstBlocked, SySecondBlocked] : [SyFirstCompiled, SySecondCompiled];
  const refused = vi.fn(function () {
    throw new EvalError("blocked");
  });
  const setupMode = () => {
    if (blocked) vi.stubGlobal("Function", refused);
  };
  afterEach(() => {
    vi.unstubAllGlobals();
    hook = null;
  });

  test("every entity in order, one system after the other", () => {
    const world = setup(3, systems);
    setupMode();
    stepWorld(world);
    expect(log).toEqual(["first 0", "first 1", "first 2", "second 0", "second 1", "second 2"]);
    expect(refused).toHaveBeenCalledTimes(blocked ? 2 : 0);
  });

  test("entities added while it runs are visited in the same step", () => {
    const world = setup(2, systems);
    setupMode();
    hook = (_, w, eid) => {
      if (eid < 2) addComponent(w, SyA, addEntity(w));
    };
    stepWorld(world);
    expect(log.slice(0, 4)).toEqual(["first 0", "first 1", "first 2", "first 3"]);
  });

  test("entities removed while it runs are still visited", () => {
    const world = setup(3, systems);
    setupMode();
    hook = (_, w, eid) => {
      if (eid === 0) removeEntity(w, 2);
    };
    stepWorld(world);
    expect(log.filter((l) => l.startsWith("first"))).toEqual(["first 0", "first 1", "first 2"]);
  });

  test("run replaced while it runs is used from the next entity on", () => {
    const world = setup(3, systems);
    setupMode();
    hook = (system) => {
      system.run = (_, eid) => log.push(`replaced ${eid}`);
    };
    stepWorld(world);
    expect(log.slice(0, 3)).toEqual(["first 0", "replaced 1", "replaced 2"]);
  });

  test("an error in run stops the step", () => {
    const world = setup(3, systems);
    setupMode();
    hook = (_, __, eid) => {
      if (eid === 1) throw new Error("stop");
    };
    expect(() => stepWorld(world)).toThrow("stop");
    expect(log).toEqual(["first 0", "first 1"]);
  });
});
