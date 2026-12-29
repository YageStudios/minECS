import type { Schema } from "./Schema";
import type { Query, QueryInstance, ReadOnlyWorld, SystemTiming, World } from "./Types";
import { commitRemovals, peekQuery } from "./Query";
import { $drawing, compareNames } from "./Internal";

// Symbol used to store original runAll when timing is enabled
export const $originalRunAll = Symbol("originalRunAll");

// The world a system was registered in, and that world's resolved query object. Lets the scheduler and
// the default runAll read `query.dense` directly instead of resolving the query through the world's
// queryMap on every call. Query objects keep their identity across deserialization.
export const $boundWorld: unique symbol = Symbol("boundWorld");
export const $boundQuery: unique symbol = Symbol("boundQuery");

type Loop = (system: any, world: World, ents: number[]) => void;
const $loop: unique symbol = Symbol("loop");
const loops = new WeakMap<Function, Loop>();
let loopCount = 0;

const sharedLoop: Loop = (system, world, ents) => {
  for (let i = 0; i < ents.length; i++) system.run(world, ents[i]);
};

/**
 * The entity loop of a system class. Each class gets a compiled copy, so V8 keeps type feedback per class and
 * can inline `run`; one loop for all systems is megamorphic. Falls back to that where code generation is blocked.
 */
const loopOf = (type: Function): Loop => {
  let loop = loops.get(type);
  if (loop === undefined) {
    try {
      // The number makes the source unique: V8 shares feedback between functions with equal source.
      loop = new Function(
        "system",
        "world",
        "ents",
        `/* ${++loopCount} */ for (let i = 0; i < ents.length; i++) system.run(world, ents[i]);`,
      ) as Loop;
    } catch {
      loop = sharedLoop;
    }
    loops.set(type, loop);
  }
  return loop;
};
/** Entities matched by a system's query, with pending removals committed (same as `system.query(world)`). */
export const systemEntities = (system: SystemImpl<any>, world: World): number[] => {
  if ((world as any)[$drawing]) return peekSystemEntities(system, world);
  const q = system[$boundQuery];
  if (q !== null && system[$boundWorld] === world) {
    if (world.dirtyQueries.size) commitRemovals(world);
    return q.dense;
  }
  return system.query(world);
};

/** The system's entities without committing removals. May be the query's own list. */
export const peekSystemEntities = (system: SystemImpl<any>, world: World): number[] => {
  const q = system[$boundQuery];
  if (q !== null && system[$boundWorld] === world) {
    return world.dirtyQueries.has(q) ? peekQuery(world, q) : q.dense;
  }
  return system.query.peek(world);
};

/** Runs `fn` with read-only queries on or off. */
export const withDrawing = (world: World, drawing: boolean, fn: () => void) => {
  const previous = (world as any)[$drawing];
  (world as any)[$drawing] = drawing;
  try {
    fn();
  } finally {
    (world as any)[$drawing] = previous;
  }
};

export function System(categoryOrSchema: number | typeof Schema, ...schemas: (typeof Schema)[]) {
  return function (cls: typeof SystemImpl<any> | typeof DrawSystemImpl<any>) {
    if (typeof categoryOrSchema === "number") {
      cls.category = categoryOrSchema;
      defineSystem(schemas, cls);
    } else {
      defineSystem([categoryOrSchema, ...schemas], cls);
    }
  };
}

export class SystemImpl<T extends World = World> {
  static depth: number = 0;
  static category: number = 0;
  static queryKey: string = "";
  static frameMod: number = 1;
  static frameModOffset: number = 0;
  /** Run every step even when the system's query matches no entities (e.g. world-level systems). */
  static runEmpty: boolean = false;

  query: QueryInstance<T>;
  timing: SystemTiming | null = null;
  [$boundWorld]: World | null = null;
  [$boundQuery]: Query | null = null;
  [$loop]: Loop | null = null;

  constructor(query: QueryInstance<T>) {
    this.query = query;
  }

  init?(world: T, eid: number): void;
  cleanup?(world: T, eid: number): void;
  destroy?(world: T): void;

  run?(world: T, eid: number): void;

  runAll(world: T): void {
    if (this.run) {
      const ents = systemEntities(this, world);
      (this[$loop] ??= loopOf(this.constructor))(this, world, ents);
    }
  }
}

export class DrawSystemImpl<T extends ReadOnlyWorld = ReadOnlyWorld> extends SystemImpl<T> {
  runAll(world: T): void {
    withDrawing(world, true, () => super.runAll(world));
  }
}

const isDrawSystem = (system: typeof SystemImpl | typeof DrawSystemImpl): system is typeof DrawSystemImpl => {
  return system.prototype instanceof DrawSystemImpl;
};

const systems = new Map<string, [(typeof SystemImpl)[], (typeof Schema)[]]>();

export const systemRunList: [typeof SystemImpl, (typeof Schema)[]][] = [];
export const drawSystemRunList: [typeof DrawSystemImpl, (typeof Schema)[]][] = [];
export const systemManualList: [typeof SystemImpl, (typeof Schema)[]][] = [];

export const defineSystem = (components: (typeof Schema)[], system: typeof SystemImpl | typeof DrawSystemImpl) => {
  const key = components
    .map(({ type }) => type)
    .sort()
    .join("|");

  if (systems.has(key)) {
    const [currentSystems] = systems.get(key)!;
    systems.set(key, [[...currentSystems, system as typeof SystemImpl], components]);
  } else {
    systems.set(key, [[system as typeof SystemImpl], components]);
  }
  system.queryKey = key;

  systemRunList.length = 0;
  const sortedSystems = (
    Array.from(systems.entries())
      .map(([key, [systems, components]]) => {
        return systems.map((system) => [
          key,
          (system as typeof DrawSystemImpl | typeof SystemImpl).depth ?? 0,
          [system, components],
        ]);
      })
      .flat(1) as [string, number, [typeof SystemImpl | typeof DrawSystemImpl, (typeof Schema)[]]][]
  ).sort((a, b) => {
    if (a[1] < b[1]) return -1;
    if (a[1] > b[1]) return 1;
    return compareNames(a[0], b[0]);
  });
  systemManualList.length = 0;
  drawSystemRunList.length = 0;
  systemRunList.length = 0;

  sortedSystems.forEach(([, depth, [system, components]]) => {
    if (depth < 0) {
      systemManualList.push([system, components]);
    } else if (isDrawSystem(system)) {
      drawSystemRunList.push([system, components]);
    } else {
      systemRunList.push([system, components]);
    }
  });
};
