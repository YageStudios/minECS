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
import {
  CELL,
  currentPicture,
  freeFrame,
  openPictures,
  openScreen,
  pictureBytes,
  type Pictures,
  type Screen,
  screenBytes,
  showFrame,
  startPicture,
} from "./screen";
import {
  drawWater,
  fillWater,
  findSprings,
  openWater,
  placeOf,
  stepWater,
  type Water,
  waterBytes,
  waterCells,
  type WaterColumns,
  waterSide,
} from "./water";

export type Mode = "water" | "units";
export type Config = { mode: Mode; /** Units or cells of water. */ units: number; worlds: number; workers: boolean };

/** What one player did in one tick. The camera moves by whole steps, so it adds up the same everywhere. */
export type Command = { dx: number; dy: number; zoom: number; call: [number, number] | null };

export const PLAYERS = 2;
export const TICK_MS = 1000 / 30;
export const ZOOMS = [0.25, 0.35, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8, 12];
const SPACING = 3;
const SPEED = 0.9;
const CALL_RADIUS = 260;

/** With the copies each world of the water has of its neighbours' cells. */
export const unitsPerWorld = ({ mode, units, worlds }: Config) =>
  mode === "water" ? waterCells(waterSide(units), worlds) : Math.ceil(units / worlds);
export const mapSizeOf = (config: Config) =>
  config.mode === "water" ? waterSide(config.units) : Math.ceil((Math.sqrt(config.units) * SPACING) / CELL) * CELL;

/** Points a world can show at a time. */
const pointsPerWorld = (config: Config) =>
  config.mode === "water" ? 0 : Math.min(unitsPerWorld(config), Math.ceil(3e6 / config.worlds));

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

/** A place on the map, see water.ts. */
@Component("Cell")
export class Cell extends Schema {
  @type("float32") ground: number;
  @type("float32") depth: number;
  @type("float32") flowX: number;
  @type("float32") flowY: number;
}

export const waterColumns = (world: ReadOnlyWorld) => (world as World)(Cell).store as unknown as WaterColumns;

export const componentsOf = ({ mode }: Config) => (mode === "water" ? [Player, Cell] : [Player, Unit, Leader]);
export const worldSize = (config: Config) => PLAYERS + unitsPerWorld(config);

export const screenOf = (config: Config, buffer?: ArrayBufferLike) => {
  const map = mapSizeOf(config);
  const points = pointsPerWorld(config);
  return openScreen(buffer ?? new SharedArrayBuffer(screenBytes(map, points)), map, points);
};

/** Where the workers of the water work together, and what they show the page. */
export const tankOf = ({ mode, units, worlds }: Config) => {
  const side = waterSide(units);
  return mode === "water" ? new SharedArrayBuffer(waterBytes(side, worlds) + pictureBytes(side)) : null;
};
export const picturesOf = ({ units, worlds }: Config, tank: ArrayBufferLike) =>
  openPictures(tank, waterBytes(waterSide(units), worlds), waterSide(units));

export type Context = {
  config: Config;
  screen: Screen;
  water: Water | null;
  pictures: Pictures | null;
  map: number;
  /** Units in this world. */
  count: number;
  /** Commands of the coming tick by player, null for a player who is not there. */
  commands: (Command | null)[];
  cellOf: Uint32Array;
  counts: Uint32Array;
  /** How much each cell pushes its units, from how full the cells around it are. */
  crowdX: Float32Array;
  crowdY: Float32Array;
  started: number;
  /** Called after every tick. */
  stepped: (() => void) | null;
};

const contexts = new WeakMap<object, Context>();

