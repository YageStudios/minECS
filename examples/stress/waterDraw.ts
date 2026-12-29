// Draws the ground of the map and the picture the workers made of the water, see screen.ts.
import { useProgram, type View } from "./draw";
import { type Picture, type Pictures, readPicture } from "./screen";
import { placeOf, type WaterColumns } from "./water";

const VERTEX = `#version 300 es
uniform vec4 view;
out vec2 at;
void main() {
  vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 2.0;
  at = view.xy + corner * view.zw;
  gl_Position = vec4(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
}`;

const FRAGMENT = `#version 300 es
precision highp float;
in vec2 at;
uniform sampler2D ground;
uniform sampler2D older;
uniform sampler2D newer;
// Left, top and step, then the size in cells and in the texture
uniform vec3 olderAt;
uniform vec3 newerAt;
uniform vec4 olderSize;
uniform vec4 newerSize;
uniform float passed;
uniform float side;
uniform float cell;
out vec4 result;

float height(vec2 place) {
  return texture(ground, place / side).r;
}

vec4 look(sampler2D picture, vec3 from, vec4 size, vec4 otherwise) {
  vec2 place = (at - from.xy - 0.5) / from.z + 0.5;
  if (any(lessThan(place, vec2(0.0))) || any(greaterThan(place, size.xy))) return otherwise;
  return texture(picture, clamp(place, vec2(0.5), size.xy - 0.5) / size.zw);
}

void main() {
  if (any(lessThan(at, vec2(2.0))) || any(greaterThan(at, vec2(side - 2.0)))) {
    result = vec4(0.035, 0.043, 0.055, 1.0);
    return;
  }
  float h = height(at);
  // Before the first picture of a place the sea is still
  vec4 still = vec4(0.5, 0.5, clamp(-h / 16.1, 0.0, 1.0), 0.0);
  vec4 now = look(newer, newerAt, newerSize, still);
  vec4 water = mix(look(older, olderAt, olderSize, now), now, passed);

  float reach = max(1.0, cell);
  vec2 slope = vec2(height(at + vec2(reach, 0.0)) - height(at - vec2(reach, 0.0)),
                    height(at + vec2(0.0, reach)) - height(at - vec2(0.0, reach))) / (2.0 * reach);
  vec3 sun = normalize(vec3(-0.55, -0.65, 0.75));
  float shade = 0.35 + 0.85 * max(0.0, dot(normalize(vec3(-slope * 2.2, 1.0)), sun));
  vec3 land = mix(vec3(0.80, 0.72, 0.52), vec3(0.36, 0.50, 0.24), smoothstep(0.8, 2.6, h));
  land = mix(land, vec3(0.24, 0.38, 0.19), smoothstep(3.0, 9.0, h));
  land = mix(land, vec3(0.47, 0.44, 0.40), smoothstep(9.0, 15.0, h + length(slope) * 5.0));
  land *= shade;

  float depth = max(0.0, water.b * 255.0 - 1.0) / 15.8;
  float wet = smoothstep(0.02, 0.35, depth);
  vec2 lean = (water.rg - 127.0 / 255.0) * 2.0;
  vec3 normal = normalize(vec3(-lean * 2.6, 1.0));
  // Red light is lost first
  vec3 body = land * vec3(0.80, 0.93, 0.95) * exp(-depth * vec3(0.62, 0.24, 0.17));
  body += vec3(0.015, 0.16, 0.25) * (1.0 - exp(-depth * 0.35));
  body *= 0.55 + 0.6 * max(0.0, dot(normal, sun));
  body += vec3(0.95, 0.97, 0.90) * pow(max(0.0, dot(normal, normalize(sun + vec3(0.0, 0.0, 1.0)))), 60.0) * 0.55
    * smoothstep(0.03, 0.2, length(lean));
  float foam = smoothstep(0.30, 0.85, water.a) * 0.55 + smoothstep(0.35, 0.95, length(lean)) * 0.35;
  body = mix(body, vec3(0.86, 0.93, 0.95), min(0.75, foam));
  result = vec4(mix(land, body, wet), 1.0);
}`;

type Shown = { texture: WebGLTexture; width: number; height: number; tick: number; picture: Picture };

