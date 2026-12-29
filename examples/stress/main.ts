// The page: draws, reads the input and keeps the players in step. The worlds run in workers.
import { createWorld, stepWorld, stepWorldDraw, type World } from "minecs";
import { createUnitRenderer, labels, openCanvas, setDrawContext, setView, type View } from "./draw";
import { createHost, type FromHost, type ToHost } from "./host";
import { connect, type Message, type Net } from "./net";
import {
  type Command,
  componentsOf,
  type Config,
  mapSizeOf,
  type Mode,
  moveCamera,
  Player,
  picturesOf,
  PLAYERS,
  screenOf,
  tankOf,
  TICK_MS,
  unitsPerWorld,
  waterColumns,
  worldSize,
  ZOOMS,
} from "./sim";
import { askPicture, CELL, type Pictures, type Screen } from "./screen";
import { placeOf } from "./water";
import { createWaterRenderer } from "./waterDraw";

/** Ticks between giving a command and running it, which is the time it has to reach the other player. */
const DELAY = 3;
/** Ticks the workers may be behind before the page stops giving them more. */
const BACKLOG = 2;

type Part = { world: World; screen: Screen; post: (message: ToHost) => void };

const params = new URLSearchParams(location.search);
const room = params.get("room");
const auto = params.has("auto");
const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const canvas = $<HTMLCanvasElement>("map");
const minimap = $<HTMLCanvasElement>("minimap");
const graph = $<HTMLCanvasElement>("graph");
const names = $<HTMLCanvasElement>("names");
const gl = openCanvas(canvas);

const mode: Mode = params.get("mode") === "units" ? "units" : "water";
const workers = params.get("workers") !== "0";
/** Half of the threads, since the other half shares their cores. */
const usualWorlds = 2 ** Math.floor(Math.log2(Math.max(2, Math.min(32, navigator.hardwareConcurrency)) / 2));

let config: Config = {
  mode,
  units: Math.min(32e6, Math.max(1e4, Number(params.get("units")) || 4e6)),
  // The worlds of the water wait for each other, which the page cannot do
  worlds: mode === "water" && !workers ? 1 : Math.min(16, Math.max(1, Number(params.get("worlds")) || usualWorlds)),
  workers,
};
let parts: Part[] = [];
let pictures: Pictures | null = null;
/** Draws the map, for a scale in pixels of the screen. Returns how many units or cells. */
let render: (view: View, scale: number) => number;
let water: ReturnType<typeof createWaterRenderer> | null = null;
let map = 0;
let me = 0;
let ready = false;
let status = "Starting";

const say = (text: string) => {
  status = text;
  $("status").textContent = text;
  $("status").hidden = !text;
};

// ---------------------------------------------------------------- worlds

const open = (next: Config, spawn: boolean) => {
  config = next;
  map = mapSizeOf(config);
  let loading = config.worlds;

  const tank = tankOf(config);
  pictures = tank && picturesOf(config, tank);
  if (pictures) {
    water = createWaterRenderer(gl, map);
    render = (view, scale) => water!.render(pictures!, view, scale);
  } else {
    const draw = createUnitRenderer(gl);
    render = (view, scale) =>
      draw(
        parts.map(({ screen }) => screen),
        view,
        scale,
      );
  }
  $("kind").textContent = tank ? "cells" : "units";
  $("corrupt").textContent = tank ? "Add water here only" : "Move one unit here only";
  $("help").textContent = tank
    ? "Hold the mouse to pour water, drag with the right button or WASD to move, wheel to zoom"
    : "Drag or WASD to move, wheel to zoom, click to call your units";
  parts = Array.from({ length: config.worlds }, (_, index) => {
    const size = worldSize(config);
    const components = componentsOf(config);
    const screen = screenOf(config);
    const receive = (message: FromHost) => {
      if (message.type === "ready" && --loading === 0) begin(message.tick);
      else if (message.type === "checksum") onChecksum(index, message.tick, message.value);
      else if (message.type === "snapshot") onSnapshot(index, message.payload);
      else if (message.type === "error") say(message.message);
    };
    let world: World;
    let post: Part["post"];
    if (config.workers) {
      const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
      worker.addEventListener("message", ({ data }) => receive(data));
      worker.addEventListener("error", ({ message }) => say(message));
      world = createWorld(size, { worker, components });
      post = (message) => worker.postMessage(message);
    } else {
      world = createWorld(size, { components });
      // Later, as from a worker
      const host = createHost(world, (message) => queueMicrotask(() => receive(message)));
      post = host.handle;
    }
    setDrawContext(world, screen, unitsPerWorld(config));
    post({ type: "start", config, index, screen: screen.progress.buffer, tank, spawn });
    return { world, screen, post };
  });
};

