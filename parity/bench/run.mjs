import { execFile } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { cpus, platform, arch, totalmem } from "node:os";
import { promisify } from "node:util";
import { build } from "esbuild";
import assert from "node:assert/strict";

const execute = promisify(execFile);
const dir = "parity/reports/local";
await mkdir(dir, { recursive: true });
const samples = Number(process.env.SAMPLES ?? 9);
const warmup = Number(process.env.WARMUP ?? 5);
if (!Number.isSafeInteger(samples) || samples < 1 || !Number.isSafeInteger(warmup) || warmup < 0)
  throw Error("Invalid sample count");
const lines = (s) => s.trim().split("\n").map(JSON.parse);
const compiler = await execute("rustc", ["--version"]);
const result = await execute("cargo", [
  "bench",
  "--manifest-path",
  "rust/Cargo.toml",
  "--locked",
  "--bench",
  "compare",
  "--no-run",
  "--message-format=json",
]);
const executable = lines(result.stdout).find((data) => data.target?.name === "compare" && data.executable)?.executable;
if (!executable) throw Error("Rust benchmark compilation failed");
const report = {
  cpu: cpus()[0].model,
  platform: platform(),
  arch: arch(),
  ram: totalmem(),
  node: process.version,
  rust: compiler.stdout.trim(),
  samples,
  warmup,
  runs: [],
};
function median(values) {
  const ordered = values.slice().sort((a, b) => a - b);
  const mid = Math.floor(ordered.length / 2);
  return ordered.length % 2 ? ordered[mid] : (ordered[mid - 1] + ordered[mid]) / 2;
}
for (const [mode, scales] of [
  ["basic", [1000, 5000, 10000, 50000]],
  ["mixed", [1000]],
  ["complex", [1000, 10000, 50000, 800]],
]) {
  const script = dir + "/" + mode + ".cjs";
  await build({
    entryPoints: ["parity/bench/" + mode + ".ts"],
    bundle: true,
    format: "cjs",
    platform: "node",
    outfile: script,
    tsconfig: "tsconfig.json",
  });
  for (const size of scales) {
    const args = [size, samples, warmup].map(String);
    const ts = lines((await execute(process.execPath, ["--max-old-space-size=8192", script, ...args])).stdout);
    const rust = lines((await execute(executable, [mode, ...args])).stdout);
    assert.equal(ts.length, samples);
    assert.equal(rust.length, samples);
    for (let i = 0; i < samples; i++) {
      assert.equal(ts[i].full, rust[i].full, "snapshot byte count");
      assert.equal(ts[i].delta, rust[i].delta, "delta byte count");
      assert.deepEqual(ts[i].checks, rust[i].checks, "snapshot and delta checksums");
      assert.deepEqual(Object.keys(ts[i].row).sort(), Object.keys(rust[i].row).sort());
    }
    report.runs.push({ mode, size, ts, rust });
    console.log(mode, size, "median milliseconds, TS / Rust, full and delta bytes", ts[0].full, ts[0].delta);
    for (const key of Object.keys(ts[0].row))
      console.log(key, ...[ts, rust].map((rows) => median(rows.map((r) => r.row[key])).toFixed(5)));
    console.log("Peak RSS KiB", ts.at(-1).rss, rust.at(-1).rss);
  }
}
await writeFile(dir + "/benchmark.json", JSON.stringify(report, null, 2) + "\n");