/** Draws water. Returns how many cells the picture has. */
export const createWaterRenderer = (gl: WebGL2RenderingContext, side: number) => {
  const at = useProgram(gl, VERTEX, FRAGMENT, [
    "view",
    "ground",
    "older",
    "newer",
    "olderAt",
    "newerAt",
    "olderSize",
    "newerSize",
    "passed",
    "side",
    "cell",
  ]);
  const makeTexture = (unit: number, smallFilter: number) => {
    const texture = gl.createTexture();
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, smallFilter);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    return texture;
  };
  // Smaller copies of the ground need this
  const small = !!gl.getExtension("EXT_color_buffer_float");
  makeTexture(0, small ? gl.LINEAR_MIPMAP_LINEAR : gl.LINEAR);
  gl.texStorage2D(gl.TEXTURE_2D, small ? Math.floor(Math.log2(side)) + 1 : 1, gl.R16F, side, side);
  gl.uniform1i(at.ground, 0);
  gl.uniform1f(at.side, side);
  let [older, newer] = [1, 2].map((unit): Shown => {
    const picture = { left: 0, top: 0, width: 0, height: 0, step: 1 };
    return { texture: makeTexture(unit, gl.LINEAR), width: 0, height: 0, tick: -1, picture };
  });

  /** Not every browser takes shared memory, those that do not get a copy. */
  let shared = true;
  let copy = new ArrayBuffer(0);
  const upload = (data: Uint8Array | Float32Array, send: (data: Uint8Array | Float32Array) => void) => {
    if (shared) {
      try {
        return send(data);
      } catch {
        shared = false;
      }
    }
    if (copy.byteLength < data.byteLength) copy = new ArrayBuffer(data.byteLength);
    const own =
      data instanceof Uint8Array ? new Uint8Array(copy, 0, data.length) : new Float32Array(copy, 0, data.length);
    own.set(data);
    send(own);
  };

  const take = (pictures: Pictures) => {
    const { tick, picture, pixels } = readPicture(pictures);
    if (tick === newer.tick || !picture.width || !picture.height) return;
    [older, newer] = [newer, older];
    const { width, height } = picture;
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, newer.texture);
    if (width > newer.width || height > newer.height) {
      newer.width = Math.max(width, newer.width);
      newer.height = Math.max(height, newer.height);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, newer.width, newer.height, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    }
    upload(pixels.subarray(0, width * height * 4), (data) =>
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, data),
    );
    Object.assign(newer, { tick, picture });
  };

  return {
    /** The ground stays as it is, so once is enough. */
    setGround(worlds: WaterColumns[], first: number) {
      gl.activeTexture(gl.TEXTURE0);
      const own = Math.ceil(side / worlds.length);
      for (let row = 0; row < side; row += own) {
        const { index, start } = placeOf(side, worlds.length, row);
        const rows = Math.min(own, side - row);
        upload(worlds[index].ground.subarray(first + start, first + start + rows * side), (data) =>
          gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, row, side, rows, gl.RED, gl.FLOAT, data),
        );
      }
      if (small) gl.generateMipmap(gl.TEXTURE_2D);
    },
    render(pictures: Pictures, view: View, scale: number) {
      take(pictures);
      gl.uniform4f(at.view, view.left, view.top, view.right - view.left, view.bottom - view.top);
      gl.uniform1f(at.cell, 1 / scale);
      const ticks = newer.tick - older.tick;
      gl.uniform1f(at.passed, older.tick < 0 ? 1 : Math.max(0, Math.min(1, (view.time - older.tick) / ticks)));
      for (const [i, shown, place, size, sampler] of [
        [1, older, at.olderAt, at.olderSize, at.older],
        [2, newer, at.newerAt, at.newerSize, at.newer],
      ] as const) {
        const { left, top, width, height, step } = shown.picture;
        gl.activeTexture(gl.TEXTURE0 + i);
        gl.bindTexture(gl.TEXTURE_2D, shown.texture);
        gl.uniform1i(sampler, i);
        gl.uniform3f(place, left, top, step);
        gl.uniform4f(size, width, height, shown.width || 1, shown.height || 1);
      }
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      return newer.picture.width * newer.picture.height;
    },
  };
};
