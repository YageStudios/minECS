import { createInterface } from "node:readline";
import { spawn } from "node:child_process";

// Generated operations can contain -0 even when no fixture literal uses it.
export function traceText(trace, indent) {
  return JSON.stringify(
    trace,
    (_key, value) => {
      if (typeof value !== "number") return value;
      if (Object.is(value, -0)) return { $: "-0" };
      if (Number.isNaN(value)) return { $: "nan" };
      if (!Number.isFinite(value)) return { $: value > 0 ? "inf" : "-inf" };
      return value;
    },
    indent,
  );
}

const missing = { $: "missing" };

export function difference(expected, actual, path = "") {
  if (Object.is(expected, actual)) return;
  if (
    expected === null ||
    actual === null ||
    typeof expected !== "object" ||
    typeof actual !== "object" ||
    Array.isArray(expected) !== Array.isArray(actual)
  ) {
    return { path, expected, actual };
  }
  if (Array.isArray(expected)) {
    const end = Math.max(expected.length, actual.length);
    for (let i = 0; i < end; i++) {
      const diff = difference(
        i < expected.length ? expected[i] : missing,
        i < actual.length ? actual[i] : missing,
        `${path}[${i}]`,
      );
      if (diff) return diff;
    }
    return;
  }
  if (!path && Object.hasOwn(expected, "error") !== Object.hasOwn(actual, "error")) {
    return { path: ".error", expected: expected.error ?? missing, actual: actual.error ?? missing };
  }
  const names = Object.keys(expected);
  const others = Object.keys(actual);
  for (let i = 0; i < Math.max(names.length, others.length); i++) {
    const key = names[i];
    const other = others[i];
    if (key !== other) {
      if (key !== undefined && !Object.hasOwn(actual, key)) {
        return { path: `${path}.${key}`, expected: expected[key], actual: missing };
      }
      if (!Object.hasOwn(expected, other))
        return { path: `${path}.${other}`, expected: missing, actual: actual[other] };
      return { path: `${path}.keys[${i}]`, expected: key, actual: other };
    }
    if (
      key === "data" &&
      ["binary", "base64"].includes(expected.mode) &&
      typeof expected.data === "string" &&
      typeof actual.data === "string" &&
      expected.data !== actual.data
    ) {
      const a = Buffer.from(expected.data, "base64");
      const b = Buffer.from(actual.data, "base64");
      for (let j = 0; j < Math.max(a.length, b.length); j++) {
        if (a[j] !== b[j]) return { path: `${path}.bytes[${j}]`, expected: a[j] ?? missing, actual: b[j] ?? missing };
      }
    }
    const diff = difference(expected[key], actual[key], `${path}.${key}`);
    if (diff) return diff;
  }
}

// Consume each observation immediately. A long run can emit many times the world's memory.
async function* execute(executable, operations) {
  const child = spawn(executable, [], { stdio: ["pipe", "pipe", "inherit"] });
  const exit = new Promise((resolve, reject) => {
    child.on("error", reject);
    child.on("close", resolve);
  });
  let inputError;
  child.stdin.on("error", (error) => {
    inputError = error;
  });
  child.stdin.end(traceText(operations));
  let i = 0;
  try {
    for await (const line of createInterface({ input: child.stdout, crlfDelay: Infinity })) {
      if (i >= operations.length) throw new Error("Extra observation from Rust");
      yield [i++, JSON.parse(line)];
    }
    const status = await exit;
    if (status !== 0 || i !== operations.length) {
      throw new Error(`Rust stopped at operation ${i} of ${operations.length}, status ${status}`, {
        cause: inputError,
      });
    }
  } finally {
    if (child.exitCode === null) child.kill();
    await exit;
  }
}

// These explicit trace invariants catch errors that could agree across
// languages, such as both streams failing to advance at a checkpoint.
export function checkObservation(op, observation) {
  if (Object.hasOwn(op, "expectError")) {
    const diff = difference(op.expectError, observation.error ?? null, ".error");
    if (diff) return { direction: "trace ↔ result", ...diff };
  }
  for (const name of op.matchWorlds ?? []) {
    const source = op.world ?? "main";
    const diff = difference(observation.worlds[source], observation.worlds[name], `.worlds.${name}`);
    if (diff) return { direction: `${source} ↔ ${name}`, ...diff };
  }
}

