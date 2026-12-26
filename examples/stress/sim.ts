// The simulation. Every peer runs all of it and must get the same result, so it only uses the state of the
// world, the commands of the tick, and + - * / and sqrt.
import {
  addComponent,
  addEntity,
  Component,
  type ReadOnlyWorld,
  Schema,
  System,
  SystemImpl,
  type,
  type World,
} from "minecs";

export type Config = { units: number; worlds: number; workers: boolean };

/** What one player did in one tick. The camera moves by whole steps, so it adds up the same everywhere. */
export type Command = { dx: number; dy: number; zoom: number; call: [number, number] | null };

export const PLAYERS = 2;
export const TICK_MS = 1000 / 30;
export const CELL = 32;
export const ZOOMS = [0.75, 1, 1.5, 2, 3, 4, 6, 8, 12];
const SPACING = 3;
const SPEED = 0.9;
const CALL_RADIUS = 260;

export const mapSizeOf = ({ units }: Config) => Math.ceil((Math.sqrt(units) * SPACING) / CELL) * CELL;
export const unitsPerWorld = ({ units, worlds }: Config) => Math.ceil(units / worlds);

@Component("Unit")
export class Unit extends Schema {
  @type("float32") x: number;
  @type("float32") y: number;
  @type("float32") vx: number;
  @type("float32") vy: number;
  @type("float32") goalX: number;
  @type("float32") goalY: number;
  @type("uint8") team: number;
}

@Component("Player")
export class Player extends Schema {
  @type("number") x: number;
  @type("number") y: number;
  @type("uint8") zoom: number;
  @type("boolean") active: boolean;
}

/** Every so many units one has a name, and orders that change while it runs. */
export const LEADER_EVERY = 400;
export type Order = { kind: "roams" | "called"; to: [number, number]; trips: number };

@Component("Leader")
export class Leader extends Schema {
  @type("string") name: string;
  @type("object") order: Order;
}

export type UnitColumns = {
  x: Float32Array;
  y: Float32Array;
  vx: Float32Array;
  vy: Float32Array;
  goalX: Float32Array;
  goalY: Float32Array;
  team: Uint8Array;
};

/** The columns themselves: an object per unit would cost more memory than the units. */
export const unitColumns = (world: ReadOnlyWorld) => (world as World)(Unit).store as unknown as UnitColumns;

/**
 * Which units are in which cell of the map, so drawing does not look at all of them. Derived from the world every
 * tick and never sent. The worker fills one half while the page reads the other.
 */
export type Grid = {
  side: number;
  /** [0] the half to read. */
  front: Int32Array;
  /** [0] ticks done × (units + 1) + units moved in the running tick, [1] milliseconds per tick. */
  progress: Float64Array;
  /** Per half: where each cell starts in `ids`. */
  starts: Uint32Array[];
  ids: Uint32Array[];
};

export const gridBytes = (config: Config) => {
  const side = mapSizeOf(config) / CELL;
  return 24 + 2 * 4 * (side * side + 1) + 2 * 4 * unitsPerWorld(config);
};

export const openGrid = (buffer: ArrayBufferLike, config: Config): Grid => {
  const side = mapSizeOf(config) / CELL;
  const cells = side * side + 1;
  const units = unitsPerWorld(config);
  const half = (i: number) => 24 + i * 4 * (cells + units);
  return {
    side,
    progress: new Float64Array(buffer, 0, 2),
    front: new Int32Array(buffer, 16, 1),
    starts: [0, 1].map((i) => new Uint32Array(buffer, half(i), cells)),
    ids: [0, 1].map((i) => new Uint32Array(buffer, half(i) + cells * 4, units)),
  };
};

export type Context = {
  config: Config;
  grid: Grid;
  map: number;
  /** Commands of the coming tick by player, null for a player who is not there. */
  commands: (Command | null)[];
  cellOf: Uint32Array;
  started: number;
  /** Called after every tick. */
  stepped: (() => void) | null;
};

const contexts = new WeakMap<object, Context>();

export const setContext = (world: World, config: Config, buffer: ArrayBufferLike) => {
  const context: Context = {
    config,
    grid: openGrid(buffer, config),
    map: mapSizeOf(config),
    commands: [],
    cellOf: new Uint32Array(unitsPerWorld(config)),
    started: 0,
    stepped: null,
  };
  contexts.set(world, context);
  return context;
};
const contextOf = (world: World) => contexts.get(world)!;