/** Ticks every world has finished. */
const finished = () => {
  let ticks = Infinity;
  for (const { screen } of parts) ticks = Math.min(ticks, Math.floor(screen.progress[0] / (unitsPerWorld(config) + 1)));
  return ticks;
};

// ---------------------------------------------------------------- lockstep

/** The last tick given to the worlds. */
let posted = 0;
/** The last tick this player gave a command for. */
let sent = 0;
let due = 0;
let waitingSince = 0;
/** From which tick a player takes part. Their commands are required from then on. */
const activeFrom = [Infinity, Infinity];
const inputs = [new Map<number, Command>(), new Map<number, Command>()];
let joining = false;
let net: Net | null = null;

const begin = (tick: number) => {
  posted = tick;
  due = performance.now();
  shown = tick;
  tickRate = 1000 / TICK_MS;
  const player = (parts[0].world as World)(Player, me) as Player;
  for (const camera of [local, agreed]) Object.assign(camera, { x: player.x, y: player.y, zoom: player.zoom });
  if (!joining) {
    activeFrom[me] = tick + 1;
    sent = tick;
  }
  for (const ticks of inputs) for (const key of ticks.keys()) if (key <= tick) ticks.delete(key);
  water?.setGround(
    parts.map(({ world }) => waterColumns(world)),
    PLAYERS,
  );
  ready = true;
  if (net?.isOpen) sendWorld();
  say(joining ? "Catching up" : "");
};

const giveCommands = () => {
  while (sent >= activeFrom[me] - 1 && sent < posted + DELAY) {
    const command = nextCommand();
    inputs[me].set(++sent, command);
    net?.sendCommand(sent, command);
  }
};

const advance = () => {
  const tick = posted + 1;
  if (config.workers && posted - finished() >= BACKLOG) return false;
  const commands = inputs.map((ticks, player) => (tick >= activeFrom[player] ? ticks.get(tick) : null));
  if (commands.includes(undefined)) return false;
  // While joining, the ticks are those the other player already gave commands for.
  if (joining && !inputs[1 - me].has(tick)) return false;
  posted = tick;
  for (const { world, post } of parts) {
    post({ type: "commands", commands: commands as (Command | null)[] });
    stepWorld(world);
  }
  for (const ticks of inputs) ticks.delete(tick);
  return true;
};

/** The slowest world's time for a tick. */
const slowest = () => Math.max(0, ...parts.map(({ screen }) => screen.progress[1]));

const pump = () => {
  if (!ready) return;
  const now = performance.now();
  giveCommands();
  const other = inputs[1 - me];
  // Without workers a tick takes time from the frame, so there is one at most.
  for (let i = config.workers ? 4 : 1; i > 0; i--) {
    // Commands pile up when this player is behind the other
    const behind = other.size > DELAY + 1;
    if (now < due && !behind) break;
    if (!advance()) {
      waitingSince ||= now;
      due = Math.max(due, now);
      break;
    }
    waitingSince = 0;
    // Half speed while the other player catches up, who may be no faster than this one
    const pause = helping ? 2 * Math.max(TICK_MS, slowest()) : TICK_MS;
    due = Math.max(due + pause, now - 100);
    giveCommands();
  }
  if (joining && activeFrom[me] === Infinity && !asked && other.size <= DELAY + 1) {
    asked = true;
    net?.send({ type: "caughtUp" });
  }
};

// ---------------------------------------------------------------- the other player

let asked = false;
/** From sending the world until the other player has caught up. */
let helping = false;
let incoming: { sizes: number[]; tick: number; payload: Uint8Array; filled: number; total: number; received: number };
let world = 0;
let snapshots: ArrayBuffer[] = [];
let snapshotTick = 0;
let ping = 0;

/** To a player who joins. The commands go first, so none is missing after the snapshot. */
const sendWorld = () => {
  if (!ready || joining) return;
  snapshotTick = posted;
  for (const [tick, command] of inputs[me]) net!.sendCommand(tick, command);
  for (const { post } of parts) post({ type: "snapshot" });
};

