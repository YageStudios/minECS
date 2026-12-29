// What a worker shows the page: the points near the view, ready for the graphics card, and how full the map is.
// Derived from the world every tick, never sent, and nothing in it may reach the world.

/** x, y and the way of the last tick. x is -x - 1 for the second color. */
export const RECORD = 4;
/** Map units per cell of the small map. */
export const CELL = 32;
const HEAD = 128;

export type Screen = {
  side: number;
  /** [0] ticks done × (units + 1) + units moved in the running tick, [1] milliseconds per tick. */
  progress: Float64Array;
  /** Left, top, right and bottom of what the page wants to see. */
  view: Float32Array;
  /** [0] the newest frame, [1] the one the page reads, then the tick and the points of each. */
  state: Int32Array;
  cells: Uint32Array;
  frames: Float32Array[];
};

export const screenBytes = (map: number, points: number) =>
  HEAD + Math.ceil(map / CELL) ** 2 * 4 + 3 * points * RECORD * 4;

export const openScreen = (buffer: ArrayBufferLike, map: number, points: number): Screen => {
  const side = Math.ceil(map / CELL);
  const start = HEAD + side * side * 4;
  return {
    side,
    progress: new Float64Array(buffer, 0, 2),
    view: new Float32Array(buffer, 16, 4),
    state: new Int32Array(buffer, 32, 8),
    cells: new Uint32Array(buffer, HEAD, side * side),
    frames: [0, 1, 2].map((i) => new Float32Array(buffer, start + i * points * RECORD * 4, points * RECORD)),
  };
};

type Frames = Pick<Screen, "state">;

/** A frame that is neither the newest nor being read. */
export const freeFrame = ({ state }: Frames) => {
  const newest = Atomics.load(state, 0);
  const reading = Atomics.load(state, 1);
  return [0, 1, 2].find((frame) => frame !== newest && frame !== reading)!;
};

export const showFrame = ({ state }: Frames, frame: number, tick: number, points: number) => {
  state[2 + frame * 2] = tick;
  state[3 + frame * 2] = points;
  Atomics.store(state, 0, frame);
};

/** Marks the newest frame as being read, instead of the last one. */
const takeFrame = ({ state }: Frames) => {
  let frame: number;
  do {
    frame = Atomics.load(state, 0);
    Atomics.store(state, 1, frame);
  } while (Atomics.load(state, 0) !== frame);
  return frame;
};

/** The newest frame. The worker leaves it alone until the next call. */
export const readFrame = (screen: Screen) => {
  const { state, frames } = screen;
  const frame = takeFrame(screen);
  return { records: frames[frame], tick: state[2 + frame * 2], points: state[3 + frame * 2] };
};

/** What to show of the water: every `step`th cell, `width` × `height` of them, from a cell of the map on. */
export type Picture = { left: number; top: number; width: number; height: number; step: number };

/** The worlds of the water draw into one picture, so that it shows one tick. */
export type Pictures = {
  /** [0] is odd while the page writes the rest, which is the picture it wants. */
  wanted: Int32Array;
  /** As in a screen, then [8] the frame being drawn. */
  state: Int32Array;
  /** The picture of each frame. */
  places: Int32Array[];
  /** Four bytes per cell, see drawWater. */
  frames: Uint8Array[];
};

const MOST = 3e6;
const pictureSize = (side: number) => Math.min(MOST, side * side) * 4;
export const pictureBytes = (side: number) => HEAD * 2 + 3 * pictureSize(side);

export const openPictures = (buffer: ArrayBufferLike, start: number, side: number): Pictures => ({
  wanted: new Int32Array(buffer, start, 6),
  state: new Int32Array(buffer, start + 32, 9),
  places: [0, 1, 2].map((i) => new Int32Array(buffer, start + HEAD + i * 32, 5)),
  frames: [0, 1, 2].map((i) => new Uint8Array(buffer, start + HEAD * 2 + i * pictureSize(side), pictureSize(side))),
});

/** Asks for the part of the map between these cells, with one of them per pixel at most. */
export const askPicture = (
  { wanted }: Pictures,
  side: number,
  view: { left: number; top: number; right: number; bottom: number },
  scale: number,
) => {
  // The outermost cells are walls
  const inside = (cell: number) => Math.max(1, Math.min(side - 2, cell));
  for (let step = Math.max(1, Math.floor(1 / scale)); ; step++) {
    // The same cells wherever the view starts, or the picture would flicker
    const [left, top] = [view.left, view.top].map((cell) => Math.ceil(inside(cell) / step) * step);
    const width = Math.max(0, Math.floor((inside(view.right) - left) / step) + 1);
    const height = Math.max(0, Math.floor((inside(view.bottom) - top) / step) + 1);
    if (width * height > MOST) continue;
    Atomics.add(wanted, 0, 1);
    [left, top, width, height, step].forEach((value, i) => Atomics.store(wanted, i + 1, value));
    Atomics.add(wanted, 0, 1);
    return;
  }
};

/** Picks what to draw this tick, for all worlds. */
export const startPicture = (pictures: Pictures) => {
  const { wanted, state, places } = pictures;
  const frame = freeFrame(pictures);
  const version = Atomics.load(wanted, 0);
  const picture = [1, 2, 3, 4, 5].map((i) => Atomics.load(wanted, i));
  const whole = version % 2 === 0 && Atomics.load(wanted, 0) === version;
  places[frame].set(whole ? picture : places[Atomics.load(state, 0)]);
  Atomics.store(state, 8, frame);
};

const pictureOf = ([left, top, width, height, step]: Int32Array): Picture => ({ left, top, width, height, step });

export const currentPicture = ({ state, places, frames }: Pictures) => {
  const frame = Atomics.load(state, 8);
  return { frame, picture: pictureOf(places[frame]), pixels: frames[frame] };
};

/** The newest picture. The workers leave it alone until the next call. */
export const readPicture = (pictures: Pictures) => {
  const { state, places, frames } = pictures;
  const frame = takeFrame(pictures);
  return { tick: state[2 + frame * 2], picture: pictureOf(places[frame]), pixels: frames[frame] };
};
