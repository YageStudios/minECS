import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { compare, minimize } from "./compare.mjs";
import { compileReference } from "./reference.mjs";
import { randomized, simulation } from "./generators/operations.mjs";

const root = fileURLToPath(new URL(".", import.meta.url));
const { values: flags } = parseArgs({
  options: {
    fixture: { type: "string" },
    random: { type: "string" },
    steps: { type: "string" },
    seed: { type: "string" },
    frames: { type: "string" },
    extended: { type: "boolean" },
    record: { type: "boolean" },
  },
});

function count(name, fallback) {
  const value = Number(flags[name] ?? fallback);
  if (!Number.isSafeInteger(value) || value < 0) throw new Error(`--${name} requires a nonnegative integer`);
  return value;
}

function buildRunner() {
  const cwd = join(root, "../rust");
  const metadata = JSON.parse(execFileSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], { cwd }));
  const args = ["build", "--locked", "-p", "minecs-interop"];
  if (flags.extended) args.push("--release");
  execFileSync("cargo", args, { cwd, stdio: "inherit" });
  const binary = process.platform === "win32" ? "minecs-interop.exe" : "minecs-interop";
  return join(metadata.target_directory, flags.extended ? "release" : "debug", binary);
}

function* traces() {
  if (flags.fixture) {
    const source = resolve(flags.fixture);
    yield { label: basename(source), operations: JSON.parse(readFileSync(source)) };
    return;
  }
  if (flags.record || (flags.seed === undefined && flags.random === undefined && flags.frames === undefined)) {
    for (const file of readdirSync(join(root, "fixtures")).sort()) {
      if (!file.endsWith(".json")) continue;
      const operations = JSON.parse(readFileSync(join(root, "fixtures", file)));
      yield { label: file, operations, recording: join(root, "reference", file + "l") };
    }
  }
  if (flags.record) return;
  const seed = count("seed", 0);
  const steps = count("steps", flags.extended ? 500 : 100);
  const seeds = count("random", flags.frames !== undefined ? 0 : flags.seed !== undefined ? 1 : flags.extended ? 64 : 4);
  for (let i = 0; i < seeds; i++) {
    const current = seed + i;
    yield {
      label: `seed-${current}`,
      seed: current,
      command: `--seed ${current} --steps ${steps}`,
      operations: randomized(current, steps),
    };
  }
  const frames = count("frames", flags.extended ? 25_000 : 0);
  if (frames) {
    yield {
      label: `simulation-${seed}-${frames}`,
      seed,
      command: `--seed ${seed} --frames ${frames}`,
      operations: simulation(seed, frames),
    };
  }
}

function validCandidate(ops) {
  const worlds = new Set();
  const components = new Set();
  const aliases = new Set();
  const serializers = new Set();
  const payloads = new Set();
  for (const op of ops) {
    if (op.op === "registerComponent") components.add(op.name);
    if (op.components?.some((c) => !components.has(c))) return false;
    if (op.component && !components.has(op.component)) return false;
    if (op.source && !components.has(op.source.component)) return false;
    if (op.op === "createWorld" || op.op === "deserializeWorld") worlds.add(op.world ?? "main");
    if (!op.op.startsWith("register") && !worlds.has(op.world ?? "main")) return false;
    if (op.op === "addEntity") aliases.add(op.as);
    for (const ref of [op.entity, op.other, op.source?.entity]) {
      if (typeof ref === "string" && !aliases.has(ref)) return false;
    }
    if (op.op === "createDeltaSerializer") serializers.add(op.as);
    if (op.serializer && !serializers.has(op.serializer)) return false;
    if (op.op === "serializeWorld" || op.op === "generateDelta") payloads.add(op.as);
    if (op.from && !payloads.has(op.from)) return false;
    if (op.sameAs && !payloads.has(op.sameAs)) return false;
  }
  return true;
}

const make = await compileReference();
const executable = !flags.record && buildRunner();
let total = 0, countTraces = 0, crossed = 0;
for (const { label, operations, seed, recording, command } of traces()) {
  if (flags.record) {
    if (!recording) throw new Error("--record only regenerates the checked-in fixture suite");
    const run = make();
    writeFileSync(recording, operations.map((op) => JSON.stringify(run(op))).join("\n") + "\n");
    console.log(`Recorded ${label} (${operations.length} operations)`);
    continue;
  }
  const reference = recording && readFileSync(recording, "utf8").trimEnd().split("\n").map(JSON.parse);
  if (reference && reference.length !== operations.length) throw new Error(`Stale recording for ${label}`);
  const result = await compare(operations, executable, make, reference);
  if (result.direction) {
    const failed = { label, seed, ...result };
    const dir = join(root, "reports/local");
    mkdirSync(dir, {recursive:true});
    writeFileSync(join(dir, label + ".failure.json"), JSON.stringify(failed, null, 2) + "\n");
    console.error(JSON.stringify(failed, null, 2));
    if (command) {
      console.error(`Reproduce with node parity/run.mjs ${command}`);
      const reduced = await minimize(operations, result, (ops) =>
        validCandidate(ops) ? compare(ops, executable, make) : {});
      const path = join(dir, label + ".json");
      writeFileSync(path, JSON.stringify(reduced, null, 2) + "\n");
      console.error(`Reduced to ${reduced.length} operations. Run node parity/run.mjs --fixture ${path}`);
    }
    process.exitCode = 1;
    break;
  }
  countTraces++;
  total += operations.length;
  crossed += result.crossed;
  if (seed === undefined || countTraces % 10 === 0 || label.startsWith("simulation")) {
    console.log(`Passed ${label} (${operations.length} operations, ${result.crossed} cross-loads each way)`);
  }
}
if (!flags.record && !process.exitCode) {
  if (!countTraces) throw new Error("No parity tests selected");
  console.log(`Compared ${total} operations across ${countTraces} traces with ${crossed} cross-loads each way`);
}