const onSnapshot = async (index: number, payload: ArrayBuffer) => {
  snapshots[index] = payload;
  if (snapshots.filter(Boolean).length < parts.length) return;
  const payloads = snapshots;
  snapshots = [];
  helping = true;
  net?.send({ type: "hello", config, tick: snapshotTick, sizes: payloads.map(({ byteLength }) => byteLength) });
  for (const each of payloads) await net?.sendBulk(each);
};

const onMessage = (message: Message) => {
  const other = 1 - me;
  if (message.type === "hello") {
    if (ready) {
      // Both had a world, after the server restarted. The first player keeps theirs.
      if (me) location.reload();
      return;
    }
    const total = message.sizes.reduce((a, b) => a + b);
    world = 0;
    incoming = { ...message, payload: new Uint8Array(message.sizes[0]), filled: 0, total, received: 0 };
    joining = true;
    activeFrom[other] = message.tick + 1;
    open(message.config, false);
  } else if (message.type === "caughtUp") {
    // Far enough ahead that nobody has run it yet. It arrives before the commands of any later tick.
    const tick = sent + 1 + DELAY;
    helping = false;
    activeFrom[other] = tick;
    net!.send({ type: "activate", tick });
  } else if (message.type === "activate") {
    activeFrom[me] = message.tick;
    sent = message.tick - 1;
    joining = false;
    say("");
  } else if (message.type === "checksum") {
    theirs.set(`${message.world} ${message.tick}`, message.value);
    compare(`${message.world} ${message.tick}`, message.tick);
  } else if (message.type === "ping") {
    net!.send({ type: "pong", at: message.at });
  } else if (message.type === "pong") {
    ping = performance.now() - message.at;
  }
};

const onBulk = (chunk: ArrayBuffer) => {
  incoming.payload.set(new Uint8Array(chunk), incoming.filled);
  incoming.filled += chunk.byteLength;
  incoming.received += chunk.byteLength;
  say(`Receiving the world, ${Math.floor((incoming.received / incoming.total) * 100)}%`);
  if (incoming.filled < incoming.payload.length) return;
  parts[world].post({ type: "load", payload: incoming.payload.buffer as ArrayBuffer });
  if (++world === incoming.sizes.length) return say("Loading the world");
  incoming.payload = new Uint8Array(incoming.sizes[world]);
  incoming.filled = 0;
};

const connectTo = (name: string) => {
  net = connect(name, {
    welcome(player, alone) {
      if (ready) return;
      me = player;
      document.body.dataset.player = String(player);
      if (alone) open(config, true);
      else say("Joining the other player");
    },
    full: () => say("This room already has two players"),
    open: sendWorld,
    left() {
      activeFrom[1 - me] = Infinity;
      helping = false;
      inputs[1 - me].clear();
      theirs.clear();
      if (!ready || joining) say("The other player left before the world arrived");
    },
    message: onMessage,
    command: (tick, command) => void inputs[1 - me].set(tick, command),
    bulk: onBulk,
  });
  setInterval(() => net!.send({ type: "ping", at: performance.now() }), 1000);
};

// ---------------------------------------------------------------- checksums

const ours = new Map<string, number>();
const theirs = new Map<string, number>();
let agreedTicks = 0;
let brokenAt = 0;

const compare = (key: string, tick: number) => {
  const [a, b] = [ours.get(key), theirs.get(key)];
  if (a === undefined || b === undefined) return;
  ours.delete(key);
  theirs.delete(key);
  if (a !== b) brokenAt ||= tick;
  else agreedTicks = Math.max(agreedTicks, tick);
};

const onChecksum = (index: number, tick: number, value: number) => {
  const key = `${index} ${tick}`;
  ours.set(key, value);
  if (ours.size > 500) ours.delete(ours.keys().next().value!);
  net?.send({ type: "checksum", world: index, tick, value });
  compare(key, tick);
};

// ---------------------------------------------------------------- input

/** Where this player looks, drawn at once. The world gets there a few ticks later. */
const local = { x: 0, y: 0, zoom: 0 };
/** Where the commands so far have moved the camera. */
const agreed = { x: 0, y: 0, zoom: 0 };
let call: Command["call"] = null;
/** Where the mouse pours water, on the screen. */
let pouring: MouseEvent | null = null;
const keys = new Set<string>();

const nextCommand = (): Command => {
  if (pouring) call = toMap(pouring);
  const limit = (value: number) => Math.max(-32768, Math.min(32767, Math.round(value)));
  const command: Command = {
    dx: limit(local.x - agreed.x),
    dy: limit(local.y - agreed.y),
    zoom: local.zoom - agreed.zoom,
    // As it arrives at the other player
    call: call && [Math.fround(call[0]), Math.fround(call[1])],
  };
  moveCamera(agreed, command, map);
  call = null;
  return command;
};

