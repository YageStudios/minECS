// Water seen from above: every cell of the map has ground, a depth of water, and what flows in over its left and top
// side (shallow water). Each world has a band of rows. Its first and last rows are copies of its neighbours' rows,
// refreshed once per tick, so the workers only wait for each other once. A cell gets the same result whichever world
// computes it.
import type { Picture } from "./screen";

/** Steps per tick. */
const STEPS = 4;
/** Rows of the neighbours each world has a copy of. A step makes one more of them outdated. */
const EDGE = STEPS + 1;
/** How fast waves are, for the depth they are in. Up to FASTEST the steps are stable. */
const PULL = 0.013;
const FASTEST = 0.4;
const KEEP = 0.9996;
/** Shallow water is held back by the ground, so that streams follow the slope instead of all being as fast as can be. */
const DRAG = 0.06;
const SHALLOW = 4;
/** Evens out the surface a little, so that waves of a few cells fade and long ones stay. */
const SMOOTH = 0.03;
const WALL = 1000;
const POUR_RADIUS = 26;
const POUR = 0.3;
/** Every block of this many cells has its own spring and gusts. */
const BLOCK = 384;
const SPRING_RADIUS = 5;
const SPRING = 0.35;
const GUST_RADIUS = 34;
const GUST_TICKS = 150;

export type WaterColumns = {
  ground: Float32Array;
  depth: Float32Array;
  flowX: Float32Array;
  flowY: Float32Array;
};
export type Spot = { x: number; y: number };
type Chance = (a: number, b: number) => number;

export const waterSide = (cells: number) => Math.ceil(Math.sqrt(cells));
/** Rows a world has, with the copies. */
const bandRows = (side: number, worlds: number) => Math.ceil(side / worlds) + 2 * EDGE;
export const waterCells = (side: number, worlds: number) => side * bandRows(side, worlds);
/** Two ticks of the first and last rows of every world. */
export const waterBytes = (side: number, worlds: number) => 128 + 2 * worlds * 2 * 3 * EDGE * side * 4;

export type Water = ReturnType<typeof openWater>;

export const openWater = (
  buffer: ArrayBufferLike,
  side: number,
  worlds: number,
  index: number,
  /** The entity of the first cell. */
  first: number,
) => ({
  side,
  worlds,
  index,
  first,
  rows: bandRows(side, worlds),
  /** The row of the map the first row is. */
  top: index * Math.ceil(side / worlds) - EDGE,
  /** [0] workers that arrived, [16] times all did, [1] workers that finished drawing. */
  sync: new Int32Array(buffer, 0, 32),
  edges: new Float32Array(buffer, 128),
  springs: [] as Spot[],
  /** What the last row of each step moved. */
  moved: Array.from({ length: 2 * STEPS }, () => new Float32Array(side + 1)),
});

/** Where a cell of the map is, for the world that has it. */
export const placeOf = (side: number, worlds: number, row: number) => {
  const own = Math.ceil(side / worlds);
  const index = Math.floor(row / own);
  return { index, start: (row - index * own + EDGE) * side };
};

const SPINS = 3000;
/** Waits until every worker is here. The last one does `once` before the others go on. */
const meet = ({ sync, worlds }: Water, once: () => void) => {
  const round = Atomics.load(sync, 16);
  if (Atomics.add(sync, 0, 1) === worlds - 1) {
    Atomics.store(sync, 0, 0);
    once();
    Atomics.add(sync, 16, 1);
    Atomics.notify(sync, 16);
    return;
  }
  for (let i = 0; i < SPINS; i++) if (Atomics.load(sync, 16) !== round) return;
  while (Atomics.load(sync, 16) === round) {
    if (Atomics.wait(sync, 16, round, 20000) === "timed-out") throw new Error("Another worker of the water stopped");
  }
};

/** Smooth hills, the same on every machine. */
const hills = (x: number, y: number, chance: Chance) => {
  let height = 0;
  let size = 420;
  let weight = 0.5;
  for (let octave = 0; octave < 6; octave++) {
    const cx = Math.floor(x / size);
    const cy = Math.floor(y / size);
    let fx = x / size - cx;
    let fy = y / size - cy;
    fx = fx * fx * (3 - 2 * fx);
    fy = fy * fy * (3 - 2 * fy);
    const at = (dx: number, dy: number) => chance(cx + dx + (cy + dy) * 65536, 77 + octave);
    const upper = at(0, 0) * (1 - fx) + at(1, 0) * fx;
    const lower = at(0, 1) * (1 - fx) + at(1, 1) * fx;
    height += weight * (upper * (1 - fy) + lower * fy);
    size /= 2.1;
    weight *= 0.47;
  }
  return height;
};

const groundAt = (x: number, y: number, side: number, chance: Chance) => {
  if (x < 1 || y < 1 || x >= side - 1 || y >= side - 1) return WALL;
  const height = (hills(x, y, chance) - 0.49) * 75;
  // Open sea all around
  const border = Math.min(1, Math.min(x, y, side - 1 - x, side - 1 - y) / 200);
  const inland = border * border * (3 - 2 * border);
  const land = height * inland - 14 * (1 - inland);
  return land < -16 ? -16 : land;
};

