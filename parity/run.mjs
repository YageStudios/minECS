import { execFile } from "node:child_process";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs, promisify } from "node:util";
import { compare, minimize, traceText } from "./compare.mjs";
import { compileReference } from "./reference.mjs";
import { randomized, simulation } from "./generators/operations.mjs";
import { multiWorld } from "./generators/multi-world.mjs";
import { lockstep } from "./generators/lockstep.mjs";

const root = fileURLToPath(new URL(".", import.meta.url));
const { values: flags } = parseArgs({
  options: {
    fixture: { type: "string" },
    random: { type: "string" },
    "multi-world": { type: "string" },
    steps: { type: "string" },
    seed: { type: "string" },
    frames: { type: "string" },
    lockstep: { type: "string" },
    extended: { type: "boolean" },
    record: { type: "boolean" },
  },
});

function count(name, fallback) {
  const value = Number(flags[name] ?? fallback);
  if (!Number.isSafeInteger(value) || value < 0) throw new Error(`--${name} requires a nonnegative integer`);
  return value;
}

async function buildRunner() {
  const cwd = join(root, "../rust");
  const args = ["build", "--locked", "--message-format=json-render-diagnostics", "-p", "minecs-interop"];
  if (flags.extended) args.push("--release");
  const { stdout, stderr } = await promisify(execFile)("cargo", args, { cwd });
  process.stderr.write(stderr);
  const artifact = stdout
    .trimEnd()
    .split("\n")
    .map(JSON.parse)
    .find((message) => message.reason === "compiler-artifact" && message.target.name === "minecs-interop");
  if (!artifact?.executable) throw new Error("Cargo did not report an interop executable");
  return artifact.executable;
}

function* traces() {
  if (flags.fixture) {
    const source = resolve(flags.fixture);
    yield { label: basename(source), operations: JSON.parse(readFileSync(source)) };
    return;
  }
  const suite = [flags.seed, flags.random, flags.frames, flags["multi-world"], flags.lockstep].every(
    (value) => value === undefined,
  );
  if (flags.record || suite) {
    for (const file of readdirSync(join(root, "fixtures")).sort()) {
      if (!file.endsWith(".json")) continue;
      const operations = JSON.parse(readFileSync(join(root, "fixtures", file)));
      yield { label: file, operations, recording: join(root, "reference", file + "l") };
    }
  }
  if (flags.record) return;
  const seed = count("seed", 0);
  const steps = count("steps", flags.extended ? 500 : 100);
  let randomDefault = flags.extended ? 64 : 4;
  if (flags.seed !== undefined) randomDefault = 1;
  if (flags.frames !== undefined || flags["multi-world"] !== undefined || flags.lockstep !== undefined)
    randomDefault = 0;
  const seeds = count("random", randomDefault);
  for (let i = 0; i < seeds; i++) {
    const current = seed + i;
    yield {
      label: `seed-${current}`,
      seed: current,
      command: `--seed ${current} --steps ${steps}`,
      operations: randomized(current, steps),
    };
  }
  const multiDefault = flags.extended ? 8 : 1;
  const multiSeeds = count("multi-world", suite ? multiDefault : 0);
  const multiSteps = count("steps", flags.extended ? 200 : 25);
  for (let i = 0; i < multiSeeds; i++) {
    const current = seed + i;
    yield {
      label: `multi-world-${current}`,
      seed: current,
      command: `--multi-world 1 --seed ${current} --steps ${multiSteps}`,
      operations: multiWorld(current, multiSteps),
    };
  }
  const ticks = count("lockstep", suite ? (flags.extended ? 256 : 4) : 0);
  if (ticks) {
    yield {
      label: `lockstep-${seed}-${ticks}`,
      seed,
      command: `--seed ${seed} --lockstep ${ticks}`,
      operations: lockstep(seed, ticks),
    };
  }
  const frames = count("frames", suite && flags.extended ? 25_000 : 0);
  if (frames) {
    yield {
      label: `simulation-${seed}-${frames}`,
      seed,
      command: `--seed ${seed} --frames ${frames}`,
      operations: simulation(seed, frames),
    };
  }
}

const make = await compileReference();
const executable = !flags.record && (await buildRunner());
let total = 0,
  countTraces = 0,
  crossed = 0;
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
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, label + ".failure.json"), traceText(failed, 2) + "\n");
    console.error(traceText(failed, 2));
    if (command) {
      console.error(`Reproduce with node parity/run.mjs ${command}`);
      const reduced = await minimize(operations, result, (ops) => compare(ops, executable, make));
      const path = join(dir, label + ".json");
      writeFileSync(path, traceText(reduced, 2) + "\n");
      console.error(`Reduced to ${reduced.length} operations. Run node parity/run.mjs --fixture ${path}`);
    }
    process.exitCode = 1;
    break;
  }
  countTraces++;
  total += operations.length;
  crossed += result.crossed;
  if (seed === undefined || countTraces % 10 === 0 || label.startsWith("simulation") || label.startsWith("lockstep")) {
    console.log(`Passed ${label} (${operations.length} operations, ${result.crossed} cross-loads each way)`);
  }
}
if (!flags.record && !process.exitCode) {
  if (!countTraces) throw new Error("No parity tests selected");
  console.log(`Compared ${total} operations across ${countTraces} traces with ${crossed} cross-loads each way`);
}