let scale = ZOOMS[local.zoom];
const toMap = (event: MouseEvent): [number, number] => [
  local.x + (event.offsetX - canvas.clientWidth / 2) / scale,
  local.y + (event.offsetY - canvas.clientHeight / 2) / scale,
];
const moveTo = (x: number, y: number) => {
  // The view stays on the map, or around it when it is larger
  const keep = (value: number, pixels: number) => {
    const half = Math.min(map, pixels / ZOOMS[local.zoom]) / 2;
    return Math.max(half, Math.min(map - half, value));
  };
  local.x = keep(x, canvas.clientWidth);
  local.y = keep(y, canvas.clientHeight);
};

let dragged = 0;
canvas.addEventListener("pointerdown", (event) => {
  dragged = 0;
  if (config.mode === "water" && event.button === 0) pouring = event;
  canvas.setPointerCapture(event.pointerId);
});
canvas.addEventListener("contextmenu", (event) => event.preventDefault());
canvas.addEventListener("pointermove", (event) => {
  if (!canvas.hasPointerCapture(event.pointerId)) return;
  if (pouring) return void (pouring = event);
  dragged += Math.abs(event.movementX) + Math.abs(event.movementY);
  if (dragged > 4) moveTo(local.x - event.movementX / scale, local.y - event.movementY / scale);
});
canvas.addEventListener("pointerup", (event) => {
  if (config.mode === "units" && dragged <= 4) call = toMap(event);
  pouring = null;
});
canvas.addEventListener("pointercancel", () => (pouring = null));
canvas.addEventListener(
  "wheel",
  (event) => {
    event.preventDefault();
    local.zoom = Math.max(0, Math.min(ZOOMS.length - 1, local.zoom - Math.sign(event.deltaY)));
  },
  { passive: false },
);
const jump = (event: PointerEvent) => {
  if (event.buttons) moveTo((event.offsetX / minimap.clientWidth) * map, (event.offsetY / minimap.clientHeight) * map);
};
minimap.addEventListener("pointerdown", jump);
minimap.addEventListener("pointermove", jump);
addEventListener("keydown", ({ code, target }) => {
  if (!(target instanceof HTMLSelectElement)) keys.add(code);
});
addEventListener("keyup", ({ code }) => keys.delete(code));
addEventListener("blur", () => keys.clear());

const steer = (elapsed: number, now: number) => {
  const pressed = (...codes: string[]) => Number(codes.some((code) => keys.has(code)));
  let dx = pressed("KeyD", "ArrowRight") - pressed("KeyA", "ArrowLeft");
  let dy = pressed("KeyS", "ArrowDown") - pressed("KeyW", "ArrowUp");
  if (auto) {
    const turn = now / 9000 + me * 3;
    moveTo(map * (0.5 + 0.35 * Math.cos(turn)), map * (0.5 + 0.35 * Math.sin(turn * 1.3)));
    if (config.mode === "water" || Math.floor(now / 2000) !== Math.floor((now - elapsed) / 2000))
      call = [local.x, local.y];
  }
  moveTo(local.x + (dx * elapsed * 0.9) / scale, local.y + (dy * elapsed * 0.9) / scale);
};

// ---------------------------------------------------------------- drawing

/** The moment on screen, in ticks: between the last two finished ones. */
let shown = 0;
/** Ticks per second lately, so that slow ticks are drawn as slow motion and not as steps. */
let tickRate = 0;
let drawn = 0;
let last = performance.now();
const intervals = new Float32Array(240);
const costs = new Float32Array(240);
let frames = 0;

const over = names.getContext("2d")!;

const drawNames = (width: number, height: number, ratio: number) => {
  over.setTransform(ratio, 0, 0, ratio, 0, 0);
  over.clearRect(0, 0, width, height);
  over.font = "12px system-ui, sans-serif";
  over.textAlign = "center";
  const atX = (x: number) => (x - local.x) * scale + width / 2;
  const atY = (y: number) => (y - local.y) * scale + height / 2;
  for (const { x, y, toX, toY, team, name, order } of labels) {
    over.strokeStyle = `${COLORS[team]}55`;
    over.beginPath();
    over.moveTo(atX(x), atY(y));
    over.lineTo(atX(toX), atY(toY));
    over.stroke();
    over.fillStyle = "#f2f5f8";
    over.fillText(name, atX(x), atY(y) - 20);
    over.fillStyle = COLORS[team];
    over.fillText(order, atX(x), atY(y) - 7);
  }
};