export const fillWater = (water: Water, columns: WaterColumns, chance: Chance) => {
  const { side, rows, top, first } = water;
  const { ground, depth } = columns;
  for (let row = 0; row < rows; row++) {
    for (let x = 0; x < side; x++) {
      const eid = first + row * side + x;
      ground[eid] = groundAt(x, top + row, side, chance);
      depth[eid] = ground[eid] < 0 ? -ground[eid] : 0;
    }
  }
};

/** Springs are high up. They follow from the size of the map. */
export const findSprings = (water: Water, chance: Chance) => {
  const { side, springs } = water;
  for (let y = 0; y < side; y += BLOCK) {
    for (let x = 0; x < side; x += BLOCK) {
      let best = { x: 0, y: 0 };
      let highest = 7;
      for (let i = 0; i < 24; i++) {
        const spot = {
          x: Math.floor(x + chance(x + i, y + 1) * BLOCK),
          y: Math.floor(y + chance(x + i, y + 2) * BLOCK),
        };
        const height = groundAt(spot.x, spot.y, side, chance);
        if (height < WALL && height > highest) [best, highest] = [spot, height];
      }
      if (highest > 7) springs.push(best);
    }
  }
};

/** Calls `change` for the cells around a spot, with how near they are: 1 in the middle, 0 at the radius. */
const around = (
  { side, rows, top, first }: Water,
  { x, y }: Spot,
  radius: number,
  change: (eid: number, near: number, dx: number, dy: number) => void,
) => {
  const low = Math.max(1, Math.ceil(x - radius));
  const high = Math.min(side - 2, Math.floor(x + radius));
  const start = Math.max(0, 1 - top, Math.ceil(y - radius) - top);
  const end = Math.min(rows - 1, side - 2 - top, Math.floor(y + radius) - top);
  for (let row = start; row <= end; row++) {
    for (let column = low; column <= high; column++) {
      const dx = (column - x) / radius;
      const dy = (row + top - y) / radius;
      const near = 1 - dx * dx - dy * dy;
      if (near > 0) change(first + row * side + column, near, dx, dy);
    }
  }
};

/** The sea around the map rises and falls, which sends waves to the coasts and takes what the springs add. */
const swell = ({ side, rows, top, first }: Water, { ground, depth }: WaterColumns, tick: number) => {
  const set = (row: number, column: number, along: number) => {
    const eid = first + row * side + column;
    const bend = along / 260;
    const phase = (tick / 75 + (bend & 1 ? 1 - (bend % 1) : bend % 1)) % 2;
    const part = phase < 1 ? phase : phase - 1;
    const wave = 4 * part * (1 - part) * (phase < 1 ? 1.1 : -1.1);
    const level = wave - ground[eid];
    depth[eid] = level > 0 ? level : 0;
  };
  for (let row = Math.max(0, 1 - top); row < rows && row + top < side - 1; row++) {
    const y = row + top;
    if (y < 3 || y > side - 4) for (let column = 1; column < side - 1; column++) set(row, column, column);
    else for (const column of [1, 2, side - 3, side - 2]) set(row, column, y);
  }
};

/** Copies the outer rows of this world for its neighbours, or theirs into this one. */
const share = (water: Water, columns: WaterColumns, tick: number, send: boolean) => {
  const { side, rows, index, worlds, first, edges } = water;
  const size = EDGE * side;
  const at = (world: number, half: number, column: number) =>
    (((tick & 1) * worlds + world) * 6 + half * 3 + column) * size;
  [columns.depth, columns.flowX, columns.flowY].forEach((column, which) => {
    const start = (row: number) => first + row * side;
    if (send) {
      edges.set(column.subarray(start(EDGE), start(2 * EDGE)), at(index, 0, which));
      edges.set(column.subarray(start(rows - 2 * EDGE), start(rows - EDGE)), at(index, 1, which));
      return;
    }
    const take = (world: number, half: number, row: number) => {
      const from = at(world, half, which);
      column.set(edges.subarray(from, from + size), start(row));
    };
    if (index > 0) take(index - 1, 1, 0);
    if (index < worlds - 1) take(index + 1, 0, rows - EDGE);
  });
};

/**
 * One step: what flows into the row at `from`, then the depth of the row above it, whose flows are all known then.
 * `movedX` and `movedY` have what the row above moved, and get what this one does.
 */