/** 0 up to 1, the same for the same numbers on every machine. */
const chance = (a: number, b: number) => {
  let h = Math.imul(a ^ 0x9e3779b9, 0x85ebca6b) ^ Math.imul(b + 0x7f4a7c15, 0xc2b2ae35);
  h = Math.imul(h ^ (h >>> 15), 0x2c1b3c6d);
  h = Math.imul(h ^ (h >>> 13), 0x297a2d39);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
};

const clamp = (value: number, max: number) => (value < 0 ? 0 : value > max ? max : value);

export const moveCamera = (camera: { x: number; y: number; zoom: number }, command: Command, map: number) => {
  camera.x = clamp(camera.x + command.dx, map);
  camera.y = clamp(camera.y + command.dy, map);
  camera.zoom = clamp(camera.zoom + command.zoom, ZOOMS.length - 1);
};

const NAMES = ["Ada", "Bram", "Cleo", "Dov", "Edda", "Finn", "Gita", "Hugo", "Inés", "Jun", "Kaya", "Łukasz"];

/** The players come first, so entity `PLAYERS + n` is unit n. */
export const spawn = (world: World, config: Config, seed: number) => {
  const map = mapSizeOf(config);
  for (let i = 0; i < PLAYERS; i++) {
    addComponent(world, Player, addEntity(world), { x: map * (0.4 + 0.2 * i), y: map / 2, zoom: 3, active: false });
  }
  const units = unitsPerWorld(config);
  for (let i = 0; i < units; i++) addComponent(world, Unit, addEntity(world));
  const { x, y, goalX, goalY, team } = unitColumns(world);
  for (let i = 0; i < units; i++) {
    const eid = PLAYERS + i;
    x[eid] = chance(eid, seed) * map;
    y[eid] = chance(eid, seed + 1) * map;
    goalX[eid] = x[eid];
    goalY[eid] = y[eid];
    team[eid] = eid % 2;
  }
  for (let eid = PLAYERS; eid < PLAYERS + units; eid += LEADER_EVERY + 1) {
    const name = `${NAMES[Math.floor(chance(eid, seed + 2) * NAMES.length)]} ${eid}`;
    addComponent(world, Leader, eid, { name, order: { kind: "roams", to: [goalX[eid], goalY[eid]], trips: 0 } });
  }
};

/** Only measures. The clock must never reach the state of the world. */
@System(Player)
export class StartSystem extends SystemImpl {
  static depth = 0;

  runAll(world: World) {
    contextOf(world).started = performance.now();
  }
}

@System(Player)
export class EndSystem extends SystemImpl {
  static depth = 9;

  runAll(world: World) {
    const { grid, started, stepped } = contextOf(world);
    const ms = performance.now() - started;
    grid.progress[1] = grid.progress[1] ? grid.progress[1] * 0.9 + ms * 0.1 : ms;
    stepped?.();
  }
}

@System(Player)
export class PlayerSystem extends SystemImpl {
  static depth = 1;

  run = (world: World, eid: number) => {
    const { commands, map } = contextOf(world);
    const player = world(Player, eid);
    const command = commands[eid];
    player.active = !!command;
    if (command) moveCamera(player, command, map);
  };
}

/** Sorts the units by cell. */
@System(Unit)
export class GridSystem extends SystemImpl {
  static depth = 2;

  runAll(world: World) {
    const { grid, cellOf } = contextOf(world);
    const { side } = grid;
    const { x, y } = unitColumns(world);
    const back = 1 - Atomics.load(grid.front, 0);
    const starts = grid.starts[back];
    const ids = grid.ids[back];
    const count = cellOf.length;
    const last = side - 1;
    starts.fill(0);
    for (let i = 0; i < count; i++) {
      const cx = (x[i + PLAYERS] / CELL) | 0;
      const cy = (y[i + PLAYERS] / CELL) | 0;
      const cell = (cy > last ? last : cy) * side + (cx > last ? last : cx);
      cellOf[i] = cell;
      starts[cell]++;
    }
    let end = 0;
    for (let cell = 0; cell < starts.length; cell++) starts[cell] = end += starts[cell];
    // Backwards, which leaves every entry of `starts` at the start of its cell.
    for (let i = count - 1; i >= 0; i--) ids[--starts[cellOf[i]]] = i + PLAYERS;
    Atomics.store(grid.front, 0, back);
  }
}

/** Units run to where a player calls their team. */
@System(Unit)
export class CallSystem extends SystemImpl {
  static depth = 3;