const draw = (now: number) => {
  requestAnimationFrame(draw);
  const elapsed = Math.min(1000, now - last);
  last = now;
  const start = performance.now();
  const ratio = Math.min(2, devicePixelRatio);
  const [width, height] = [canvas.clientWidth, canvas.clientHeight];
  if (canvas.width !== Math.round(width * ratio) || canvas.height !== Math.round(height * ratio)) {
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(height * ratio);
    names.width = canvas.width;
    names.height = canvas.height;
  }
  if (!config.workers) pump();
  if (ready) {
    steer(elapsed, now);
    scale += (ZOOMS[local.zoom] - scale) * Math.min(1, elapsed / 60);
    const done = finished();
    shown = Math.max(done - 1, Math.min(done, shown + (elapsed / 1000) * tickRate));
    const around = (scale: number, margin: number) => ({
      left: local.x - width / 2 / scale - margin,
      top: local.y - height / 2 / scale - margin,
      right: local.x + width / 2 / scale + margin,
      bottom: local.y + height / 2 / scale + margin,
    });
    const view = { ...around(scale, 0), time: shown, names: scale > 1.8 };
    setView(view);
    // What comes into view before the next tick has to be there already
    const wide = Math.min(scale, ZOOMS[local.zoom]);
    if (pictures) askPicture(pictures, map, around(wide, 80 / wide), wide * ratio);
    else {
      const { left, top, right, bottom } = around(wide, (Math.max(width, height) / wide) * 0.12 + 64);
      for (const { screen } of parts) screen.view.set([left, top, right, bottom]);
    }
    for (const { world } of parts) stepWorldDraw(world);
    gl.viewport(0, 0, canvas.width, canvas.height);
    drawn = render(view, scale * ratio);
    drawNames(width, height, ratio);
  }
  intervals[frames % 240] = elapsed;
  costs[frames++ % 240] = performance.now() - start;
};

const overview = minimap.getContext("2d")!;
const cells = document.createElement("canvas");
const COLORS = ["#6fd0ff", "#ffb45c"];

/** How full of units the map is. */
const paintUnits = (pixels: Uint8ClampedArray, side: number) => {
  const usual = config.units / (side * side);
  for (let cell = 0; cell < side * side; cell++) {
    let count = 0;
    for (const { screen } of parts) count += screen.cells[cell];
    const light = Math.min(1, count / usual / 2.5);
    pixels.set([18 + light * 190, 24 + light * 205, 32 + light * 215, 255], cell * 4);
  }
};

/** Straight from the worlds, which the page can read at any time. */
const paintWater = (pixels: Uint8ClampedArray, side: number) => {
  const columns = parts.map(({ world }) => waterColumns(world));
  for (let y = 0; y < side; y++) {
    const { index, start } = placeOf(map, parts.length, Math.floor(((y + 0.5) * map) / side));
    const { ground, depth } = columns[index];
    for (let x = 0; x < side; x++) {
      const eid = PLAYERS + start + Math.floor(((x + 0.5) * map) / side);
      const deep = Math.min(1, depth[eid] / 14);
      const high = Math.min(1, Math.max(0, ground[eid] / 16));
      const color =
        depth[eid] > 0.1
          ? [70 - deep * 55, 140 - deep * 75, 170 - deep * 65]
          : [95 + high * 45, 118 - high * 5, 62 + high * 40];
      pixels.set([...color, 255], (y * side + x) * 4);
    }
  }
};

const drawMinimap = () => {
  if (!ready) return;
  const side = pictures ? minimap.width / 2 : parts[0].screen.side;
  if (cells.width !== side) cells.width = cells.height = side;
  const context = cells.getContext("2d")!;
  const image = context.createImageData(side, side);
  (pictures ? paintWater : paintUnits)(image.data, side);
  context.putImageData(image, 0, 0);
  const size = minimap.width;
  const across = pictures ? size : (size * side * CELL) / map;
  overview.drawImage(cells, 0, 0, across, across);
  for (let player = 0; player < PLAYERS; player++) {
    const state = (parts[0].world as World)(Player, player) as Player;
    if (player !== me && !state.active) continue;
    const { x, y, zoom } = player === me ? local : state;
    const [w, h] = [canvas.clientWidth, canvas.clientHeight].map((pixels) => (pixels / ZOOMS[zoom] / map) * size);
    overview.strokeStyle = COLORS[player];
    overview.lineWidth = 3;
    overview.strokeRect((x / map) * size - w / 2, (y / map) * size - h / 2, w, h);
  }
};