const stepRow = (
  ground: Float32Array,
  depth: Float32Array,
  flowX: Float32Array,
  flowY: Float32Array,
  movedX: Float32Array,
  movedY: Float32Array,
  side: number,
  from: number,
) => {
  let left = depth[from];
  let leftLevel = ground[from] + left;
  for (let column = 1; column < side; column++) {
    const i = from + column;
    const up = i - side;
    const here = depth[i];
    const above = depth[up];
    const level = ground[i] + here;

    // Never more than a quarter of what is there, since it may leave over all four sides
    let least = here * -0.25;
    let most = left * 0.25;
    let both = left + here;
    let speed = PULL * both;
    let thin = both < 2 * SHALLOW ? 1 - both * (0.5 / SHALLOW) : 0;
    if (speed > FASTEST) speed = FASTEST;
    let fall = leftLevel - level;
    let x = flowX[i] * (KEEP - DRAG * thin * thin) + speed * fall;
    x = x > most ? most : x < least ? least : x;
    flowX[i] = x;
    x += SMOOTH * fall;
    x = x > most ? most : x < least ? least : x;

    most = above * 0.25;
    both = above + here;
    speed = PULL * both;
    thin = both < 2 * SHALLOW ? 1 - both * (0.5 / SHALLOW) : 0;
    if (speed > FASTEST) speed = FASTEST;
    fall = ground[up] + above - level;
    let y = flowY[i] * (KEEP - DRAG * thin * thin) + speed * fall;
    y = y > most ? most : y < least ? least : y;
    flowY[i] = y;
    y += SMOOTH * fall;
    y = y > most ? most : y < least ? least : y;

    const next = above + movedX[column] - movedX[column + 1] + movedY[column] - y;
    depth[up] = next > 0 ? next : 0;
    movedX[column] = x;
    movedY[column] = y;
    left = here;
    leftLevel = level;
  }
};

/** One tick, called by every worker. `once` runs in one of them, while the others wait. */
export const stepWater = (
  water: Water,
  columns: WaterColumns,
  tick: number,
  pours: Spot[],
  chance: Chance,
  once: () => void,
) => {
  const { side, rows, first, springs, moved } = water;
  const { ground, depth, flowX, flowY } = columns;
  share(water, columns, tick, true);
  meet(water, once);
  share(water, columns, tick, false);

  swell(water, columns, tick);
  for (const spring of springs) around(water, spring, SPRING_RADIUS, (eid, near) => (depth[eid] += near * SPRING));
  for (const pour of pours) around(water, pour, POUR_RADIUS, (eid, near) => (depth[eid] += near * near * POUR));
  for (let y = 0; y < side; y += BLOCK) {
    for (let x = 0; x < side; x += BLOCK) {
      const turn = tick + Math.floor(chance(x, y) * GUST_TICKS);
      if (turn % GUST_TICKS > 3) continue;
      const nth = Math.floor(turn / GUST_TICKS);
      const spot = { x: x + chance(x + nth, y + 3) * BLOCK, y: y + chance(x + nth, y + 4) * BLOCK };
      around(water, spot, GUST_RADIUS, (eid, near, dx, dy) => {
        const push = near * depth[eid] * 0.03;
        flowX[eid] += dx * push;
        flowY[eid] += dy * push;
      });
    }
  }

  for (const row of moved) row.fill(0);
  // The steps follow each other closely through the rows, so the rows they share are still in the cache.
  for (let row = 1; row < rows + STEPS - 1; row++) {
    for (let step = 0; step < STEPS; step++) {
      const at = row - step;
      if (at > step && at < rows - step)
        stepRow(ground, depth, flowX, flowY, moved[step * 2], moved[step * 2 + 1], side, first + at * side);
    }
  }
};

/**
 * Writes this world's rows of the picture, 4 bytes per cell: how the surface leans to the right and down, the depth
 * and the speed. Returns whether this was the last world to do so.
 */
export const drawWater = (water: Water, columns: WaterColumns, picture: Picture, pixels: Uint8Array) => {
  const { side, rows, top, first, sync, worlds } = water;
  const { ground, depth, flowX, flowY } = columns;
  const { width, height, left, step } = picture;
  const lean = (value: number) => (value > 1 ? 255 : value < -1 ? 0 : 127.5 + value * 127.5);
  const from = Math.max(0, Math.ceil((top + EDGE - picture.top) / step));
  const to = Math.min(height, Math.ceil((top + rows - EDGE - picture.top) / step));
  for (let line = from; line < to; line++) {
    let at = line * width * 4;
    let i = first + (picture.top + line * step - top) * side + left;
    for (let column = 0; column < width; column++, at += 4, i += step) {
      const here = depth[i];
      if (here < 0.01) {
        pixels[at] = pixels[at + 1] = 127;
        pixels[at + 2] = pixels[at + 3] = 0;
        continue;
      }
      const level = ground[i] + here;
      // Dry neighbours are not part of the surface
      const l = depth[i - 1] < 0.01 ? level : ground[i - 1] + depth[i - 1];
      const r = depth[i + 1] < 0.01 ? level : ground[i + 1] + depth[i + 1];
      const u = depth[i - side] < 0.01 ? level : ground[i - side] + depth[i - side];
      const d = depth[i + side] < 0.01 ? level : ground[i + side] + depth[i + side];
      const speed = ((Math.abs(flowX[i]) + Math.abs(flowY[i])) / here) * 510;
      pixels[at] = lean((r - l) * 2);
      pixels[at + 1] = lean((d - u) * 2);
      pixels[at + 2] = here > 16 ? 255 : 1 + here * 15.8;
      pixels[at + 3] = speed > 255 ? 255 : speed;
    }
  }
  if (Atomics.add(sync, 1, 1) !== worlds - 1) return false;
  Atomics.store(sync, 1, 0);
  return true;
};