export async function compare(operations, executable, make, reference) {
  const run = make();
  const payloads = new Map();
  const fromTs = [...operations];
  const fromRust = [...operations];
  let crossed = 0;
  for await (const [i, actual] of execute(executable, operations)) {
    const op = operations[i];
    const expected = run(op);
    if (reference) {
      const stale = difference(reference[i], expected);
      if (stale) return { i, op, direction: "recording → TypeScript", ...stale };
    }
    const diff = difference(expected, actual);
    if (diff) return { i, op, direction: "TypeScript ↔ Rust", ...diff };
    const violation = checkObservation(op, expected);
    if (violation) return { i, op, ...violation };
    if (op.op === "serializeWorld" || op.op === "generateDelta" || op.op === "hashWorldState") {
      if (op.sameAs) {
        const sync = difference(payloads.get(op.sameAs)?.ts, expected.result);
        if (sync) return { i, op, direction: "host ↔ replica", ...sync };
      }
      if (expected.result) payloads.set(op.as, { ts: expected.result, rust: actual.result });
    }
    if ((op.op === "deserializeWorld" || op.op === "applyDelta") && !op.payload) {
      const pair = payloads.get(op.from);
      if (!pair) throw new Error(`No payload ${op.from} before operation ${i}`);
      fromTs[i] = { ...op, payload: pair.ts };
      fromRust[i] = { ...op, payload: pair.rust };
      crossed++;
    }
  }
  if (crossed) {
    // Reload each *other* producer's bytes, including intermediate deltas, then keep simulating.
    const baseline = make();
    const receive = make();
    for await (const [i, actual] of execute(executable, fromTs)) {
      const expected = baseline(operations[i]);
      const rustLoad = difference(expected, actual);
      if (rustLoad) return { i, op: operations[i], direction: "TypeScript → Rust", ...rustLoad };
      const tsLoad = difference(expected, receive(fromRust[i]));
      if (tsLoad) return { i, op: operations[i], direction: "Rust → TypeScript", ...tsLoad };
    }
  }
  return { crossed };
}

// Removing an allocation also removes operations that depended on its symbol.
// Otherwise an unrelated missing-input error often prevents a useful reduction.
function prune(operations) {
  const worlds = new Set();
  const components = new Set();
  const aliases = new Set();
  const serializers = new Set();
  const payloads = new Set();
  const inputs = new Set();
  return operations.filter((op) => {
    const world = op.world ?? "main";
    if (op.op === "registerComponent") components.add(op.name);
    if (op.components?.some((c) => !components.has(c))) return false;
    if (op.component && !components.has(op.component)) return false;
    if (op.source && !components.has(op.source.component)) return false;
    if (op.input !== undefined && !inputs.has(op.input)) return false;
    if (op.from && !payloads.has(op.from)) return false;
    if (op.sameAs && !payloads.has(op.sameAs)) return false;
    if (op.op === "createWorld" || op.op === "deserializeWorld") worlds.add(world);
    if (!op.op.startsWith("register") && !worlds.has(world)) return false;
    if (op.op === "deleteWorld") worlds.delete(world);
    if (op.op === "addEntity") aliases.add(op.as);
    for (const ref of [op.entity, op.other, op.source?.entity]) {
      if (typeof ref === "string" && !aliases.has(ref)) return false;
    }
    if (op.op === "createDeltaSerializer") serializers.add(op.as);
    if (op.serializer && !serializers.has(op.serializer)) return false;
    if (op.retainInput !== undefined) inputs.add(op.retainInput);
    if (op.op === "serializeWorld" || op.op === "generateDelta" || op.op === "hashWorldState") payloads.add(op.as);
    return true;
  });
}

// Byte positions shift when earlier fields disappear. Require the same divergent
// byte values in that case, while retaining the exact offset in the original report.
function sameFailure(result, failure) {
  if (result.direction !== failure.direction || result.op?.op !== failure.op.op) return false;
  if (result.path === failure.path) return true;
  return (
    result.path?.startsWith(".result.bytes[") &&
    failure.path.startsWith(".result.bytes[") &&
    result.expected === failure.expected &&
    result.actual === failure.actual
  );
}

// Delta debugging. Keep only an input reproducing the same operation, direction and field.
export async function minimize(operations, failure, replay) {
  let trace = operations.slice(0, failure.i + 1);
  let granularity = 2;
  while (trace.length > 1) {
    const width = Math.ceil((trace.length - 1) / granularity);
    let smaller = false;
    for (let start = 0; start < trace.length - 1; start += width) {
      const end = Math.min(start + width, trace.length - 1);
      const candidate = prune(trace.slice(0, start).concat(trace.slice(end)));
      if (!candidate.length || candidate.at(-1) !== trace.at(-1)) continue;
      const result = await replay(candidate);
      if (!sameFailure(result, failure)) continue;
      trace = candidate.slice(0, result.i + 1);
      granularity = Math.max(2, granularity - 1);
      smaller = true;
      break;
    }
    if (smaller) continue;
    if (width === 1) break;
    granularity = Math.min(trace.length - 1, granularity * 2);
  }
  return trace;
}