export const setContext = (
  world: World,
  config: Config,
  index: number,
  memory: ArrayBufferLike,
  tank: ArrayBufferLike | null,
) => {
  const screen = screenOf(config, memory);
  const count = unitsPerWorld(config);
  const cells = screen.cells.length;
  const water = tank && openWater(tank, mapSizeOf(config), config.worlds, index, PLAYERS);
  if (water) findSprings(water, chance);
  const context: Context = {
    config,
    screen,
    water,
    pictures: tank && picturesOf(config, tank),
    map: mapSizeOf(config),
    count,
    commands: [],
    cellOf: new Uint32Array(tank ? 0 : count),
    counts: new Uint32Array(cells),
    crowdX: new Float32Array(cells),
    crowdY: new Float32Array(cells),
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
  const water = config.mode === "water";
  for (let i = 0; i < PLAYERS; i++) {
    const x = map * (water ? 0.5 : 0.4 + 0.2 * i);
    addComponent(world, Player, addEntity(world), { x, y: map / 2, zoom: water ? 4 : 6, active: false });
  }
  const units = unitsPerWorld(config);
  if (water) {
    for (let i = 0; i < units; i++) addComponent(world, Cell, addEntity(world));
    return fillWater(contextOf(world).water!, waterColumns(world), chance);
  }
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
    const { screen, started, stepped } = contextOf(world);
    const ms = performance.now() - started;
    const { progress } = screen;
    progress[1] = progress[1] ? progress[1] * 0.9 + ms * 0.1 : ms;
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

/** Counts the units per cell. */
@System(Unit)
export class GridSystem extends SystemImpl {
  static depth = 2;

  runAll(world: World) {
    const { screen, cellOf, counts, crowdX, crowdY, count } = contextOf(world);
    const { side } = screen;
    const { x, y } = unitColumns(world);
    const last = side - 1;
    counts.fill(0);
    for (let i = 0; i < count; i++) {
      const cx = (x[i + PLAYERS] * (1 / CELL)) | 0;
      const cy = (y[i + PLAYERS] * (1 / CELL)) | 0;
      const cell = (cy > last ? last : cy) * side + (cx > last ? last : cx);
      cellOf[i] = cell;
      counts[cell]++;
    }
    const push = (0.05 * side * side) / count;
    for (let cell = 0; cell < counts.length; cell++) {
      const column = cell % side;
      const here = counts[cell];
      crowdX[cell] = ((column > 0 ? counts[cell - 1] : here) - (column < last ? counts[cell + 1] : here)) * push;
      crowdY[cell] =
        ((cell >= side ? counts[cell - side] : here) - (cell < side * last ? counts[cell + side] : here)) * push;
    }
    screen.cells.set(counts);
  }
}

/** Units run to where a player calls their team. */
@System(Unit)
export class CallSystem extends SystemImpl {
  static depth = 3;

  runAll(world: World) {
    const { commands, count, map } = contextOf(world);
    const { x, y, goalX, goalY, team } = unitColumns(world);
    commands.forEach((command, player) => {
      if (!command?.call) return;
      const [callX, callY] = command.call;
      for (let eid = PLAYERS; eid < PLAYERS + count; eid++) {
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
    const { screen, cellOf, crowdX, crowdY, map, count } = contextOf(world);
    const { side, progress, view } = screen;
    const { x, y, vx, vy, goalX, goalY, team } = unitColumns(world);
    const { frame } = world;
    const base = (frame - 1) * (count + 1);
    const range = map < 1600 ? map / 2 : 800;
    const shown = freeFrame(screen);
    const records = screen.frames[shown];
    const [left, top, right, bottom] = view;
    let at = 0;

    for (let i = 0; i < count; i++) {
      // Tells the page which units already moved, see LeaderDraw.
      if ((i & 4095) === 0) progress[0] = base + i;
      const eid = i + PLAYERS;
      const cell = cellOf[i];
      const px = x[eid];
      const py = y[eid];
      const dx = goalX[eid] - px;
      const dy = goalY[eid] - py;
      const distance = Math.sqrt(dx * dx + dy * dy);
      if (distance < 24) {
        goalX[eid] = clamp(px + (chance(eid, frame) - 0.5) * range, map);
        goalY[eid] = clamp(py + (chance(eid, frame + 1) - 0.5) * range, map);
      }
      const speed = (SPEED * 0.1) / (distance + 1);
      let nextX = px + vx[eid] * 0.9 + dx * speed + crowdX[cell];
      let nextY = py + vy[eid] * 0.9 + dy * speed + crowdY[cell];
      if (nextX < 0) nextX = 0;
      else if (nextX > map) nextX = map;
      if (nextY < 0) nextY = 0;
      else if (nextY > map) nextY = map;
      const wayX = nextX - px;
      const wayY = nextY - py;
      vx[eid] = wayX;
      vy[eid] = wayY;
      x[eid] = nextX;
      y[eid] = nextY;
      if (nextX > left && nextX < right && nextY > top && nextY < bottom && at < records.length) {
        records[at] = team[eid] ? -nextX - 1 : nextX;
        records[at + 1] = nextY;
        records[at + 2] = wayX;
        records[at + 3] = wayY;
        at += 4;
      }
    }
    progress[0] = frame * (count + 1);
    showFrame(screen, shown, frame, at / 4);
  }
}

/** The water. Its workers compute every tick together. */
@System(Cell)
export class WaterSystem extends SystemImpl {
  static depth = 4;

  runAll(world: World) {
    const { screen, water, pictures, commands, count } = contextOf(world);
    const { frame } = world;
    const columns = waterColumns(world);
    const pours = commands.flatMap((command) => (command?.call ? [{ x: command.call[0], y: command.call[1] }] : []));
    stepWater(water!, columns, frame, pours, chance, () => startPicture(pictures!));
    const { frame: shown, picture, pixels } = currentPicture(pictures!);
    if (drawWater(water!, columns, picture, pixels)) showFrame(pictures!, shown, frame, 0);
    screen.progress[0] = frame * (count + 1);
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

/** A number that differs when any bit of any unit, cell or player differs. */
export const checksum = (world: World) => {
  const { config, count } = contextOf(world);
  const water = config.mode === "water";
  let hash = world.frame | 0;
  const add = (column: Float32Array, from: number, length: number) => {
    const bits = new Uint32Array(column.buffer, column.byteOffset + from * 4, length);
    for (let i = 0; i < length; i++) hash = (Math.imul(hash, 31) + bits[i]) | 0;
  };
  if (water) {
    const { depth, flowX, flowY } = waterColumns(world);
    const side = mapSizeOf(config);
    const { start } = placeOf(side, config.worlds, 0);
    for (const column of [depth, flowX, flowY]) add(column, PLAYERS + start, count - 2 * start);
  } else {
    const { x, y, vx, vy, goalX, goalY } = unitColumns(world);
    for (const column of [x, y, vx, vy, goalX, goalY]) add(column, PLAYERS, count);
  }
  for (let eid = 0; eid < PLAYERS; eid++) {
    const { x, y, zoom, active } = world(Player, eid);
    for (const value of [x, y, zoom, active ? 1 : 0]) hash = (Math.imul(hash, 31) + (value | 0)) | 0;
  }
  if (water) return hash >>> 0;
  const { order } = world(Leader).store as unknown as { order: Order[] };
  for (let eid = PLAYERS; eid < PLAYERS + count; eid += LEADER_EVERY + 1) {
    hash = (Math.imul(hash, 31) + order[eid].trips * 2 + (order[eid].kind === "called" ? 1 : 0)) | 0;
  }
  return hash >>> 0;
};

/** For the button that breaks a player's world. */
export const corrupt = (world: World) => {
  const { config } = contextOf(world);
  if (config.mode === "units") return void (unitColumns(world).x[1000] += 1);
  const side = mapSizeOf(config);
  waterColumns(world).depth[PLAYERS + placeOf(side, config.worlds, 5).start + (side >> 1)] += 1;
};
