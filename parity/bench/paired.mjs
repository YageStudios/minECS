// Optional Linux profiling. All revisions use exactly the same benchmark
// sources, CPU assignment and number of fresh processes.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { cpus, release, totalmem } from "node:os";
import { resolve } from "node:path";
import { stripVTControlCharacters } from "node:util";

const cpu = Number(process.env.PROFILE_CPU ?? 5);
const storageCpu = Number(process.env.STORAGE_CPU ?? 11);
const pairs = Number(process.env.PROFILE_PAIRS ?? 6);
const stressPairs = Number(process.env.STRESS_PAIRS ?? 8);
assert.equal(process.platform, "linux", "Profiles use taskset, GNU memusage and /proc");
for (const n of [cpu, storageCpu, pairs, stressPairs]) assert.ok(Number.isSafeInteger(n) && n >= 0);
assert.ok(pairs && stressPairs);

const revisions = {
  before: "3d0ac1f",
  beforeInsertion: "5cb09ac",
  beforeScan: "08664b8",
  after: "HEAD",
};

const run = (tool, args, options = {}) =>
  execFileSync(tool, args, { encoding: "utf8", maxBuffer: 32 * 1024 * 1024, ...options }).trim();
const lines = (s) => s.split("\n").map(JSON.parse);
const crate = "rust/crates/minecs";
const report = {
  cpu: cpus()[0].model,
  kernel: release(),
  ram: totalmem(),
  rust: run("rustc", ["-vV"]),
  rustflags: process.env.RUSTFLAGS ?? "",
  node: process.version,
  cpuIndex: cpu,
  storageCpu,
  git: {},
  allocations: {},
};

// Build ordinary source archives under the ignored target directory. No
// checkout, reset, worktree or compiler artifact is shared between versions.
function compile(root, label, revision) {
  const source = run("git", ["rev-parse", "--verify", revision + "^{commit}"]);
  report.git[label] = source;
  const cwd = resolve(root, label);
  mkdirSync(cwd);
  const input = execFileSync("git", ["archive", source, "rust"], { maxBuffer: 32 * 1024 * 1024 });
  run("tar", ["-x", "-C", cwd], { input });
  const benchmarks = ["dynamic_benchmark", "dynamic_wire_benchmark", "insertion_benchmark"];
  for (const path of ["benches", "examples/generated/bench.rs", ...benchmarks.map((n) => "tests/" + n + ".rs")]) {
    cpSync(crate + "/" + path, resolve(cwd, crate, path), { recursive: true });
  }
  const cargo = (args) => {
    const json = run(
      "cargo",
      [
        ...args,
        "--locked",
        "--manifest-path",
        "rust/Cargo.toml",
        "-p",
        "minecs",
        "--no-run",
        "--message-format=json-render-diagnostics",
      ],
      {
        cwd,
        stdio: ["ignore", "pipe", "inherit"],
        env: { ...process.env, CARGO_TARGET_DIR: resolve(cwd, "out") },
      },
    );
    return lines(json)
      .filter((m) => m.executable)
      .map((m) => [m.target.name, m.executable]);
  };
  const bins = [];
  if (label === "before" || label === "after") {
    bins.push(...cargo(["bench", "--bench", "compare", "--bench", "stress"]));
  }
  const tests = {
    before: ["dynamic_benchmark"],
    beforeInsertion: ["insertion_benchmark"],
    beforeScan: ["dynamic_wire_benchmark"],
    after: benchmarks,
  };
  bins.push(...cargo(["test", "--release", ...tests[label].flatMap((n) => ["--test", n])]));
  return Object.fromEntries(bins);
}

function allocations(executable) {
  const r = spawnSync("memusage", ["--no-timer", executable, "basic", "50000", "1", "0"], { encoding: "utf8" });
  if (r.error) throw r.error;
  assert.equal(r.status, 0, r.stderr);
  const stats = stripVTControlCharacters(r.stderr);
  const [, total, peak] = stats.match(/heap total: (\d+), heap peak: (\d+)/);
  const metrics = { heapBytes: Number(total), peakBytes: Number(peak) };
  for (const [, kind, calls, bytes, failed] of stats.matchAll(/(malloc|realloc|calloc)\|\s+(\d+)\s+(\d+)\s+(\d+)/g)) {
    assert.equal(failed, "0");
    metrics[kind] = { calls: Number(calls), bytes: Number(bytes) };
  }
  assert.ok(metrics.malloc && metrics.realloc && metrics.calloc);
  return metrics;
}

