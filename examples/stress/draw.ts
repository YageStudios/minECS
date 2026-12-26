// Draws the units in view, straight from the memory the workers write.
import { DrawSystemImpl, type ReadOnlyWorld, System, type World } from "minecs";
import {
  CELL,
  type Config,
  type Grid,
  Leader,
  LEADER_EVERY,
  openGrid,
  PLAYERS,
  Unit,
  unitColumns,
  unitsPerWorld,
} from "./sim";

export type View = {
  /** Map units. */
  left: number;
  top: number;
  right: number;
  bottom: number;
  /** The moment to draw, in ticks. */
  time: number;
  /** Whether to draw the names. */
  names: boolean;
};

const MAX_POINTS = 2_000_000;
const buffer = new ArrayBuffer(MAX_POINTS * 12);
const floats = new Float32Array(buffer);
const ints = new Uint32Array(buffer);
export const drawn = { points: 0 };

export type Label = { x: number; y: number; toX: number; toY: number; team: number; name: string; order: string };
export const labels: Label[] = [];
/** Found by UnitDraw, which looks at the cells in view anyway. */
const visibleLeaders = new WeakMap<object, number[]>();

const contexts = new WeakMap<object, { grid: Grid; count: number }>();
export const setDrawContext = (world: World, config: Config, memory: ArrayBufferLike) =>
  contexts.set(world, { grid: openGrid(memory, config), count: unitsPerWorld(config) });

let view: View;
export const setView = (next: View) => {
  view = next;
  drawn.points = 0;
  labels.length = 0;
};

/** How far the worker is with moving the units, see UnitDraw. */
const progressOf = ({ grid, count }: { grid: Grid; count: number }) => {
  const done = grid.progress[0];
  const tick = Math.floor(done / (count + 1));
  return { moved: done - tick * (count + 1) + PLAYERS, back: tick - view.time };
};

@System(Unit)
export class UnitDraw extends DrawSystemImpl<ReadOnlyWorld> {
  static runEmpty = true;

  runAll(world: ReadOnlyWorld) {
    const context = contexts.get(world);
    if (!context) return;
    const { grid } = context;
    const { side } = grid;
    const half = Atomics.load(grid.front, 0);
    const starts = grid.starts[half];
    const ids = grid.ids[half];
    const { x, y, vx, vy, team } = unitColumns(world);
    const { left, top, right, bottom } = view;
    const last = side - 1;
    const column = (value: number) => Math.min(last, Math.max(0, Math.floor(value / CELL)));
    const [x0, x1, y0, y1] = [column(left - 2), column(right + 2), column(top - 2), column(bottom + 2)];

    // The worker may be moving units right now. It moves them by id and says how far it is, so each unit is drawn
    // for the same moment, whether it already moved or not.
    const { moved, back } = progressOf(context);
    const leaders: number[] = [];
    visibleLeaders.set(world, leaders);
    let at = drawn.points * 3;
    for (let cy = y0; cy <= y1; cy++) {
      const end = starts[cy * side + x1 + 1];
      for (let i = starts[cy * side + x0]; i < end; i++) {
        const eid = ids[i];
        const ago = eid < moved ? back + 1 : back;
        const px = x[eid] - vx[eid] * ago;
        const py = y[eid] - vy[eid] * ago;
        if (px < left || px > right || py < top || py > bottom) continue;
        if (at + 3 > floats.length) break;
        if ((eid - PLAYERS) % (LEADER_EVERY + 1) === 0) leaders.push(eid);
        floats[at] = px;
        floats[at + 1] = py;
        const speed = Math.min(1, Math.abs(vx[eid]) + Math.abs(vy[eid]));
        ints[at + 2] = (team[eid] << 8) | (speed * 255);
        at += 3;
      }
    }
    drawn.points = at / 3;
  }
}

/** Names and orders: a string and an object, read on the page like any number. */
@System(Leader, Unit)
export class LeaderDraw extends DrawSystemImpl<ReadOnlyWorld> {
  runAll(world: ReadOnlyWorld) {
    if (!view.names) return;
    const { x, y, vx, vy, team } = unitColumns(world);
    for (const eid of visibleLeaders.get(world) ?? []) {
      const { moved, back } = progressOf(contexts.get(world)!);
      const ago = eid < moved ? back + 1 : back;
      const { name, order } = world(Leader, eid);
      const [toX, toY] = order.to;
      labels.push({
        x: x[eid] - vx[eid] * ago,
        y: y[eid] - vy[eid] * ago,
        toX,
        toY,
        team: team[eid],
        name,
        order: `${order.kind}, trip ${order.trips}`,
      });
    }
  }
}

const VERTEX = `#version 300 es
layout(location = 0) in vec2 position;
layout(location = 1) in vec2 look;
uniform vec4 view;
uniform float size;
out vec3 color;
void main() {
  gl_Position = vec4((position - view.xy) * view.zw - vec2(1.0, -1.0), 0.0, 1.0);
  gl_PointSize = size;
  vec3 slow = look.y > 0.5 / 255.0 ? vec3(0.62, 0.27, 0.10) : vec3(0.10, 0.33, 0.56);
  vec3 fast = look.y > 0.5 / 255.0 ? vec3(1.00, 0.72, 0.36) : vec3(0.47, 0.85, 1.00);
  color = mix(slow, fast, look.x);
}`;

const FRAGMENT = `#version 300 es
precision highp float;
in vec3 color;
uniform float size;
out vec4 result;
void main() {
  float edge = size > 3.0 ? smoothstep(0.5, 0.5 - 1.5 / size, length(gl_PointCoord - 0.5)) : 1.0;
  result = vec4(color * edge, edge);
}`;

export const createRenderer = (canvas: HTMLCanvasElement) => {
  const gl = canvas.getContext("webgl2", { alpha: false, antialias: false, powerPreference: "high-performance" });
  if (!gl) throw new Error("This page needs WebGL 2");
  const program = gl.createProgram();
  for (const [kind, source] of [
    [gl.VERTEX_SHADER, VERTEX],
    [gl.FRAGMENT_SHADER, FRAGMENT],
  ] as const) {
    const shader = gl.createShader(kind)!;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) ?? "shader");
  gl.useProgram(program);
  const viewAt = gl.getUniformLocation(program, "view");
  const sizeAt = gl.getUniformLocation(program, "size");
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.enableVertexAttribArray(0);
  gl.enableVertexAttribArray(1);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 12, 0);
  gl.vertexAttribPointer(1, 2, gl.UNSIGNED_BYTE, true, 12, 8);
  gl.enable(gl.BLEND);
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
  gl.clearColor(0.035, 0.043, 0.055, 1);
  let capacity = 0;

  return (scale: number) => {
    const { points } = drawn;
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (points > capacity) capacity = Math.min(MAX_POINTS, Math.ceil(points * 1.5));
    // A new buffer every frame: the last one may still be drawing.
    gl.bufferData(gl.ARRAY_BUFFER, capacity * 12, gl.STREAM_DRAW);
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, floats, 0, points * 3);
    gl.uniform4f(viewAt, view.left, view.top, 2 / (view.right - view.left), -2 / (view.bottom - view.top));
    gl.uniform1f(sizeAt, Math.max(1.5, scale * 1.9));
    gl.drawArrays(gl.POINTS, 0, points);
  };
};