const drawGraph = () => {
  const context = graph.getContext("2d")!;
  context.clearRect(0, 0, graph.width, graph.height);
  for (let i = 0; i < 240; i++) {
    const ms = intervals[(frames + i) % 240];
    const height = Math.min(1, ms / 100) * graph.height;
    context.fillStyle = ms > 34 ? "#ff6b57" : "#7fd6a4";
    context.fillRect((i * graph.width) / 240, graph.height - height, graph.width / 240, height);
  }
};

// ---------------------------------------------------------------- readouts

const set = (id: string, text: string) => {
  if ($(id).textContent !== text) $(id).textContent = text;
};
const whole = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });
let before = { at: performance.now(), frames: 0, ticks: 0, bytes: 0 };

const report = () => {
  const now = performance.now();
  const seconds = (now - before.at) / 1000;
  const bytes = net?.commandBytes ?? 0;
  const done = ready ? finished() : 0;
  if (ready) tickRate = Math.max(1, Math.min(1000 / TICK_MS, (done - before.ticks) / seconds));
  const recent = costs.slice(0, Math.min(frames, 240)).sort();
  const stats = {
    status,
    player: me,
    units: config.units,
    mode: config.mode,
    drawn,
    names: labels.length,
    someName: labels[0] && `${labels[0].name}: ${labels[0].order}`,
    fps: (frames - before.frames) / seconds,
    frameMs: recent[recent.length >> 1] ?? 0,
    worstInterval: Math.max(...intervals),
    ticksPerSecond: (done - before.ticks) / seconds,
    tick: done,
    stepMs: slowest(),
    connected: !!net?.isOpen,
    playing: activeFrom.filter((from) => from <= posted + 1).length,
    commandBytesPerSecond: (bytes - before.bytes) / seconds,
    ping,
    agreedTicks,
    brokenAt,
    snapshotBytes: incoming?.total ?? 0,
  };
  before = { at: now, frames, ticks: done, bytes };
  Object.assign(window, { stats });

  set("units", whole.format(stats.units));
  set("drawn", whole.format(stats.drawn));
  set("fps", whole.format(stats.fps));
  set("frame", `${stats.frameMs.toFixed(1)} ms`);
  set("step", `${stats.stepMs.toFixed(1)} ms`);
  set("ticks", `${stats.ticksPerSecond.toFixed(0)} / s`);
  set("tick", whole.format(stats.tick));
  set("traffic", stats.connected ? `${whole.format(stats.commandBytesPerSecond)} B/s` : "–");
  set("ping", stats.connected ? `${ping.toFixed(0)} ms` : "–");
  const sync = $("sync");
  sync.dataset.state = brokenAt ? "bad" : stats.connected && agreedTicks ? "good" : "";
  sync.textContent = brokenAt
    ? `Out of sync since tick ${whole.format(brokenAt)}`
    : stats.connected && agreedTicks
      ? `Same world at tick ${whole.format(agreedTicks)}`
      : stats.connected
        ? "Comparing worlds"
        : "Waiting for a second player";
  if (ready && !joining) say(waitingSince && now - waitingSince > 1000 ? "Waiting for the other player" : "");
  drawGraph();
};

// ---------------------------------------------------------------- controls

for (const name of ["mode", "units", "worlds", "workers"] as const) {
  const select = $<HTMLSelectElement>(`set-${name}`);
  const value = String(name === "workers" ? Number(config.workers) : config[name]);
  if (![...select.options].some((option) => option.value === value))
    select.add(new Option(whole.format(+value), value));
  select.value = value;
  select.addEventListener("change", () => {
    params.set(name, select.value);
    // Each has its own usual number
    if (name === "mode") params.delete("units");
    location.search = params.toString();
  });
}
$("corrupt").addEventListener("click", () => parts[0]?.post({ type: "corrupt" }));
document.body.classList.toggle("online", !!room);

if (!crossOriginIsolated) say("This page needs the headers of its own server. Start it with npm run example:stress");
else {
  if (room) connectTo(room);
  else open(config, true);
  new Worker(new URL("./clock.ts", import.meta.url), { type: "module" }).onmessage = () => {
    if (config.workers || document.hidden) pump();
  };
  setInterval(report, 500);
  setInterval(drawMinimap, 200);
  requestAnimationFrame(draw);
}