function alternate(count, before, measure) {
  const runs = [];
  for (let pair = 0; pair < count; pair++) {
    const order = pair % 2 ? ["after", before] : [before, "after"];
    for (const variant of order) {
      console.log(variant, measure.name, pair + 1, "/", count);
      runs.push({ variant, pair, data: measure(variant) });
    }
  }
  return runs;
}

function stress(executable) {
  const output = run("taskset", ["-c", String(cpu), executable], {
    env: { ...process.env, MINECS_STRESS_N: "4000000", MINECS_EXCHANGE_DIR: undefined },
  });
  assert.match(output, /Verified replica bytes\./);
  const full = Number(output.match(/Full bytes (\d+)/)[1]);
  const delta = Number(output.match(/Delta bytes (\d+)/)[1]);
  const peak = Number(output.match(/Peak RSS KiB (\d+)/)[1]);
  const ms = {};
  for (const [, key, time] of output.matchAll(/^(.+?)\s+([\d.]+) ms$/gm)) ms[key] = Number(time);
  assert.deepEqual([full, delta, Object.keys(ms).length], [184055096, 71994204, 11]);
  return { ms, full, delta, peakKiB: peak };
}

function profile(executable, stride) {
  const output = run(
    "taskset",
    ["-c", String(stride === undefined ? cpu : storageCpu), executable, "--ignored", "--nocapture", "--test-threads=1"],
    { env: { ...process.env, MINECS_NAME_STRIDE: stride === undefined ? undefined : String(stride) } },
  );
  return output.match(/\{.+\}/g).map(JSON.parse);
}

mkdirSync("rust/target", { recursive: true });
mkdirSync("parity/reports/local", { recursive: true });
const root = mkdtempSync(resolve("rust/target/paired-"));
try {
  const bins = {};
  for (const [label, rev] of Object.entries(revisions)) bins[label] = compile(root, label, rev);
  for (const label of ["before", "after"]) report.allocations[label] = allocations(bins[label].compare);
  let expected;
  report.basic = alternate(pairs, "before", function basic(v) {
    const rows = lines(run("taskset", ["-c", String(cpu), bins[v].compare, "basic", "50000", "9", "5"]));
    assert.equal(rows.length, 9);
    for (const r of rows) {
      expected ??= [r.full, r.delta, r.checks];
      assert.deepEqual([r.full, r.delta, r.checks], expected);
    }
    return rows;
  });
  report.insertion = alternate(pairs, "beforeInsertion", function insertion(v) {
    const rows = profile(bins[v].insertion_benchmark);
    assert.equal(rows.length, 12);
    for (const row of rows) assert.equal(row.ns.length, 12);
    return rows;
  });
  let sizes;
  report.wire = alternate(pairs, "beforeScan", function wire(v) {
    const rows = profile(bins[v].dynamic_wire_benchmark);
    assert.equal(rows.length, 3);
    for (const row of rows) assert.deepEqual([row.snapshot_ns.length, row.baseline_ns.length], [12, 12]);
    sizes ??= rows.map((r) => r.bytes);
    assert.deepEqual(
      rows.map((r) => r.bytes),
      sizes,
    );
    return rows;
  });
  report.stress = alternate(stressPairs, "before", function fourMillion(v) {
    return stress(bins[v].stress);
  });
  for (const stride of [1000, 1]) {
    report["stride" + stride] = alternate(stressPairs, "before", function storage(v) {
      const [row] = profile(bins[v].dynamic_benchmark, stride);
      assert.deepEqual([row.entities, row.stride], [4000000, stride]);
      return row;
    });
  }
  const path = "parity/reports/local/paired.json";
  writeFileSync(path, JSON.stringify(report, null, 2) + "\n");
  console.log("Wrote", path);
} finally {
  rmSync(root, { recursive: true, force: true });
}
