// Draws what the workers put on the screens, see screen.ts.
import { DrawSystemImpl, type ReadOnlyWorld, System, type World } from "minecs";
import { Leader, LEADER_EVERY, PLAYERS, Unit, unitColumns } from "./sim";
import { readFrame, RECORD, type Screen } from "./screen";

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

export type Label = { x: number; y: number; toX: number; toY: number; team: number; name: string; order: string };
export const labels: Label[] = [];

const contexts = new WeakMap<object, { screen: Screen; count: number }>();
export const setDrawContext = (world: World, screen: Screen, count: number) => contexts.set(world, { screen, count });

let view: View;
export const setView = (next: View) => {
  view = next;
  labels.length = 0;
};

/** Names and orders: a string and an object, read on the page like any number. */
@System(Leader, Unit)
export class LeaderDraw extends DrawSystemImpl<ReadOnlyWorld> {
  runAll(world: ReadOnlyWorld) {
    if (!view.names) return;
    const { screen, count } = contexts.get(world)!;
    const { x, y, vx, vy, team } = unitColumns(world);
    const { left, top, right, bottom, time } = view;
    // The worker may be moving units right now. It moves them by id and says how far it is, so each one is drawn for
    // the same moment, whether it already moved or not.
    const done = screen.progress[0];
    const tick = Math.floor(done / (count + 1));
    const moved = done - tick * (count + 1) + PLAYERS;
    for (let eid = PLAYERS; eid < PLAYERS + count; eid += LEADER_EVERY + 1) {
      const ago = tick - time + (eid < moved ? 1 : 0);
      const px = x[eid] - vx[eid] * ago;
      const py = y[eid] - vy[eid] * ago;
      if (px < left || px > right || py < top || py > bottom) continue;
      const { name, order } = world(Leader, eid);
      const [toX, toY] = order.to;
      labels.push({ x: px, y: py, toX, toY, team: team[eid], name, order: `${order.kind}, trip ${order.trips}` });
    }
  }
}

const VERTEX = `#version 300 es
layout(location = 0) in vec4 point;
uniform vec4 view;
uniform float ago;
uniform float size;
out vec3 color;
void main() {
  bool second = point.x < 0.0;
  vec2 position = vec2(second ? -point.x - 1.0 : point.x, point.y) - point.zw * ago;
  gl_Position = vec4((position - view.xy) * view.zw - vec2(1.0, -1.0), 0.0, 1.0);
  gl_PointSize = size;
  vec3 slow = second ? vec3(0.62, 0.27, 0.10) : vec3(0.10, 0.33, 0.56);
  vec3 fast = second ? vec3(1.00, 0.72, 0.36) : vec3(0.47, 0.85, 1.00);
  color = mix(slow, fast, min(1.0, (abs(point.z) + abs(point.w))));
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

export const openCanvas = (canvas: HTMLCanvasElement) => {
  const gl = canvas.getContext("webgl2", { alpha: false, antialias: false, powerPreference: "high-performance" });
  if (!gl) throw new Error("This page needs WebGL 2");
  gl.clearColor(0.035, 0.043, 0.055, 1);
  return gl;
};

/** Starts to use a new program, and returns where its uniforms are. */
export const useProgram = <Name extends string>(
  gl: WebGL2RenderingContext,
  vertex: string,
  fragment: string,
  names: Name[],
) => {
  const program = gl.createProgram();
  for (const [kind, source] of [
    [gl.VERTEX_SHADER, vertex],
    [gl.FRAGMENT_SHADER, fragment],
  ] as const) {
    const shader = gl.createShader(kind)!;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(shader) ?? "shader");
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) ?? "program");
  gl.useProgram(program);
  return Object.fromEntries(names.map((name) => [name, gl.getUniformLocation(program, name)])) as Record<
    Name,
    WebGLUniformLocation | null
  >;
};

/** Draws units. Returns how many. */
export const createUnitRenderer = (gl: WebGL2RenderingContext) => {
  const at = useProgram(gl, VERTEX, FRAGMENT, ["view", "ago", "size"]);
  gl.enableVertexAttribArray(0);
  gl.enable(gl.BLEND);
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
  /** What the graphics card has of each world. */
  const parts: { buffer: WebGLBuffer; capacity: number; tick: number; points: number }[] = [];
  let copy: Float32Array | null = null;

  const upload = (records: Float32Array, length: number) => {
    if (!copy) {
      try {
        return gl.bufferSubData(gl.ARRAY_BUFFER, 0, records, 0, length);
      } catch {
        // Not every browser takes shared memory
      }
    }
    if (!copy || copy.length < length) copy = new Float32Array(Math.ceil(length * 1.5));
    copy.set(records.subarray(0, length));
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, copy, 0, length);
  };

  return (screens: Screen[], view: View, scale: number) => {
    let drawn = 0;
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.uniform4f(at.view, view.left, view.top, 2 / (view.right - view.left), -2 / (view.bottom - view.top));
    gl.uniform1f(at.size, Math.max(1.5, scale * 1.9));
    screens.forEach((screen, i) => {
      const part = (parts[i] ??= { buffer: gl.createBuffer(), capacity: 0, tick: -1, points: 0 });
      gl.bindBuffer(gl.ARRAY_BUFFER, part.buffer);
      const { records, tick, points } = readFrame(screen);
      if (tick !== part.tick) {
        if (points > part.capacity) part.capacity = Math.min(records.length / RECORD, Math.ceil(points * 1.3));
        // A new buffer every tick: the last one may still be drawing.
        gl.bufferData(gl.ARRAY_BUFFER, part.capacity * RECORD * 4, gl.STREAM_DRAW);
        upload(records, points * RECORD);
        part.tick = tick;
        part.points = points;
      }
      if (!part.points) return;
      gl.vertexAttribPointer(0, RECORD, gl.FLOAT, false, 0, 0);
      gl.uniform1f(at.ago, tick - view.time);
      gl.drawArrays(gl.POINTS, 0, part.points);
      drawn += part.points;
    });
    return drawn;
  };
};