  runAll(world: World) {
    const { commands, cellOf, map } = contextOf(world);
    const { x, y, goalX, goalY, team } = unitColumns(world);
    commands.forEach((command, player) => {
      if (!command?.call) return;
      const [callX, callY] = command.call;
      for (let eid = PLAYERS; eid < PLAYERS + cellOf.length; eid++) {
        if (team[eid] !== player) continue;
        const dx = x[eid] - callX;
        const dy = y[eid] - callY;
        if (dx * dx + dy * dy > CALL_RADIUS * CALL_RADIUS) continue;
        goalX[eid] = clamp(callX + (chance(eid, world.frame) - 0.5) * 60, map);
        goalY[eid] = clamp(callY + (chance(eid, world.frame + 1) - 0.5) * 60, map);
      }
    });
  }
}

/** Every unit steers to its goal and away from crowded cells, and picks a new goal when it arrives. */
@System(Unit)
export class MoveSystem extends SystemImpl {
  static depth = 4;

  runAll(world: World) {
    const { grid, cellOf, map } = contextOf(world);
    const { side, progress } = grid;
    const starts = grid.starts[Atomics.load(grid.front, 0)];
    const { x, y, vx, vy, goalX, goalY } = unitColumns(world);
    const { frame } = world;
    const count = cellOf.length;
    const base = (frame - 1) * (count + 1);
    const last = side - 1;
    const push = (0.5 * side * side) / count;
    const range = map < 1600 ? map / 2 : 800;
    const size = (cell: number) => starts[cell + 1] - starts[cell];

    for (let i = 0; i < count; i++) {
      // Tells the page which units already moved, see UnitDraw.
      if ((i & 4095) === 0) progress[0] = base + i;
      const eid = i + PLAYERS;
      const cell = cellOf[i];
      const column = cell % side;
      const crowdX = (column > 0 ? size(cell - 1) : size(cell)) - (column < last ? size(cell + 1) : size(cell));
      const crowdY =
        (cell >= side ? size(cell - side) : size(cell)) - (cell < side * last ? size(cell + side) : size(cell));

      const px = x[eid];
      const py = y[eid];
      const dx = goalX[eid] - px;
      const dy = goalY[eid] - py;
      const distance = Math.sqrt(dx * dx + dy * dy);
      if (distance < 24) {
        goalX[eid] = clamp(px + (chance(eid, frame) - 0.5) * range, map);
        goalY[eid] = clamp(py + (chance(eid, frame + 1) - 0.5) * range, map);
      }
      const speed = SPEED / (distance + 1);
      const nextX = clamp(px + vx[eid] * 0.9 + (dx * speed + crowdX * push) * 0.1, map);
      const nextY = clamp(py + vy[eid] * 0.9 + (dy * speed + crowdY * push) * 0.1, map);
      vx[eid] = nextX - px;
      vy[eid] = nextY - py;
      x[eid] = nextX;
      y[eid] = nextY;
    }
    progress[0] = frame * (count + 1);
  }
}

/** Leaders note where they go. */
@System(Leader, Unit)
export class LeaderSystem extends SystemImpl {
  static depth = 5;

  run = (world: World, eid: number) => {
    const { goalX, goalY, team } = unitColumns(world);
    // Read from the column, since asking for the object says that it may change
    const { to } = (world(Leader).store as unknown as { order: Order[] }).order[eid];
    if (to[0] === goalX[eid] && to[1] === goalY[eid]) return;
    const { order } = world(Leader, eid) as Leader;
    order.kind = contextOf(world).commands[team[eid]]?.call ? "called" : "roams";
    order.to = [goalX[eid], goalY[eid]];
    order.trips++;
  };
}

/** A number that differs when any bit of any unit or player differs. */
export const checksum = (world: World) => {
  const { x, y, vx, vy, goalX, goalY } = unitColumns(world);
  let hash = world.frame | 0;
  const end = PLAYERS + contextOf(world).cellOf.length;
  for (const column of [x, y, vx, vy, goalX, goalY]) {
    const bits = new Uint32Array(column.buffer, column.byteOffset, column.length);
    for (let eid = PLAYERS; eid < end; eid++) hash = (Math.imul(hash, 31) + bits[eid]) | 0;
  }
  for (let eid = 0; eid < PLAYERS; eid++) {
    const { x, y, zoom, active } = world(Player, eid);
    for (const value of [x, y, zoom, active ? 1 : 0]) hash = (Math.imul(hash, 31) + (value | 0)) | 0;
  }
  const { order } = world(Leader).store as unknown as { order: Order[] };
  for (let eid = PLAYERS; eid < end; eid += LEADER_EVERY + 1) {
    hash = (Math.imul(hash, 31) + order[eid].trips * 2 + (order[eid].kind === "called" ? 1 : 0)) | 0;
  }
  return hash >>> 0;
};
